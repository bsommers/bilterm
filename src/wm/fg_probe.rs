//! Foreground program of a local pane: names for agent detection and a display label.
//!
//! The foreground process group is read with `tcgetpgrp` on the PTY master (Unix). Its name and
//! first arguments come from `/proc` on Linux and from libproc (`proc_name`) plus the
//! `KERN_PROCARGS2` sysctl on macOS. Windows has no probe: callers fall back to the running
//! command and the window title. Everything read from another process is untrusted: it is
//! bounds-checked, capped and sanitised before it leaves this module.

use crate::pane::CompositePane;
use crate::vt::sanitize_display;
use crate::wm::pane_names::head_word;

/// Longest process label.
pub const LABEL_CAP: usize = 24;
/// Arguments read from a process (only argv0 and argv1 matter).
const MAX_ARGS: usize = 4;
/// Largest `KERN_PROCARGS2` buffer parsed (argv sits at the front; the environment follows).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const PROCARGS_CAP: usize = 256 * 1024;

/// Probe result for one pane.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Foreground {
    /// Program names for agent detection (comm, argv0, argv1); empty while the shell itself is
    /// in the foreground.
    pub names: Vec<String>,
    /// Display label of the foreground program, the shell's own name included; empty if unknown.
    pub process: String,
}

/// Interpreters whose script argument names the real program.
fn is_interpreter(comm: &str) -> bool {
    let c = comm.to_ascii_lowercase();
    matches!(c.as_str(), "node" | "nodejs" | "bun" | "deno" | "ruby" | "perl" | "tsx" | "ts-node")
        || c.starts_with("python")
}

/// Names for agent detection: `comm`, then basenames of the first two arguments.
pub fn names_from(comm: &str, args: &[String]) -> Vec<String> {
    let mut out = vec![comm.trim().to_string()];
    out.extend(args.iter().take(2).map(|a| head_word(a).to_string()));
    out.retain(|s| !s.is_empty());
    out
}

/// Display label: `comm`, or the script name when `comm` is an interpreter
/// (`node /usr/bin/vite` -> `vite`). Flags (`python -m x`) are skipped over.
pub fn process_label(comm: &str, args: &[String]) -> String {
    let comm = comm.trim();
    let mut label = comm.to_string();
    if is_interpreter(comm)
        && let Some(script) = args.get(1).map(|a| head_word(a)).filter(|a| !a.is_empty() && !a.starts_with('-'))
    {
        label = script.rsplit_once('.').filter(|(stem, _)| !stem.is_empty()).map_or(script, |(stem, _)| stem).to_string();
    }
    sanitize_display(&label, LABEL_CAP)
}

/// argv of a `KERN_PROCARGS2` buffer: `i32 argc`, the exec path, NUL padding, then `argc`
/// NUL-terminated strings (the environment follows and is ignored). Returns at most
/// [`MAX_ARGS`] arguments; `None` for a truncated or empty buffer.
pub fn parse_procargs2(buf: &[u8]) -> Option<Vec<String>> {
    let buf = &buf[..buf.len().min(PROCARGS_CAP)];
    let argc = i32::from_ne_bytes(buf.get(..4)?.try_into().ok()?);
    let argc = usize::try_from(argc).ok().filter(|n| *n > 0)?.min(MAX_ARGS);
    let rest = &buf[4..];
    let path_end = rest.iter().position(|b| *b == 0)?;
    let mut cur = path_end;
    while rest.get(cur) == Some(&0) {
        cur += 1;
    }
    let mut out = Vec::new();
    while out.len() < argc && cur < rest.len() {
        let end = rest[cur..].iter().position(|b| *b == 0).map_or(rest.len(), |p| cur + p);
        out.push(String::from_utf8_lossy(&rest[cur..end]).to_string());
        cur = end + 1;
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(target_os = "linux")]
fn comm_and_args(pid: u32) -> Option<(String, Vec<String>)> {
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    let raw = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    let args = raw.split(|b| *b == 0).take(MAX_ARGS).map(|a| String::from_utf8_lossy(a).to_string()).collect();
    Some((comm.trim().to_string(), args))
}

#[cfg(target_os = "macos")]
fn comm_and_args(pid: u32) -> Option<(String, Vec<String>)> {
    let pid = libc::c_int::try_from(pid).ok()?;
    let mut name = [0u8; 256];
    // SAFETY: the pointer and length describe `name`; libproc writes at most that many bytes.
    let n = unsafe { libc::proc_name(pid, name.as_mut_ptr().cast(), name.len() as u32) };
    let n = usize::try_from(n).ok().filter(|n| *n > 0)?.min(name.len());
    let comm = String::from_utf8_lossy(&name[..n]).to_string();
    Some((comm, procargs(pid).unwrap_or_default()))
}

/// argv of `pid` through `sysctl(KERN_PROCARGS2)`.
#[cfg(target_os = "macos")]
fn procargs(pid: libc::c_int) -> Option<Vec<String>> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size: libc::size_t = 0;
    // SAFETY: size query with a null buffer; `mib` and `size` are valid for the call.
    let rc = unsafe { libc::sysctl(mib.as_mut_ptr(), 3, std::ptr::null_mut(), &mut size, std::ptr::null_mut(), 0) };
    if rc != 0 || size == 0 {
        return None;
    }
    let mut buf = vec![0u8; size.min(PROCARGS_CAP)];
    let mut len: libc::size_t = buf.len();
    // SAFETY: `buf` is valid for `len` bytes; the kernel writes at most `len` and updates it.
    let rc = unsafe { libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0) };
    if rc != 0 {
        return None;
    }
    buf.truncate(len.min(buf.len()));
    parse_procargs2(&buf)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn comm_and_args(_pid: u32) -> Option<(String, Vec<String>)> {
    None
}

