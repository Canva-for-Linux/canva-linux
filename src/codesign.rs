//! Checks that a macOS bundle is intact, using the hashes in its code signature.
//!
//! This proves that the files are the ones that were signed together. Who signed them is `Seal::signer`, which
//! `origin` proves; `Seal::team_id` is only what the signature claims.
use anyhow::{bail, ensure, Context, Result};
use goblin::mach::{load_command::CommandVariant, Mach, MachO};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

const EMBEDDED_SIGNATURE: u32 = 0xfade_0cc0;
const CODE_DIRECTORY: u32 = 0xfade_0c02;
const SLOT_CMS: u32 = 0x10000;
const FLAG_ADHOC: u32 = 0x2;
const SPECIAL_INFO: usize = 1;
const SPECIAL_RESOURCES: usize = 3;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Seal {
    pub identifier: String,
    pub team_id: Option<String>,
    /// Signed without a certificate.
    pub adhoc: bool,
    /// The team that Apple's certificates prove to be the signer, or why none is proven.
    pub signer: Option<std::result::Result<String, String>>,
    pub checked_files: usize,
    /// Files the signature says nothing about.
    pub unsealed: Vec<PathBuf>,
}

struct Directory<'a> {
    raw: &'a [u8],
    cms: Option<&'a [u8]>,
}

fn be32(d: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_be_bytes(d.get(at..at + 4).context("truncated signature")?.try_into()?))
}

fn cstr(d: &[u8], at: usize) -> Result<String> {
    let s = d.get(at..).context("truncated signature")?;
    Ok(String::from_utf8_lossy(&s[..s.iter().position(|b| *b == 0).context("truncated signature")?]).into_owned())
}

impl<'a> Directory<'a> {
    /// The SHA-256 code directory of one architecture slice.
    fn find(slice: &'a [u8], macho: &MachO) -> Result<Self> {
        let cmd = macho
            .load_commands
            .iter()
            .find_map(|c| if let CommandVariant::CodeSignature(s) = &c.command { Some(s) } else { None })
            .context("not signed")?;
        let blob = slice.get(cmd.dataoff as usize..).context("truncated signature")?;
        ensure!(be32(blob, 0)? == EMBEDDED_SIGNATURE, "unknown signature format");
        let (mut raw, mut cms) = (None, None);
        for i in 0..be32(blob, 8)?.min(64) as usize {
            let (slot, off) = (be32(blob, 12 + i * 8)?, be32(blob, 16 + i * 8)? as usize);
            let len = be32(blob, off + 4)? as usize;
            let item = blob.get(off..off + len).context("truncated signature")?;
            if slot == SLOT_CMS {
                cms = item.get(8..).filter(|c| !c.is_empty());
            } else if be32(item, 0)? == CODE_DIRECTORY && item.get(36) == Some(&32) && item.get(37) == Some(&2) {
                raw = Some(item);
            }
        }
        Ok(Self { raw: raw.context("no SHA-256 code directory")?, cms })
    }

    fn cdhash(&self) -> [u8; 20] {
        Sha256::digest(self.raw)[..20].try_into().unwrap()
    }

    fn special(&self, slot: usize) -> Result<Option<&[u8]>> {
        if slot > be32(self.raw, 24)? as usize {
            return Ok(None);
        }
        let at = (be32(self.raw, 16)? as usize).checked_sub(slot * 32).context("bad signature")?;
        let h = self.raw.get(at..at + 32).context("truncated signature")?;
        Ok(h.iter().any(|b| *b != 0).then_some(h))
    }

