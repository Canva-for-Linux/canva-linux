//! Reads Apple disk images. The image is never mounted and nothing in it is executed.
use crate::paths::{check_relative, link_stays_inside, private_dir};
use anyhow::{bail, ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// More than any plausible application; stops a crafted image from filling the disk.
const MAX_UNPACKED: u64 = 8 << 30;
const MAX_ENTRIES: usize = 200_000;

#[derive(Debug, Clone)]
pub struct Image {
    pub path: PathBuf,
    pub size: u64,
    pub sha256: String,
    /// Path of the only application, inside the image.
    pub app: String,
    unpacked: u64,
}

fn seven_zip() -> Result<PathBuf> {
    ["7z", "7zz", "7za"]
        .iter()
        .find_map(|n| crate::host::find_program(n))
        .context("7-Zip is needed to read disk images (Arch package: 7zip)")
}

/// Checks the UDIF trailer: that it is a disk image, complete, and matches its own checksum.
fn check_trailer(file: &mut File, size: u64) -> Result<()> {
    ensure!(size >= 512, "this is not a macOS disk image");
    let mut t = [0u8; 512];
    file.seek(SeekFrom::End(-512))?;
    file.read_exact(&mut t)?;
    ensure!(&t[..4] == b"koly", "this is not a macOS disk image, or its end is missing");
    let u64at = |o: usize| u64::from_be_bytes(t[o..o + 8].try_into().unwrap());
    let u32at = |o: usize| u32::from_be_bytes(t[o..o + 4].try_into().unwrap());
    let (data, data_len, xml, xml_len) = (u64at(24), u64at(32), u64at(216), u64at(224));
    for (o, l) in [(data, data_len), (xml, xml_len)] {
        ensure!(o.checked_add(l).is_some_and(|end| end <= size), "the disk image is damaged: its parts lie outside the file");
    }
    // Checksum type 2 is CRC-32 of the data fork.
    if u32at(80) == 2 && u32at(84) == 32 {
        file.seek(SeekFrom::Start(data))?;
        let mut crc = crc32fast::Hasher::new();
        let mut part = Read::by_ref(file).take(data_len);
        let mut buf = vec![0; 1 << 20];
        loop {
            let n = part.read(&mut buf)?;
            if n == 0 {
                break;
            }
            crc.update(&buf[..n]);
        }
        ensure!(crc.finalize() == u32at(88), "the disk image is damaged: its checksum is wrong");
    }
    Ok(())
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut h = Sha256::new();
    std::io::copy(&mut File::open(path)?, &mut h)?;
    Ok(hex::encode(h.finalize()))
}

impl Image {
    pub fn open(path: &Path) -> Result<Self> {
        let path = path.canonicalize().with_context(|| format!("opening {}", path.display()))?;
        let mut file = File::open(&path)?;
        let meta = file.metadata()?;
        ensure!(meta.is_file(), "{} is not a file", path.display());
        check_trailer(&mut file, meta.len())?;
        let sha256 = sha256_file(&path)?;

        let out = Command::new(seven_zip()?).args(["l", "-slt", "-ba", "-sccUTF-8", "--"]).arg(&path).stdin(Stdio::null()).output()?;
        let listing = String::from_utf8(out.stdout).context("the image has file names that are not UTF-8")?;
        ensure!(out.status.success() && !listing.is_empty(), "the disk image cannot be read: it may be encrypted or damaged");
        let (app, unpacked) = find_app(&listing)?;
        Ok(Self { path, size: meta.len(), sha256, app, unpacked })
    }

    /// Unpacks the application into `dir`, which must not exist yet, and returns its path there.
    pub fn extract_app(&self, dir: &Path) -> Result<PathBuf> {
        ensure!(!dir.exists(), "{} already exists", dir.display());
        private_dir(dir)?;
        let free = rustix::fs::statvfs(dir)?;
        ensure!(free.f_bavail * free.f_frsize > self.unpacked + (256 << 20), "not enough free disk space");
        let mut o = std::ffi::OsString::from("-o");
        o.push(dir);
        let extract = |links: &[&str]| -> Result<std::process::ExitStatus> {
            // -sns-: no extended attributes as separate files
            let mut c = Command::new(seven_zip()?);
            c.args(["x", "-y", "-bso0", "-bsp0", "-bse0", "-sns-"]).args(links).arg(&o).arg("--").arg(&self.path).arg(&self.app);
            Ok(c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status()?)
        };
        // -snld-: no links that leave the target. New versions of 7-Zip do that without being told and refuse the switch as
        // a command line error (7); nothing is unpacked then.
        let mut status = extract(&["-snld-"])?;
        if status.code() == Some(7) {
            status = extract(&[])?;
        }
        ensure!(status.success(), "unpacking the disk image failed");
        let app = dir.join(&self.app);
        ensure!(fs::symlink_metadata(&app).is_ok_and(|m| m.is_dir()), "the application was not unpacked");
        sanitize(&app)?;
        Ok(app)
    }
}

/// Finds the one top-level application of a `7z l -slt` listing and checks every name in the image.
fn find_app(listing: &str) -> Result<(String, u64)> {
    let mut apps = Vec::new();
    let mut total = 0u64;
    let mut entries = 0;
    for block in listing.split("\n\n") {
        let field = |k: &str| block.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix(" = "));
        let Some(name) = field("Path") else { continue };
        entries += 1;
        total = total.saturating_add(field("Size").and_then(|s| s.parse().ok()).unwrap_or(0));
        check_relative(name)?;
        let parts: Vec<_> = name.split('/').collect();
        // at the root of the volume; 7-Zip shows the volume as a directory
        if parts.len() <= 2 && name.ends_with(".app") && field("Folder") == Some("+") {
            apps.push(name.to_owned());
        }
    }
    ensure!(entries <= MAX_ENTRIES && total <= MAX_UNPACKED, "the disk image is implausibly large");
    match apps.len() {
        1 => Ok((apps.remove(0), total)),
        0 => bail!("the disk image contains no application"),
        n => bail!("the disk image contains {n} applications; expected one"),
    }
}

