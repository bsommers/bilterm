//! Portable process inspection for end-to-end tests (Linux procfs, macOS sysctl/ps/lsof).
//!
//! E2E rigs find and reap every process they started by its environment (a unique runtime dir),
//! and assert on a process's environment, argv, children and PTY ownership. These were procfs
//! reads, which silently return nothing on macOS: reaping then leaks hosts and keepers into later
//! tests, and assertions see empty data. Everything here works on both; other Unixes get empty
//! answers (as before).
#![allow(dead_code)]

#[cfg(target_os = "macos")]
use std::process::Command;

/// Every pid on the box (best effort).
pub fn all_pids() -> Vec<u32> {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_dir("/proc")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
            .collect()
    }
    #[cfg(target_os = "macos")]
    {
        ps(&["-axo", "pid="]).lines().filter_map(|l| l.trim().parse().ok()).collect()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    Vec::new()
}

/// The `KEY=value` entries of `pid`'s environment (only processes of this user are readable).
pub fn environ(pid: u32) -> Option<Vec<Vec<u8>>> {
    #[cfg(target_os = "linux")]
    {
        let raw = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
        Some(raw.split(|b| *b == 0).filter(|kv| !kv.is_empty()).map(<[u8]>::to_vec).collect())
    }
    #[cfg(target_os = "macos")]
    {
        procargs(pid).map(|(_, env)| env)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = pid;
        None
    }
}

/// `pid`'s argv.
pub fn argv(pid: u32) -> Option<Vec<Vec<u8>>> {
    #[cfg(target_os = "linux")]
    {
        let raw = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
        Some(raw.split(|b| *b == 0).filter(|a| !a.is_empty()).map(<[u8]>::to_vec).collect())
    }
    #[cfg(target_os = "macos")]
    {
        procargs(pid).map(|(argv, _)| argv)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = pid;
        None
    }
}

/// Value of `key` in `pid`'s environment.
pub fn env_var(pid: u32, key: &str) -> Option<Vec<u8>> {
    let prefix = format!("{key}=");
    environ(pid)?.into_iter().find_map(|kv| kv.strip_prefix(prefix.as_bytes()).map(<[u8]>::to_vec))
}

/// Pids (other than this process) whose environment holds exactly `entry` (`KEY=value`).
pub fn pids_with_env_entry(entry: &[u8]) -> Vec<u32> {
    let me = std::process::id();
    all_pids().into_iter().filter(|&p| p != me && environ(p).is_some_and(|e| e.iter().any(|kv| kv == entry))).collect()
}

/// Direct children of `pid`.
pub fn children(pid: u32) -> Vec<u32> {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children"))
            .unwrap_or_default()
            .split_whitespace()
            .filter_map(|t| t.parse().ok())
            .collect()
    }
    #[cfg(target_os = "macos")]
    {
        ps(&["-ax", "-o", "pid=", "-o", "ppid="])
            .lines()
            .filter_map(|l| {
                let mut it = l.split_whitespace().map(|t| t.parse::<u32>().ok());
                let (c, p) = (it.next()??, it.next()??);
                (p == pid).then_some(c)
            })
            .collect()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = pid;
        Vec::new()
    }
}

/// True for a zombie (exited, not yet reaped): `kill(pid, 0)` still succeeds for one.
pub fn is_zombie(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| s.contains(") Z "))
    }
    #[cfg(target_os = "macos")]
    {
        ps(&["-o", "stat=", "-p", &pid.to_string()]).trim_start().starts_with('Z')
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = pid;
        false
    }
}

/// Live and not a zombie.
pub fn alive(pid: u32) -> bool {
    // SAFETY: signal 0 only checks for existence.
    (unsafe { libc::kill(pid as i32, 0) } == 0) && !is_zombie(pid)
}

