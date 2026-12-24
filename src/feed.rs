//! Finds and downloads the current disk image from Canva's own release server, the one that the application's
//! built-in updater uses (`Resources/app-update.yml`).
use crate::config::Config;
use crate::download::{Client, File, Sum};
use crate::installer::{self, Progress, Receipt, Signer};
use crate::paths::{check_relative, private_dir, remove_if_exists, write_atomic, Lock, Paths};
use crate::prefix::now;
use crate::runtime::Runtime;
use anyhow::{ensure, Context, Result};
use base64::Engine;
use serde::Deserialize;
use std::fs;
use std::path::PathBuf;

pub const OFFICIAL: &str = "https://desktop-release.canva.com";
const CHECK_EVERY: u64 = 24 * 60 * 60;
const MAX_IMAGE: u64 = 2 << 30;
pub struct Feed {
    base: String,
    signer: Signer,
    client: Client,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    pub file: String,
    pub size: u64,
    pub sha512: Vec<u8>,
}

#[derive(Deserialize)]
struct Listing {
    version: String,
    files: Vec<Entry>,
}
#[derive(Deserialize)]
struct Entry {
    url: String,
    sha512: String,
    size: u64,
}

/// Numeric parts of a version, for comparison. None when it is not made of numbers.
fn numbers(v: &str) -> Option<Vec<u64>> {
    v.split('.').map(|p| p.parse().ok()).collect()
}

pub fn is_newer(candidate: &str, installed: &str) -> bool {
    matches!((numbers(candidate), numbers(installed)), (Some(a), Some(b)) if a > b)
}

fn parse(text: &str) -> Result<Release> {
    let l: Listing = serde_yaml_ng::from_str(text).context("Canva's release list has an unknown format")?;
    ensure!(numbers(&l.version).is_some(), "Canva's release list names no usable version");
    let e = l.files.into_iter().find(|f| f.url.ends_with(".dmg")).context("Canva's release list has no disk image")?;
    // A plain file name: the image always comes from the same server as the list.
    ensure!(check_relative(&e.url).is_ok() && !e.url.contains(['/', '?', '#', '%', ':']), "Canva's release list has an unexpected address");
    ensure!((1..=MAX_IMAGE).contains(&e.size), "Canva's release list has an implausible size");
    let sha512 = base64::engine::general_purpose::STANDARD.decode(&e.sha512).context("bad checksum in Canva's release list")?;
    ensure!(sha512.len() == 64, "bad checksum in Canva's release list");
    Ok(Release { version: l.version, file: e.url, size: e.size, sha512 })
}

impl Feed {
    pub fn official() -> Self {
        Self::new(OFFICIAL, true)
    }

    /// Not `official`: another server, for tests. It may use plain HTTP and images that Canva did not sign.
    pub fn new(base: &str, official: bool) -> Self {
        Self { base: base.to_owned(), signer: if official { Signer::MustBeCanva } else { Signer::Any }, client: Client::new(official) }
    }

    pub fn latest(&self) -> Result<Release> {
        let list =
            self.client.get(&format!("{}/latest-mac.yml", self.base), 1 << 20).context("Canva's release server cannot be reached")?;
        parse(std::str::from_utf8(&list).context("Canva's release list has an unknown format")?)
    }

    /// Downloads the image, continuing an earlier attempt, and checks it against the published SHA-512.
    pub fn download(&self, paths: &Paths, release: &Release, progress: Progress) -> Result<PathBuf> {
        private_dir(&paths.downloads())?;
        // Files of other releases are of no more use.
        for f in fs::read_dir(paths.downloads())?.flatten() {
            if !f.file_name().to_str().is_some_and(|n| n.trim_end_matches(".part") == release.file) {
                remove_if_exists(&f.path())?;
            }
        }
        let file = File {
            url: format!("{}/{}", self.base, release.file),
            name: &release.file,
            size: release.size,
            sum: Sum::Sha512(release.sha512.clone()),
            what: format!("Canva {}", release.version),
            publisher: "Canva",
        };
        self.client.download(&paths.downloads(), &file, progress)
    }

    /// Installs the current release, or updates to it. None when it is already there.
    pub fn install_latest(&self, paths: &Paths, config: &Config, progress: Progress) -> Result<Option<Receipt>> {
        // Before a long download, find out whether it could be installed at all.
        let runtime = Runtime::find(paths, config)?;
        runtime.require_stopped()?;
        progress("Looking for the current version");
        let release = self.latest()?;
        write_atomic(&paths.last_check(), now().to_string().as_bytes())?;
        if let Some(r) = installer::receipt(paths).filter(|_| paths.installed_app().exists()) {
            if !is_newer(&release.version, &r.version) {
                return Ok(None);
            }
        }
        let image = {
            let _lock = Lock::acquire(paths)?;
            self.download(paths, &release, progress)?
        };
        let receipt = installer::install(paths, config, &image, self.signer, progress)?;
        remove_if_exists(&paths.downloads())?;
        Ok(Some(receipt))
    }
}

/// Whether an automatic update check is wanted now: Canva is installed and the last check was a day ago.
pub fn check_due(paths: &Paths, config: &Config) -> bool {
    let last: u64 = fs::read_to_string(paths.last_check()).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
    config.auto_update && installer::receipt(paths).is_some() && now().abs_diff(last) >= CHECK_EVERY
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_numbers() {
        assert!(is_newer("1.130.1", "1.99.9"));
        for (a, b) in [("1.130.1", "1.130.1"), ("1.9.0", "1.10.0"), ("2.0-beta", "1.0"), ("", "1")] {
            assert!(!is_newer(a, b), "{a} {b}");
        }
    }

    #[test]
    fn listings() {
        let sum = base64::engine::general_purpose::STANDARD.encode([7; 64]);
        let make = |url: &str, sum: &str, size: &str| {
            format!("version: 1.2.3\nfiles:\n  - url: a.zip\n    sha512: x\n    size: 1\n  - url: {url}\n    sha512: {sum}\n    size: {size}\npath: a.zip\nreleaseDate: '2026-12-21T05:27:05.787Z'\n")
        };
        let r = parse(&make("C-1.2.3.dmg", &sum, "9")).unwrap();
        assert_eq!((r.version.as_str(), r.file.as_str(), r.size), ("1.2.3", "C-1.2.3.dmg", 9));
        for bad in [
            make("https://evil.example/C.dmg", &sum, "9"),
            make("../C.dmg", &sum, "9"),
            make("C.dmg?x=.dmg", &sum, "9"),
            make("C.dmg", "AAAA", "9"),
            make("C.dmg", &sum, "0"),
            make("C.dmg", &sum, "99999999999"),
            make("C.zip", &sum, "9"),
            "nonsense".into(),
        ] {
            assert!(parse(&bad).is_err(), "{bad}");
        }
    }
}
