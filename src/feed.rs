//! Finds and downloads the current disk image from Canva's own release server, the one that the application's
//! built-in updater uses (`Resources/app-update.yml`).
use crate::config::Config;
use crate::installer::{self, Progress, Receipt, Signer};
use crate::paths::{check_relative, private_dir, remove_if_exists, write_atomic, Lock, Paths};
use crate::prefix::now;
use crate::runtime::Runtime;
use anyhow::{bail, ensure, Context, Result};
use base64::Engine;
use serde::Deserialize;
use sha2::{Digest, Sha512};
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const OFFICIAL: &str = "https://desktop-release.canva.com";
const CHECK_EVERY: u64 = 24 * 60 * 60;
const MAX_IMAGE: u64 = 2 << 30;
/// One request of the download lasts at most this long; the next one continues it. So a stalled connection ends.
const REQUEST_TIME: Duration = Duration::from_secs(60);
/// Requests in a row that bring nothing new before the download is given up.
const MAX_FAILURES: u32 = 4;

pub struct Feed {
    base: String,
    signer: Signer,
    pause: Duration,
    agent: ureq::Agent,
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
        let agent = ureq::Agent::config_builder()
            // also applies to redirects
            .https_only(official)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .user_agent(concat!("canva-linux/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        Self {
            base: base.to_owned(),
            signer: if official { Signer::MustBeCanva } else { Signer::Any },
            pause: if official { Duration::from_secs(2) } else { Duration::ZERO },
            agent,
        }
    }

    pub fn latest(&self) -> Result<Release> {
        let mut r = self
            .agent
            .get(format!("{}/latest-mac.yml", self.base))
            .config()
            .timeout_global(Some(REQUEST_TIME))
            .build()
            .call()
            .context("Canva's release server cannot be reached")?;
        parse(&r.body_mut().with_config().limit(1 << 20).read_to_string()?)
    }

    /// Downloads the image, continuing an earlier attempt, and checks it against the published SHA-512.
    pub fn download(&self, paths: &Paths, release: &Release, progress: Progress) -> Result<PathBuf> {
        private_dir(&paths.downloads())?;
        let done = paths.downloads().join(&release.file);
        let part = paths.downloads().join(format!("{}.part", release.file));
        // Files of other releases are of no more use.
        for f in fs::read_dir(paths.downloads())?.flatten().map(|f| f.path()).filter(|f| *f != done && *f != part) {
            remove_if_exists(&f)?;
        }
        let mut hash = Sha512::new();
        if done.exists() {
            std::io::copy(&mut fs::File::open(&done)?, &mut hash)?;
            if hash.finalize_reset().as_slice() == release.sha512 {
                return Ok(done);
            }
            remove_if_exists(&done)?;
        }
        let have = fs::metadata(&part).map_or(0, |m| m.len());
        if have >= release.size {
            remove_if_exists(&part)?;
        }
        let free = rustix::fs::statvfs(paths.downloads())?;
        ensure!(free.f_bavail * free.f_frsize > release.size.saturating_sub(have) + (64 << 20), "not enough free disk space");
        let (mut best, mut failures) = (0, 0);
        loop {
            let result = self.fetch(release, &part, progress);
            let have = fs::metadata(&part).map_or(0, |m| m.len());
            match result {
                Ok(()) if have >= release.size => break,
                _ if have > best => (best, failures) = (have, 0),
                Err(e) if failures + 1 == MAX_FAILURES => return Err(e.context("the download stopped; it continues from here next time")),
                _ if failures + 1 == MAX_FAILURES => bail!("the download was interrupted; it continues from here next time"),
                _ => {
                    failures += 1;
                    std::thread::sleep(self.pause * failures);
                }
            }
        }
        std::io::copy(&mut fs::File::open(&part)?, &mut hash)?;
        if fs::metadata(&part)?.len() != release.size || hash.finalize().as_slice() != release.sha512 {
            remove_if_exists(&part)?;
            bail!("the downloaded file does not match the checksum that Canva publishes; it was deleted");
        }
        fs::rename(&part, &done)?;
        Ok(done)
    }

    /// One request: adds to `part` what the server sends.
    fn fetch(&self, release: &Release, part: &Path, progress: Progress) -> Result<()> {
        let mut have = fs::metadata(part).map_or(0, |m| m.len());
        let mut request = self.agent.get(format!("{}/{}", self.base, release.file)).config().timeout_recv_body(Some(REQUEST_TIME)).build();
        if have > 0 {
            request = request.header("Range", format!("bytes={have}-"));
        }
        let mut answer = request.call().context("the download failed")?;
        let resumed = have > 0
            && answer.status() == 206
            && answer
                .headers()
                .get("content-range")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.starts_with(&format!("bytes {have}-")));
        if !resumed {
            ensure!(answer.status() == 200, "the download failed: the server answered {}", answer.status());
            have = 0;
        }
        let mut file = fs::OpenOptions::new().create(true).write(true).append(resumed).truncate(!resumed).mode(0o600).open(part)?;
        // One byte more than announced is enough to notice that the file is not the announced one.
        let mut body = answer.body_mut().as_reader().take(release.size - have + 1);
        let mut buf = vec![0; 256 << 10];
        let mut shown = u64::MAX;
        loop {
            let percent = have * 100 / release.size;
            if percent != shown {
                shown = percent;
                progress(&format!("Downloading Canva {}: {percent}% of {} MB", release.version, release.size / 1_000_000));
            }
            let n = body.read(&mut buf).context("the connection was interrupted")?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n])?;
            have += n as u64;
        }
        file.sync_all()?;
        Ok(())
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
