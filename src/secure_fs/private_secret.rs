//! `read_private_secret`: read a small credential file (chat bridge tokens, plan section 4.5).
//!
//! Unix: opens with `O_NOFOLLOW | O_NONBLOCK` (a symlink or FIFO cannot redirect or stall the
//! read), `fstat`s the open descriptor (no TOCTOU between check and read) and refuses unless it
//! is a regular file owned by the effective uid with no group/other permission bits. Empty files
//! and files over [`MAX_PRIVATE_SECRET_BYTES`] are refused; one trailing newline is trimmed. The
//! value comes back as [`PrivateSecret`], which overwrites its buffer on drop (no `zeroize` dep)
//! and never prints its contents. Error messages never contain file contents.
//!
//! Non-unix: returns `ErrorKind::Unsupported` until the Windows ACL check lands (TODO tracked in
//! `docs/plans/chat-bridge-discord-slack.md` section 4.5).

use std::io;
use std::path::Path;

/// Largest accepted secret file.
pub const MAX_PRIVATE_SECRET_BYTES: usize = 4096;

/// A secret read from disk. Its bytes are overwritten when it is dropped.
pub struct PrivateSecret(String);

impl PrivateSecret {
    /// The secret text. Do not log or format it.
    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Debug for PrivateSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PrivateSecret([{} bytes redacted])", self.0.len())
    }
}

