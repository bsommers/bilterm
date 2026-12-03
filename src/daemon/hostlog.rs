//! Host log file (`<runtime>/logs/host-<name>.log`): where a supervised session host's stdout and
//! stderr go (tracing output honoring `RUST_LOG`, panics, notices) instead of `/dev/null`.
//!
//! * Created `0600` in a `0700` directory through `secure_fs` (`O_NOFOLLOW`, owner-checked).
//! * Size-rotated by the supervisor, which owns the host's pipes: `host-main.log` plus
//!   `.1`..`.3` (`MAX_LOG_BYTES` each), so a chatty host can never fill the disk.
//! * `bilterm daemon logs [NAME] [-n N] [-f]` reads it back ([`tail_lines`], [`follow`]).

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Rotate once the live file would exceed this many bytes.
pub const MAX_LOG_BYTES: u64 = 4 * 1024 * 1024;
/// Rotated generations kept next to the live file (`.1` newest).
pub const KEEP_GENERATIONS: u32 = 3;

/// `<runtime>/logs`.
pub fn log_dir(runtime_dir: &Path) -> PathBuf {
    runtime_dir.join("logs")
}

/// `<runtime>/logs/host-<name>.log` for a validated daemon name.
pub fn log_path(runtime_dir: &Path, name: &str) -> io::Result<PathBuf> {
    crate::secure_fs::validate_safe_name(name).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    Ok(log_dir(runtime_dir).join(format!("host-{name}.log")))
}

fn generation(path: &Path, n: u32) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(format!(".{n}"));
    PathBuf::from(s)
}

/// Appending writer with size rotation. Not `Sync`: share it behind a `Mutex`.
pub struct RotatingLog {
    path: PathBuf,
    file: File,
    size: u64,
    max: u64,
    keep: u32,
}

impl RotatingLog {
    /// Opens (creating `0600`) the host log for `name` under `runtime_dir`.
    pub fn open_host(runtime_dir: &Path, name: &str) -> io::Result<Self> {
        Self::open(&log_path(runtime_dir, name)?, MAX_LOG_BYTES, KEEP_GENERATIONS)
    }

    /// Opens `path` for appending (private dir, `0600`, never through a symlink).
    pub fn open(path: &Path, max: u64, keep: u32) -> io::Result<Self> {
        if let Some(dir) = path.parent() {
            crate::secure_fs::ensure_private_dir(dir)?;
        }
        let file = open_private_append(path)?;
        let size = file.metadata()?.len();
        let mut log = Self { path: path.to_path_buf(), file, size, max: max.max(1), keep };
        if log.size >= log.max {
            log.rotate()?;
        }
        Ok(log)
    }

    fn rotate(&mut self) -> io::Result<()> {
        if self.keep == 0 {
            self.file.set_len(0)?;
            self.size = 0;
            return Ok(());
        }
        let _ = fs::remove_file(generation(&self.path, self.keep));
        for n in (1..self.keep).rev() {
            let _ = fs::rename(generation(&self.path, n), generation(&self.path, n + 1));
        }
        fs::rename(&self.path, generation(&self.path, 1))?;
        self.file = open_private_append(&self.path)?;
        self.size = 0;
        Ok(())
    }

    /// Appends `line` (a newline is added when missing), rotating first when it would not fit.
    pub fn write_line(&mut self, line: &str) -> io::Result<()> {
        let mut buf = line.as_bytes().to_vec();
        if buf.last() != Some(&b'\n') {
            buf.push(b'\n');
        }
        self.write_all(&buf)
    }
}

impl Write for RotatingLog {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.size > 0 && self.size + buf.len() as u64 > self.max {
            self.rotate()?;
        }
        self.file.write_all(buf)?;
        self.size += buf.len() as u64;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[cfg(unix)]
fn open_private_append(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let mut opts = crate::secure_fs::private_open_options();
    opts.append(true).create(true);
    let f = opts.open(path)?;
    let md = f.metadata()?;
    if !md.is_file() || md.uid() != crate::secure_fs::current_euid() {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("host log {path:?} is not a file owned by this user")));
    }
    if md.mode() & 0o077 != 0 {
        f.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    Ok(f)
}

#[cfg(not(unix))]
fn open_private_append(path: &Path) -> io::Result<File> {
    fs::OpenOptions::new().append(true).create(true).open(path)
}

/// Copies `src` into `log` until EOF (the supervisor runs one per host pipe), flushing each chunk.
pub fn pump<R: Read>(mut src: R, log: &std::sync::Mutex<RotatingLog>) {
    let mut buf = [0u8; 8192];
    loop {
        match src.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                if let Ok(mut l) = log.lock() {
                    let _ = l.write_all(&buf[..n]);
                    let _ = l.flush();
                }
            }
        }
    }
}

/// The last `n` lines of the live log (everything when shorter); reads at most the final 1 MiB.
pub fn tail_lines(path: &Path, n: usize) -> io::Result<String> {
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    let window = len.min(1 << 20);
    f.seek(SeekFrom::Start(len - window))?;
    let mut bytes = Vec::with_capacity(window as usize);
    f.read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    let mut lines: Vec<&str> = text.lines().collect();
    if window < len && !lines.is_empty() {
        lines.remove(0); // the first line is cut off by the window
    }
    let from = lines.len().saturating_sub(n);
    Ok(lines[from..].join("\n"))
}