/// True when `holder` has the PTY master of `shell`'s controlling terminal open.
pub fn holds_pty_of(holder: u32, shell: u32) -> bool {
    #[cfg(target_os = "linux")]
    {
        // The master's `fdinfo` names the `tty-index` of its slave.
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{shell}/stat")) else { return false };
        let Some(rest) = stat.rsplit_once(") ").map(|(_, r)| r) else { return false };
        let Some(tty_nr) = rest.split_whitespace().nth(4).and_then(|v| v.parse::<u64>().ok()) else { return false };
        let index = (tty_nr & 0xff) | ((tty_nr >> 12) & 0xfff00);
        let Ok(fds) = std::fs::read_dir(format!("/proc/{holder}/fd")) else { return false };
        fds.flatten().any(|fd| {
            std::fs::read_link(fd.path()).is_ok_and(|t| t.to_string_lossy().ends_with("ptmx"))
                && std::fs::read_to_string(format!("/proc/{holder}/fdinfo/{}", fd.file_name().to_string_lossy()))
                    .is_ok_and(|i| i.lines().any(|l| l.strip_prefix("tty-index:").is_some_and(|v| v.trim() == index.to_string())))
        })
    }
    #[cfg(target_os = "macos")]
    {
        // Slave `/dev/ttysNNN` pairs with the master `/dev/ptmx` whose device minor is NNN.
        let tty = ps(&["-o", "tty=", "-p", &shell.to_string()]);
        let Some(index) = tty.trim().strip_prefix("ttys").and_then(|n| n.parse::<u32>().ok()) else { return false };
        let out = Command::new("lsof").args(["-n", "-P", "-p", &holder.to_string()]).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
        out.lines().any(|l| {
            l.trim_end().ends_with("/dev/ptmx")
                && l.split_whitespace().any(|t| t.split_once(',').is_some_and(|(maj, min)| maj.parse::<u32>().is_ok() && min.parse::<u32>().ok() == Some(index)))
        })
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (holder, shell);
        false
    }
}

#[cfg(target_os = "macos")]
fn ps(args: &[&str]) -> String {
    Command::new("ps").args(args).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default()
}

/// `(argv, env)` as raw byte strings.
#[cfg(target_os = "macos")]
type ArgvEnv = (Vec<Vec<u8>>, Vec<Vec<u8>>);

/// `(argv, env)` from `sysctl(KERN_PROCARGS2)`: `argc`, exec path, padding, argv, env.
#[cfg(target_os = "macos")]
fn procargs(pid: u32) -> Option<ArgvEnv> {
    let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
    let mut argmax: libc::c_int = 0;
    let mut size = std::mem::size_of::<libc::c_int>();
    // SAFETY: valid mib and out buffer of the stated size.
    if unsafe { libc::sysctl(mib.as_mut_ptr(), 2, (&raw mut argmax).cast(), &mut size, std::ptr::null_mut(), 0) } != 0 {
        return None;
    }
    let mut buf = vec![0u8; argmax.max(4096) as usize];
    let mut size = buf.len();
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as libc::c_int];
    // SAFETY: valid mib and out buffer of the stated size.
    if unsafe { libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr().cast(), &mut size, std::ptr::null_mut(), 0) } != 0 || size < 4 {
        return None;
    }
    let buf = &buf[..size];
    let argc = i32::from_ne_bytes(buf[..4].try_into().ok()?).max(0) as usize;
    let mut rest = &buf[4..];
    let skip_to_nul = |r: &[u8]| r.iter().position(|b| *b == 0).unwrap_or(r.len());
    rest = &rest[skip_to_nul(rest)..]; // exec path
    let first = rest.iter().position(|b| *b != 0).unwrap_or(rest.len());
    rest = &rest[first..]; // padding
    let mut strings = rest.split(|b| *b == 0);
    let argv: Vec<Vec<u8>> = strings.by_ref().take(argc).map(<[u8]>::to_vec).collect();
    let env = strings.take_while(|s| !s.is_empty()).map(<[u8]>::to_vec).collect();
    Some((argv, env))
}