/// Overwrites every byte of `v`'s allocation (length and spare capacity) with zeros.
fn wipe(v: &mut Vec<u8>) {
    v.resize(v.capacity(), 0);
    for b in v.iter_mut() {
        // SAFETY: `b` is a valid, aligned, exclusive reference into the vector.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    v.clear();
}

impl Drop for PrivateSecret {
    fn drop(&mut self) {
        // SAFETY: the bytes are zeroed then cleared, so the String is empty (valid UTF-8) after.
        wipe(unsafe { self.0.as_mut_vec() });
    }
}

fn refuse(kind: io::ErrorKind, msg: &str) -> io::Error {
    io::Error::new(kind, msg.to_string())
}

/// Reads the private secret at `path`; see the module docs for every refusal.
pub fn read_private_secret(path: &Path) -> io::Result<PrivateSecret> {
    #[cfg(unix)]
    {
        read_unix(path)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Err(refuse(io::ErrorKind::Unsupported, "read_private_secret: owner-only ACL check is not implemented on this platform yet"))
    }
}

#[cfg(unix)]
fn read_unix(path: &Path) -> io::Result<PrivateSecret> {
    use std::io::Read;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use io::ErrorKind::{InvalidData, PermissionDenied};

    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let md = file.metadata()?; // fstat on the open descriptor
    if !md.is_file() {
        return Err(refuse(InvalidData, "secret file is not a regular file"));
    }
    if md.uid() != super::current_euid() {
        return Err(refuse(PermissionDenied, "secret file is owned by a different user"));
    }
    if md.mode() & 0o077 != 0 {
        return Err(refuse(PermissionDenied, "secret file has group or other permissions; chmod 600 required"));
    }
    if md.len() == 0 {
        return Err(refuse(InvalidData, "secret file is empty"));
    }
    if md.len() > MAX_PRIVATE_SECRET_BYTES as u64 {
        return Err(refuse(InvalidData, "secret file is larger than 4 KiB"));
    }
    // Fixed capacity: the buffer never reallocates, so no stray copy of the secret is left behind.
    let mut buf: Vec<u8> = Vec::with_capacity(MAX_PRIVATE_SECRET_BYTES + 1);
    let read = (&file).take(MAX_PRIVATE_SECRET_BYTES as u64 + 1).read_to_end(&mut buf);
    let fail = |buf: &mut Vec<u8>, e: io::Error| {
        wipe(buf);
        Err(e)
    };
    if let Err(e) = read {
        return fail(&mut buf, e);
    }
    if buf.len() > MAX_PRIVATE_SECRET_BYTES {
        return fail(&mut buf, refuse(InvalidData, "secret file is larger than 4 KiB"));
    }
    if buf.last() == Some(&b'\n') {
        buf.pop();
        if buf.last() == Some(&b'\r') {
            buf.pop();
        }
    }
    if buf.is_empty() {
        return fail(&mut buf, refuse(InvalidData, "secret file is empty"));
    }
    if std::str::from_utf8(&buf).is_err() {
        return fail(&mut buf, refuse(InvalidData, "secret file is not valid UTF-8"));
    }
    // SAFETY: validated as UTF-8 just above; moving the Vec keeps the single allocation.
    Ok(PrivateSecret(unsafe { String::from_utf8_unchecked(buf) }))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs::{self, Permissions};
    use std::os::unix::fs::PermissionsExt;

    fn write(dir: &Path, name: &str, bytes: &[u8], mode: u32) -> std::path::PathBuf {
        let p = dir.join(name);
        fs::write(&p, bytes).unwrap();
        fs::set_permissions(&p, Permissions::from_mode(mode)).unwrap();
        p
    }

    #[test]
    fn ok_case_trims_one_trailing_newline() {
        let tmp = tempfile::tempdir().unwrap();
        let p = write(tmp.path(), "tok", b"abc.def-123\n", 0o600);
        let s = read_private_secret(&p).unwrap();
        assert_eq!(s.expose(), "abc.def-123");
        assert!(!format!("{s:?}").contains("abc"), "Debug must not print the secret");
        let p = write(tmp.path(), "two", b"x\n\n", 0o400);
        assert_eq!(read_private_secret(&p).unwrap().expose(), "x\n", "only one newline is trimmed");
        let p = write(tmp.path(), "crlf", b"tok\r\n", 0o600);
        assert_eq!(read_private_secret(&p).unwrap().expose(), "tok");
    }

    #[test]
    fn mode_0644_and_0640_refused() {
        let tmp = tempfile::tempdir().unwrap();
        for mode in [0o644, 0o640, 0o604] {
            let p = write(tmp.path(), &format!("m{mode:o}"), b"secret-value\n", mode);
            let e = read_private_secret(&p).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::PermissionDenied, "{mode:o}");
            assert!(!e.to_string().contains("secret-value"));
        }
    }

    #[test]
    fn symlink_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let target = write(tmp.path(), "real", b"secret-value\n", 0o600);
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let e = read_private_secret(&link).unwrap_err();
        assert_eq!(e.raw_os_error(), Some(libc::ELOOP), "{e}");
    }

    #[test]
    fn empty_newline_only_and_oversized_refused() {
        let tmp = tempfile::tempdir().unwrap();
        for (name, bytes) in [("empty", &b""[..]), ("nl", &b"\n"[..])] {
            let p = write(tmp.path(), name, bytes, 0o600);
            assert_eq!(read_private_secret(&p).unwrap_err().kind(), io::ErrorKind::InvalidData, "{name}");
        }
        let p = write(tmp.path(), "big", &vec![b'a'; MAX_PRIVATE_SECRET_BYTES + 1], 0o600);
        assert_eq!(read_private_secret(&p).unwrap_err().kind(), io::ErrorKind::InvalidData);
        let p = write(tmp.path(), "max", &vec![b'a'; MAX_PRIVATE_SECRET_BYTES], 0o600);
        assert_eq!(read_private_secret(&p).unwrap().len(), MAX_PRIVATE_SECRET_BYTES);
    }

    #[test]
    fn directory_and_fifo_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().join("dir");
        fs::create_dir(&d).unwrap();
        fs::set_permissions(&d, Permissions::from_mode(0o700)).unwrap();
        assert!(read_private_secret(&d).is_err());
        let fifo = tmp.path().join("fifo");
        let c = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        assert_eq!(read_private_secret(&fifo).unwrap_err().kind(), io::ErrorKind::InvalidData, "FIFO must not block or be read");
    }

    #[test]
    fn wipe_zeroes_the_buffer() {
        let mut v = b"hunter2".to_vec();
        wipe(&mut v);
        assert!(v.is_empty());
    }
}
