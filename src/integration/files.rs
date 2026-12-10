//! Safe edits of files that belong to another program: symlinks are followed (never replaced),
//! the existing mode is kept, the first change leaves a backup, and the new content is renamed
//! into place.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use crate::secure_fs;

/// Largest settings file edited.
const CAP: u64 = 4 * 1024 * 1024;
/// Suffix of the one-time backup.
pub const BACKUP_SUFFIX: &str = ".bilterm-bak";

/// The text of `path`; `None` when it does not exist.
pub fn read(path: &Path) -> io::Result<Option<String>> {
    let f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if !f.metadata()?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    let mut text = String::new();
    f.take(CAP + 1).read_to_string(&mut text)?;
    if text.len() as u64 > CAP {
        return Err(io::Error::other("file is too large to edit"));
    }
    Ok(Some(text))
}

#[cfg(unix)]
fn mode_of(path: &Path) -> io::Result<Option<u32>> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    match std::fs::metadata(path) {
        Ok(md) if md.uid() != secure_fs::current_euid() => Err(io::Error::other("owned by another user")),
        Ok(md) => Ok(Some(md.permissions().mode() & 0o7777)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(not(unix))]
fn mode_of(_path: &Path) -> io::Result<Option<u32>> {
    Ok(None)
}

/// Writes `bytes` to a fresh sibling and renames it over `path` with `mode`.
fn put(path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.tmp.{}", secure_fs::unique_suffix()));
    let result = (|| {
        let mut f = secure_fs::create_private_file(&tmp)?;
        f.write_all(bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(std::fs::Permissions::from_mode(mode))?;
        }
        #[cfg(not(unix))]
        let _ = mode;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// The file an edit of `path` lands in (the link target for a symlink).
fn target(path: &Path) -> io::Result<PathBuf> {
    match std::fs::symlink_metadata(path) {
        Ok(md) if md.file_type().is_symlink() => std::fs::canonicalize(path),
        _ => Ok(path.to_path_buf()),
    }
}

/// Replaces (or creates) `path`. An existing file keeps its mode and is copied to
/// `<name>.bilterm-bak` unless that backup already exists; a new one gets `new_mode`.
/// `backup` is off for files bilterm itself owns.
pub fn write(path: &Path, text: &str, new_mode: u32, backup: bool) -> io::Result<()> {
    let path = target(path)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mode = mode_of(&path)?;
    if backup && let Some(old) = read(&path)? {
        let mut bak = path.clone().into_os_string();
        bak.push(BACKUP_SUFFIX);
        let bak = PathBuf::from(bak);
        if std::fs::symlink_metadata(&bak).is_err() {
            put(&bak, old.as_bytes(), mode.unwrap_or(new_mode))?;
        }
    }
    put(&path, text.as_bytes(), mode.unwrap_or(new_mode))
}