/// Foreground program of a local pane. Empty on Windows and for panes without a local PTY.
pub fn probe_foreground(pane: &CompositePane) -> Foreground {
    #[cfg(unix)]
    {
        let Some(pg) = pane.pty_master_fd().and_then(crate::wm::session_find::probe::foreground_pgid) else {
            return Foreground::default();
        };
        let Some((comm, args)) = comm_and_args(pg) else { return Foreground::default() };
        let process = process_label(&comm, &args);
        if pane.child_pid() == Some(pg) {
            return Foreground { names: Vec::new(), process };
        }
        Foreground { names: names_from(&comm, &args), process }
    }
    #[cfg(not(unix))]
    {
        let _ = pane;
        Foreground::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    fn procargs(argc: i32, path: &str, pad: usize, args: &[&str], env: &[&str]) -> Vec<u8> {
        let mut b = argc.to_ne_bytes().to_vec();
        b.extend(path.as_bytes());
        b.extend(std::iter::repeat_n(0u8, 1 + pad));
        for a in args.iter().chain(env) {
            b.extend(a.as_bytes());
            b.push(0);
        }
        b
    }

    #[test]
    fn names_and_labels() {
        let args = s(&["node", "/usr/lib/node_modules/@x/gemini", "--flag"]);
        assert_eq!(names_from("node", &args), s(&["node", "node", "gemini"]));
        assert_eq!(process_label("node", &args), "gemini");
        assert_eq!(process_label("node", &s(&["node", "/a/vite.js"])), "vite");
        assert_eq!(process_label("python3", &s(&["python3", "-m", "http.server"])), "python3");
        assert_eq!(process_label("bash", &s(&["-bash"])), "bash");
        assert_eq!(process_label("vim", &s(&["vim", "a.txt"])), "vim");
        assert!(!process_label("a\u{1b}[31mb", &[]).contains('\u{1b}'), "escape bytes are stripped");
    }

    #[test]
    fn procargs2_parsing_is_bounded() {
        let ok = procargs(2, "/usr/bin/node", 3, &["node", "/x/claude"], &["HOME=/h", "PATH=/bin"]);
        assert_eq!(parse_procargs2(&ok), Some(s(&["node", "/x/claude"])));
        // argc larger than the strings present: stops at the data, env is not consumed past argc.
        let few = procargs(9, "/bin/sh", 0, &["sh"], &[]);
        assert_eq!(parse_procargs2(&few), Some(s(&["sh"])));
        // argc capped.
        let many = procargs(100, "/bin/x", 0, &["a", "b", "c", "d", "e", "f"], &[]);
        assert_eq!(parse_procargs2(&many).unwrap().len(), MAX_ARGS);
        // Garbage: short, negative argc, zero argc, no path terminator, only padding.
        assert_eq!(parse_procargs2(&[1, 0]), None);
        assert_eq!(parse_procargs2(&(-5i32).to_ne_bytes()), None);
        assert_eq!(parse_procargs2(&procargs(0, "/bin/x", 0, &[], &[])), None);
        let mut nopath = 1i32.to_ne_bytes().to_vec();
        nopath.extend(b"/bin/x");
        assert_eq!(parse_procargs2(&nopath), None);
        assert_eq!(parse_procargs2(&procargs(1, "/bin/x", 5, &[], &[])), None);
        assert_eq!(parse_procargs2(&[]), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn live_child_process_is_probed() {
        let mut child = std::process::Command::new("sleep").arg("30").spawn().expect("sleep");
        // Right after spawn the child may still be the forked test binary: wait for the exec.
        let mut got = None;
        for _ in 0..200 {
            got = comm_and_args(child.id());
            if got.as_ref().is_some_and(|(c, a)| c == "sleep" && a.first().is_some_and(|x| x == "sleep")) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let _ = child.kill();
        let _ = child.wait();
        let (comm, args) = got.expect("probe");
        assert_eq!(comm, "sleep");
        assert_eq!(args.first().map(String::as_str), Some("sleep"));
        assert_eq!(process_label(&comm, &args), "sleep");
    }
}
