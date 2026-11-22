//! Local file permissions. No world-readable profile data.
//!
//! A symlink is never a place to read or write profile bytes. The temp
//! file used for an atomic replace is created with `O_NOFOLLOW`, and an
//! existing symlink at that name is unlinked (the link itself, not its
//! target) before the new file is created. A profile directory that is
//! itself a symlink is left alone: relocating the directory is the
//! user's choice, and chmod must not follow it onto some other tree.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::{FrihartError, Result};

#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

const FILE_MODE: u32 = 0o600;
const DIR_MODE: u32 = 0o700;
/// Profile files are small. A larger read is refused rather than loaded.
const MAX_PRIVATE_READ: u64 = 32 * 1024 * 1024;

pub fn ensure_private_dir(path: &Path) -> Result<()> {
    fs::create_dir_all(path)?;
    if is_symlink(path) {
        return Ok(());
    }
    lockdown(path, DIR_MODE)?;
    Ok(())
}

pub fn write_private(path: &Path, data: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent()
        && parent != Path::new("")
    {
        ensure_private_dir(parent)?;
    }
    write_private_file(path, data)
}

/// Write `data` to `path` as a regular file mode `0600`. Does not create
/// or chmod the parent. An existing symlink at `path` is replaced by the
/// new file; the symlink's target is not modified.
pub fn write_private_file(path: &Path, data: &[u8]) -> Result<()> {
    let tmp = part_path(path);
    {
        let mut file = open_no_follow(&tmp)?;
        file.write_all(data)?;
        file.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    lockdown(path, FILE_MODE)?;
    Ok(())
}

/// Read a regular file. `Ok(None)` if it is absent. A symlink or any
/// other non-file is an error, and the target is not opened.
pub fn read_private(path: &Path) -> Result<Option<String>> {
    read_private_limited(path, MAX_PRIVATE_READ)
}

pub fn read_private_limited(path: &Path, max_bytes: u64) -> Result<Option<String>> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    if meta.file_type().is_symlink() {
        return Err(FrihartError::profile("refusing to read a symlink"));
    }
    if !meta.is_file() {
        return Err(FrihartError::profile("refusing to read a non-file"));
    }
    if meta.len() > max_bytes {
        return Err(FrihartError::profile("file is too large"));
    }
    let mut opts = OpenOptions::new();
    opts.read(true);
    no_follow(&mut opts);
    let mut file = opts.open(path)?;
    let mut text = String::new();
    file.read_to_string(&mut text)?;
    Ok(Some(text))
}

/// Open `path` for writing, creating it if needed, without following a
/// symlink. The caller receives the file descriptor of a regular file.
pub fn open_no_follow(path: &Path) -> Result<File> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            fs::remove_file(path)?;
        } else if !meta.is_file() {
            return Err(FrihartError::profile("refusing to write a non-file"));
        }
    }
    match open_write(path, false) {
        Ok(file) => Ok(file),
        Err(err) if is_loop(&err) => {
            if fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
                fs::remove_file(path)?;
                open_write(path, true)
            } else {
                Err(err)
            }
        }
        Err(err) => Err(err),
    }
}

fn open_write(path: &Path, exclusive: bool) -> Result<File> {
    let mut opts = OpenOptions::new();
    opts.write(true);
    if exclusive {
        opts.create_new(true);
    } else {
        opts.create(true).truncate(true);
    }
    #[cfg(unix)]
    opts.mode(FILE_MODE);
    no_follow(&mut opts);
    opts.open(path).map_err(FrihartError::from)
}

fn no_follow(opts: &mut OpenOptions) {
    #[cfg(unix)]
    opts.custom_flags(libc::O_NOFOLLOW);
    let _ = opts;
}

fn is_loop(err: &FrihartError) -> bool {
    match err {
        FrihartError::Io(err) => err.raw_os_error() == Some(unix_eloop()),
        _ => false,
    }
}

fn unix_eloop() -> i32 {
    #[cfg(unix)]
    {
        libc::ELOOP
    }
    #[cfg(not(unix))]
    {
        0
    }
}

fn is_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

fn part_path(path: &Path) -> PathBuf {
    let Some(name) = path.file_name() else {
        return path.with_extension("part");
    };
    let mut name = name.to_os_string();
    name.push(".part");
    path.with_file_name(name)
}

pub fn write_private_str(path: &Path, text: &str) -> Result<()> {
    write_private(path, text.as_bytes())
}

fn lockdown(path: &Path, mode: u32) -> Result<()> {
    #[cfg(unix)]
    {
        let mut opts = OpenOptions::new();
        opts.read(true);
        no_follow(&mut opts);
        let file = opts.open(path)?;
        let mut perms = file.metadata()?.permissions();
        perms.set_mode(mode);
        file.set_permissions(perms)?;
    }
    let _ = (path, mode);
    Ok(())
}

/// Host only. Never userinfo, path, or query.
pub fn safe_host(url: &url::Url) -> String {
    url.host_str().unwrap_or("-").to_string()
}