    /// Compares every page of the executable with its hash.
    fn check_pages(&self, slice: &[u8]) -> Result<()> {
        let hashes = be32(self.raw, 16)? as usize;
        let slots = be32(self.raw, 28)? as usize;
        let limit = be32(self.raw, 32)? as usize;
        let shift = *self.raw.get(39).context("truncated signature")?;
        ensure!((12..=16).contains(&shift), "unexpected page size");
        let code = slice.get(..limit).context("the executable is shorter than its signature says")?;
        ensure!(code.chunks(1 << shift).count() == slots, "wrong number of pages");
        for (i, page) in code.chunks(1 << shift).enumerate() {
            let want = self.raw.get(hashes + i * 32..hashes + i * 32 + 32).context("truncated signature")?;
            ensure!(Sha256::digest(page).as_slice() == want, "page {i} does not match its hash");
        }
        Ok(())
    }
}

/// The slices of a thin or universal Mach-O file.
pub fn slices(data: &[u8]) -> Result<Vec<(&[u8], MachO<'_>)>> {
    match Mach::parse(data)? {
        Mach::Binary(m) => Ok(vec![(data, m)]),
        Mach::Fat(fat) => fat
            .iter_arches()
            .map(|a| {
                let a = a?;
                let (off, size) = (a.offset as usize, a.size as usize);
                let slice = off.checked_add(size).and_then(|end| data.get(off..end)).context("truncated universal binary")?;
                Ok((slice, MachO::parse(slice, 0)?))
            })
            .collect(),
    }
}

fn read_inside(root: &Path, rel: &str) -> Result<Vec<u8>> {
    crate::paths::check_relative(rel)?;
    fs::read(root.join(rel)).with_context(|| format!("{rel} is missing or unreadable"))
}

/// Where the sealed content of a bundle starts, and its main executable.
fn layout(bundle: &Path) -> Result<(PathBuf, PathBuf, PathBuf)> {
    if bundle.extension().is_some_and(|e| e == "framework") {
        // Current is a link to the version directory; resolve it so that paths below it are plain.
        let root = bundle.join("Versions/Current").canonicalize().context("framework without a current version")?;
        ensure!(root.starts_with(bundle.canonicalize()?), "framework version is outside the framework");
        let name = bundle.file_stem().context("unnamed framework")?;
        let exe = root.join(name);
        let info = root.join("Resources/Info.plist");
        return Ok((root, exe, info));
    }
    let root = bundle.join("Contents");
    let info = root.join("Info.plist");
    let plist = plist::Value::from_file(&info).context("reading Info.plist")?;
    let name =
        plist.as_dictionary().and_then(|d| d.get("CFBundleExecutable")).and_then(|v| v.as_string()).context("no CFBundleExecutable")?;
    ensure!(!name.contains('/'), "unsafe executable name");
    let exe = root.join("MacOS").join(name);
    Ok((root, exe, info))
}

/// Verifies a bundle and everything nested in it.
pub fn verify(bundle: &Path) -> Result<Seal> {
    verify_as(bundle, None)
        .with_context(|| format!("{} is damaged or was changed", bundle.file_name().unwrap_or_default().to_string_lossy()))
}