/// Refuses links that leave the application and anything that is not a file, directory or link, and removes
/// special permission bits.
fn sanitize(app: &Path) -> Result<()> {
    let mut stack = vec![app.to_owned()];
    while let Some(dir) = stack.pop() {
        for e in fs::read_dir(&dir)? {
            let path = e?.path();
            let meta = fs::symlink_metadata(&path)?;
            let kind = meta.file_type();
            if kind.is_symlink() {
                let rel = path.strip_prefix(app)?;
                ensure!(link_stays_inside(rel, &fs::read_link(&path)?), "{} points outside the application", rel.display());
            } else if kind.is_dir() {
                fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
                stack.push(path);
            } else if kind.is_file() {
                let mode = if meta.permissions().mode() & 0o111 != 0 { 0o755 } else { 0o644 };
                fs::set_permissions(&path, fs::Permissions::from_mode(mode))?;
            } else {
                bail!("{} is a special file", path.display());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(p: &str, dir: bool) -> String {
        format!("Path = {p}\nFolder = {}\nSize = 10", if dir { "+" } else { "-" })
    }

    #[test]
    fn listing() {
        let ok = [block("V", true), block("V/Canva.app", true), block("V/Canva.app/Contents/Frameworks/H.app", true)].join("\n\n");
        assert_eq!(find_app(&ok).unwrap(), ("V/Canva.app".into(), 30));
        assert!(find_app(&block("V/readme", false)).is_err());
        assert!(find_app(&[block("V/A.app", true), block("V/B.app", true)].join("\n\n")).is_err());
        assert!(find_app(&[ok, block("../evil", false)].join("\n\n")).is_err());
    }
}