/// Overwrite a regular file, then unlink it. A symlink is unlinked without
/// touching its target, so a link planted in a profile cannot redirect the wipe.
pub fn shred_file(path: &Path) -> Result<()> {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return Ok(());
    };
    if meta.file_type().is_symlink() {
        fs::remove_file(path)?;
        return Ok(());
    }
    if !meta.is_file() {
        return Ok(());
    }
    let len = meta.len();
    let mut opts = OpenOptions::new();
    opts.write(true);
    no_follow(&mut opts);
    let mut file = match opts.open(path) {
        Ok(file) => file,
        Err(_) if is_symlink(path) => {
            fs::remove_file(path)?;
            return Ok(());
        }
        Err(err) => return Err(err.into()),
    };
    let mut chunk = vec![0u8; 65_536];
    for _ in 0..3 {
        fill_random(&mut chunk)?;
        file.seek(SeekFrom::Start(0))?;
        let mut left = len;
        while left > 0 {
            let n = chunk.len().min(left as usize);
            file.write_all(&chunk[..n])?;
            left -= n as u64;
        }
        file.sync_all()?;
    }
    chunk.fill(0);
    file.seek(SeekFrom::Start(0))?;
    let mut left = len;
    while left > 0 {
        let n = chunk.len().min(left as usize);
        file.write_all(&chunk[..n])?;
        left -= n as u64;
    }
    file.sync_all()?;
    drop(file);
    fs::remove_file(path)?;
    Ok(())
}

/// Like [`shred_file`] for a directory tree. Symlinks are unlinked, never followed.
pub fn shred_tree(path: &Path) -> Result<()> {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return Ok(());
    };
    if !meta.is_dir() {
        return shred_file(path);
    }
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let p = entry.path();
        if entry.file_type()?.is_dir() {
            shred_tree(&p)?;
        } else {
            shred_file(&p)?;
        }
    }
    let _ = fs::remove_dir(path);
    Ok(())
}

fn fill_random(buf: &mut [u8]) -> Result<()> {
    let mut src = File::open("/dev/urandom")?;
    src.read_exact(buf)?;
    Ok(())
}

pub fn sanitize_error(msg: &str) -> String {
    let lower = msg.to_ascii_lowercase();
    if lower.contains("key") || lower.contains("password") || lower.contains("authorization") {
        return "request failed".into();
    }
    msg.lines()
        .next()
        .unwrap_or("error")
        .chars()
        .take(120)
        .collect()
}

#[cfg(test)]
mod shred_tests {
    use super::*;

    fn tmp(tag: &str) -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("frihart-shred-{tag}-{stamp}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn shred_file_removes_a_regular_file() {
        let dir = tmp("file");
        let f = dir.join("a.txt");
        fs::write(&f, b"secret").unwrap();
        shred_file(&f).unwrap();
        assert!(!f.exists());
        // Missing path is fine.
        shred_file(&f).unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn shred_never_follows_symlinks() {
        let dir = tmp("link");
        let outside = tmp("outside");
        let target_file = outside.join("keep.txt");
        fs::write(&target_file, b"keep me").unwrap();
        let tree = dir.join("tree");
        fs::create_dir_all(&tree).unwrap();
        std::os::unix::fs::symlink(&target_file, tree.join("file-link")).unwrap();
        std::os::unix::fs::symlink(&outside, tree.join("dir-link")).unwrap();

        shred_tree(&tree).unwrap();

        assert!(!tree.exists(), "tree and its links are gone");
        assert_eq!(fs::read(&target_file).unwrap(), b"keep me");
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&outside);
    }

    #[cfg(unix)]
    #[test]
    fn write_does_not_follow_a_symlink() {
        let dir = tmp("write");
        let outside = tmp("write-out");
        let target = outside.join("keep.txt");
        fs::write(&target, b"keep me").unwrap();
        let dest = dir.join("cookies.json");
        std::os::unix::fs::symlink(&target, dir.join("cookies.json.part")).unwrap();
        write_private_file(&dest, b"new").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"keep me");
        assert_eq!(fs::read(&dest).unwrap(), b"new");
        assert!(fs::symlink_metadata(&dest).unwrap().is_file());

        fs::remove_file(&dest).unwrap();
        std::os::unix::fs::symlink(&target, &dest).unwrap();
        write_private_file(&dest, b"replaced").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"keep me");
        assert_eq!(fs::read(&dest).unwrap(), b"replaced");
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&outside);
    }

    #[cfg(unix)]
    #[test]
    fn read_refuses_a_symlink_and_a_large_file() {
        let dir = tmp("read");
        let outside = tmp("read-out");
        let target = outside.join("secret.txt");
        fs::write(&target, b"secret").unwrap();
        let link = dir.join("cookies.json");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let err = read_private(&link).unwrap_err();
        assert!(err.to_string().contains("symlink"));
        assert_eq!(fs::read(&target).unwrap(), b"secret");

        let big = dir.join("notes.txt");
        fs::write(&big, b"hello").unwrap();
        let err = read_private_limited(&big, 4).unwrap_err();
        assert!(err.to_string().contains("too large"));
        assert_eq!(read_private(&dir.join("missing.json")).unwrap(), None);
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&outside);
    }

    #[cfg(unix)]
    #[test]
    fn directory_symlink_is_not_chmodded() {
        use std::os::unix::fs::PermissionsExt;
        let real = tmp("real-dir");
        let mut perms = fs::metadata(&real).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&real, perms).unwrap();
        let link = tmp("link-parent").join("profile");
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        ensure_private_dir(&link).unwrap();
        let mode = fs::metadata(&real).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
        let _ = fs::remove_dir_all(real);
        let _ = fs::remove_dir_all(link.parent().unwrap());
    }
}