/// Prints new bytes of `path` to `out` as they appear, following rotation, until `stop` returns
/// true. Starts at the current end of the file.
pub fn follow(path: &Path, out: &mut impl Write, mut stop: impl FnMut() -> bool) -> io::Result<()> {
    let mut f = File::open(path)?;
    let mut pos = f.seek(SeekFrom::End(0))?;
    let mut buf = Vec::new();
    while !stop() {
        let len = fs::metadata(path).map(|m| m.len()).unwrap_or(pos);
        if len < pos {
            // Rotated (or truncated): the new file starts over.
            f = File::open(path)?;
            pos = 0;
        }
        if len > pos {
            f.seek(SeekFrom::Start(pos))?;
            buf.clear();
            f.read_to_end(&mut buf)?;
            pos += buf.len() as u64;
            out.write_all(&buf)?;
            out.flush()?;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> tempfile::TempDir {
        crate::secure_fs::short_tempdir()
    }

    #[cfg(unix)]
    fn mode(p: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn path_is_under_logs_and_name_is_validated() {
        let rt = Path::new("/rt");
        assert_eq!(log_path(rt, "main").unwrap(), Path::new("/rt/logs/host-main.log"));
        assert!(log_path(rt, "../x").is_err());
        assert!(log_path(rt, "a/b").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn creates_private_dir_and_file() {
        let t = dir();
        let mut log = RotatingLog::open_host(t.path(), "main").unwrap();
        log.write_line("hello").unwrap();
        let p = log_path(t.path(), "main").unwrap();
        assert_eq!(mode(&p), 0o600);
        assert_eq!(mode(&log_dir(t.path())), 0o700);
        assert_eq!(fs::read_to_string(&p).unwrap(), "hello\n");
    }

    #[cfg(unix)]
    #[test]
    fn tightens_a_loose_existing_file_and_refuses_a_symlink() {
        use std::os::unix::fs::PermissionsExt;
        let t = dir();
        let p = log_path(t.path(), "main").unwrap();
        crate::secure_fs::ensure_private_dir(&log_dir(t.path())).unwrap();
        fs::write(&p, "old\n").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o644)).unwrap();
        drop(RotatingLog::open_host(t.path(), "main").unwrap());
        assert_eq!(mode(&p), 0o600);
        fs::remove_file(&p).unwrap();
        let target = t.path().join("elsewhere");
        fs::write(&target, "").unwrap();
        std::os::unix::fs::symlink(&target, &p).unwrap();
        assert!(RotatingLog::open_host(t.path(), "main").is_err(), "O_NOFOLLOW: never write through a planted symlink");
        assert_eq!(fs::read_to_string(&target).unwrap(), "");
    }

    #[test]
    fn rotates_by_size_and_keeps_a_bounded_number_of_generations() {
        let t = dir();
        let p = t.path().join("logs/host-x.log");
        let mut log = RotatingLog::open(&p, 100, 2).unwrap();
        for i in 0..40 {
            log.write_line(&format!("line-{i:03}-{}", "x".repeat(20))).unwrap();
        }
        assert!(fs::metadata(&p).unwrap().len() <= 100);
        assert!(generation(&p, 1).exists() && generation(&p, 2).exists());
        assert!(!generation(&p, 3).exists(), "at most `keep` generations");
        let newest = fs::read_to_string(&p).unwrap();
        assert!(newest.contains("line-039"), "the newest line is in the live file");
        assert!(!fs::read_to_string(generation(&p, 2)).unwrap().contains("line-039"));
    }

    #[test]
    fn an_oversized_existing_file_is_rotated_on_open() {
        let t = dir();
        let p = t.path().join("logs/host-x.log");
        crate::secure_fs::ensure_private_dir(p.parent().unwrap()).unwrap();
        fs::write(&p, "y".repeat(500)).unwrap();
        let log = RotatingLog::open(&p, 100, 3).unwrap();
        assert_eq!(log.size, 0);
        assert_eq!(fs::read_to_string(generation(&p, 1)).unwrap().len(), 500);
    }

    #[test]
    fn pump_copies_until_eof() {
        let t = dir();
        let p = t.path().join("logs/host-x.log");
        let log = std::sync::Mutex::new(RotatingLog::open(&p, 1 << 20, 1).unwrap());
        pump(&b"first\nsecond\n"[..], &log);
        assert_eq!(fs::read_to_string(&p).unwrap(), "first\nsecond\n");
    }

    #[test]
    fn tail_returns_the_last_lines() {
        let t = dir();
        let p = t.path().join("l.log");
        fs::write(&p, (1..=10).map(|i| format!("l{i}\n")).collect::<String>()).unwrap();
        assert_eq!(tail_lines(&p, 3).unwrap(), "l8\nl9\nl10");
        assert_eq!(tail_lines(&p, 99).unwrap().lines().count(), 10);
        assert_eq!(tail_lines(&p, 0).unwrap(), "");
        assert!(tail_lines(&t.path().join("none"), 3).is_err());
    }

    #[test]
    fn follow_streams_appended_bytes_and_survives_rotation() {
        let t = dir();
        let p = t.path().join("logs/host-x.log");
        let mut log = RotatingLog::open(&p, 64, 1).unwrap();
        log.write_line("before").unwrap();
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let pc = p.clone();
        let h = std::thread::spawn(move || {
            let mut out = Vec::new();
            follow(&pc, &mut out, || rx.try_recv().is_ok()).unwrap();
            String::from_utf8(out).unwrap()
        });
        std::thread::sleep(Duration::from_millis(400));
        for i in 0..6 {
            log.write_line(&format!("after-{i}-{}", "z".repeat(20))).unwrap();
            std::thread::sleep(Duration::from_millis(250));
        }
        std::thread::sleep(Duration::from_millis(400));
        tx.send(()).unwrap();
        let seen = h.join().unwrap();
        assert!(!seen.contains("before"), "starts at the end of the file");
        assert!(seen.contains("after-5"), "kept following after rotation: {seen:?}");
    }
}
