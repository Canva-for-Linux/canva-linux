//! Backs up and restores the dedicated prefix. A backup contains the signed-in session.
use crate::paths::{private_dir, remove_if_exists, Lock, Paths};
use crate::runtime::Runtime;
use anyhow::{ensure, Context, Result};
use std::fs;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const SUFFIX: &str = ".tar.zst";

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn backup(paths: &Paths, runtime: &Runtime) -> Result<PathBuf> {
    let _lock = Lock::acquire(paths)?;
    runtime.require_stopped()?;
    let prefix = paths.prefix();
    ensure!(prefix.is_dir(), "there is no prefix to back up");
    private_dir(&paths.backups())?;
    let mut stamp = now();
    while paths.backups().join(format!("prefix-{stamp}{SUFFIX}")).exists() {
        stamp += 1;
    }
    let dest = paths.backups().join(format!("prefix-{stamp}{SUFFIX}"));
    let tmp = paths.backups().join(".partial");
    remove_if_exists(&tmp)?;
    let file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
    let mut enc = zstd::Encoder::new(file, 3)?;
    enc.include_checksum(true)?;
    let mut tar = tar::Builder::new(enc);
    tar.follow_symlinks(false);
    if let Err(e) = add_tree(&mut tar, &prefix, Path::new("prefix")) {
        drop(tar);
        let _ = remove_if_exists(&tmp);
        return Err(e);
    }
    let file = tar.into_inner()?.finish()?;
    file.sync_all()?;
    fs::rename(&tmp, &dest)?;
    Ok(dest)
}

/// An overlay marks a directory that hides the one of the system image with this attribute. The archive does not hold
/// attributes, so the hidden files would come back.
fn is_opaque(dir: &Path) -> bool {
    let mut value = [0; 1];
    ["user.overlay.opaque", "trusted.overlay.opaque"]
        .iter()
        .any(|n| rustix::fs::lgetxattr(dir, *n, &mut value[..]).is_ok_and(|len| len > 0))
}

fn add_tree<W: std::io::Write>(tar: &mut tar::Builder<W>, src: &Path, name: &Path) -> Result<()> {
    ensure!(!is_opaque(src), "{} replaces a system directory and cannot be backed up", src.display());
    tar.append_dir(name, src)?;
    for e in fs::read_dir(src).with_context(|| format!("reading {}", src.display()))? {
        let e = e?;
        let (path, name) = (e.path(), name.join(e.file_name()));
        let kind = e.file_type()?;
        if kind.is_dir() {
            add_tree(tar, &path, &name)?;
        } else if kind.is_socket() || kind.is_fifo() {
            // made again at every start
        } else {
            // An overlay marks a file deleted from the system image with a 0:0 character device, which an ordinary
            // user cannot create again; losing it would silently bring the file back.
            ensure!(!kind.is_char_device() && !kind.is_block_device(), "{} is a device file and cannot be backed up", path.display());
            tar.append_path_with_name(&path, &name).with_context(|| format!("backing up {}", path.display()))?;
        }
    }
    Ok(())
}

pub fn backups(paths: &Paths) -> Vec<PathBuf> {
    let mut v: Vec<_> = fs::read_dir(paths.backups())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("prefix-") && n.ends_with(SUFFIX)))
        .collect();
    v.sort();
    v
}

/// Prefixes that `restore` moved aside.
pub fn replaced(paths: &Paths) -> Vec<PathBuf> {
    let mut v: Vec<_> = fs::read_dir(&paths.data)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("prefix-replaced-"))
        .map(|e| e.path())
        .collect();
    v.sort();
    v
}

/// Replaces the prefix with a backup. The present prefix is moved aside and its new location returned.
pub fn restore(paths: &Paths, runtime: &Runtime, archive: &Path) -> Result<Option<PathBuf>> {
    let _lock = Lock::acquire(paths)?;
    runtime.require_stopped()?;
    let tmp = paths.data.join(".restore");
    remove_if_exists(&tmp)?;
    private_dir(&tmp)?;
    let result = (|| {
        let f = fs::File::open(archive).with_context(|| format!("opening {}", archive.display()))?;
        crate::runtime::unpack_tar(zstd::Decoder::new(f)?, &tmp)?;
        let new = tmp.join("prefix");
        ensure!(fs::symlink_metadata(&new).is_ok_and(|m| m.is_dir()), "this is not a prefix backup");
        let prefix = paths.prefix();
        let aside = prefix.exists().then(|| {
            let mut stamp = now();
            loop {
                let dir = paths.data.join(format!("prefix-replaced-{stamp}"));
                if fs::symlink_metadata(&dir).is_err() {
                    return dir;
                }
                stamp += 1;
            }
        });
        if let Some(a) = &aside {
            fs::rename(&prefix, a)?;
        }
        if let Err(e) = fs::rename(&new, &prefix) {
            if let Some(a) = &aside {
                fs::rename(a, &prefix)?;
            }
            return Err(e.into());
        }
        private_dir(&prefix)?;
        Ok(aside)
    })();
    let _ = remove_if_exists(&tmp);
    result
}