fn verify_as(bundle: &Path, want_cdhash: Option<&[u8]>) -> Result<Seal> {
    let (root, exe, info) = layout(bundle)?;
    let mut seal = Seal::default();
    let data = fs::read(&exe).context("main executable is missing")?;
    let resources = fs::read(root.join("_CodeSignature/CodeResources")).context("no sealed resources")?;
    let info = fs::read(info)?;
    let mut hashes = Vec::new();
    for (slice, macho) in slices(&data)? {
        let dir = Directory::find(slice, &macho)?;
        dir.check_pages(slice).context("main executable")?;
        for (slot, content, name) in [(SPECIAL_INFO, &info, "Info.plist"), (SPECIAL_RESOURCES, &resources, "CodeResources")] {
            if let Some(want) = dir.special(slot)? {
                ensure!(Sha256::digest(content).as_slice() == want, "{name} does not match the signature");
            } else if slot == SPECIAL_RESOURCES {
                bail!("the signature does not cover the resources");
            }
        }
        seal.identifier = cstr(dir.raw, be32(dir.raw, 20)? as usize)?;
        let team = if be32(dir.raw, 8)? >= 0x20200 { be32(dir.raw, 48)? as usize } else { 0 };
        seal.team_id = if team != 0 { Some(cstr(dir.raw, team)?) } else { None };
        seal.adhoc |= be32(dir.raw, 12)? & FLAG_ADHOC != 0 || dir.cms.is_none();
        // Nested code is covered by the outer signature, which holds its hash.
        if want_cdhash.is_none() {
            let signer = dir
                .cms
                .context("it is not signed by a developer")
                .and_then(|c| crate::origin::team(c, dir.raw, crate::origin::APPLE_ROOT))
                .map_err(|e| format!("{e:#}"));
            // Every architecture must have the same signer.
            seal.signer = Some(match (seal.signer.take(), signer) {
                (None, s) => s,
                (Some(Ok(a)), Ok(b)) if a == b => Ok(a),
                (Some(Err(e)), _) | (_, Err(e)) => Err(e),
                _ => Err("its parts have different signers".into()),
            });
        }
        hashes.push(dir.cdhash());
    }
    if let Some(want) = want_cdhash {
        ensure!(hashes.iter().any(|h| h == want), "nested code is not the one that was signed");
    }
    seal.checked_files += 3;

    let table = plist::Value::from_reader(std::io::Cursor::new(&resources))?;
    let files = table.as_dictionary().and_then(|d| d.get("files2")).and_then(|v| v.as_dictionary()).context("no resource table")?;
    let mut nested = Vec::new();
    for (name, entry) in files {
        let entry = entry.as_dictionary();
        let get = |k: &str| entry.and_then(|d| d.get(k));
        let optional = get("optional").and_then(|v| v.as_boolean()).unwrap_or(false);
        crate::paths::check_relative(name)?;
        let path = root.join(name);
        if optional && fs::symlink_metadata(&path).is_err() {
            continue;
        }
        if let Some(target) = get("symlink").and_then(|v| v.as_string()) {
            ensure!(fs::read_link(&path).ok().as_deref() == Some(Path::new(target)), "{name} is not the signed link");
        } else if let Some(cdhash) = get("cdhash").and_then(|v| v.as_data()) {
            nested.push(name.clone());
            if path.is_dir() {
                let inner = verify_as(&path, Some(cdhash)).with_context(|| name.clone())?;
                seal.checked_files += inner.checked_files;
                seal.unsealed.extend(inner.unsealed);
            } else {
                let data = read_inside(&root, name)?;
                let mut found = false;
                for (slice, macho) in slices(&data)? {
                    let dir = Directory::find(slice, &macho)?;
                    dir.check_pages(slice).with_context(|| name.clone())?;
                    found |= dir.cdhash() == cdhash;
                }
                ensure!(found, "{name} is not the one that was signed");
            }
        } else {
            let want = get("hash2").and_then(|v| v.as_data()).with_context(|| format!("{name} has no hash"))?;
            ensure!(!fs::symlink_metadata(&path).with_context(|| format!("{name} is missing"))?.is_symlink(), "{name} became a link");
            ensure!(Sha256::digest(read_inside(&root, name)?).as_slice() == want, "{name} does not match its hash");
        }
        seal.checked_files += 1;
    }
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        for item in fs::read_dir(&dir)? {
            let item = item?;
            let path = item.path();
            let rel = path.strip_prefix(&root)?.to_string_lossy().into_owned();
            if rel == "_CodeSignature" || nested.contains(&rel) {
                continue;
            }
            if item.file_type()?.is_dir() {
                stack.push(path);
            } else if !files.contains_key(&rel)
                && path != exe
                && !matches!(rel.as_str(), "Info.plist" | "PkgInfo" | "CodeResources")
                && item.file_name() != ".DS_Store"
            {
                seal.unsealed.push(path);
            }
        }
    }
    Ok(seal)
}
