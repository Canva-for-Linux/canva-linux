//! Downloads over HTTPS that continue after an interruption and are kept only when their checksum is right.
use crate::installer::Progress;
use crate::paths::{private_dir, remove_if_exists};
use anyhow::{bail, ensure, Context, Result};
use sha2::{digest::DynDigest, Sha256, Sha512};
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// One request lasts at most this long; the next one continues it. So a stalled connection ends.
const REQUEST_TIME: Duration = Duration::from_secs(60);
/// Requests in a row that bring nothing new before a download is given up.
const MAX_FAILURES: u32 = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sum {
    Sha256(Vec<u8>),
    Sha512(Vec<u8>),
}

impl Sum {
    pub fn matches(&self, data: &mut impl Read) -> Result<bool> {
        let (mut hash, wanted): (Box<dyn DynDigest>, _) = match self {
            Self::Sha256(s) => (Box::<Sha256>::default(), s),
            Self::Sha512(s) => (Box::<Sha512>::default(), s),
        };
        let mut buf = vec![0; 256 << 10];
        loop {
            match data.read(&mut buf)? {
                0 => return Ok(*hash.finalize() == **wanted),
                n => hash.update(&buf[..n]),
            }
        }
    }
}

/// A file to download.
pub struct File<'a> {
    pub url: String,
    /// What it is called on disk.
    pub name: &'a str,
    pub size: u64,
    pub sum: Sum,
    /// For people, such as "Canva 1.2.3".
    pub what: String,
    /// Who published the checksum.
    pub publisher: &'a str,
}

pub struct Client {
    agent: ureq::Agent,
    pause: Duration,
}

impl Client {
    /// `strict` allows HTTPS only, also after a redirect. Tests go without.
    pub fn new(strict: bool) -> Self {
        let agent = ureq::Agent::config_builder()
            .https_only(strict)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .user_agent(concat!("canva-linux/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        Self { agent, pause: if strict { Duration::from_secs(2) } else { Duration::ZERO } }
    }

    /// A small file, whole.
    pub fn get(&self, url: &str, limit: u64) -> Result<Vec<u8>> {
        let mut answer = self.agent.get(url).config().timeout_global(Some(REQUEST_TIME)).build().call()?;
        Ok(answer.body_mut().with_config().limit(limit).read_to_vec()?)
    }

    /// Downloads into `dir`, continuing an earlier attempt, and checks the result.
    pub fn download(&self, dir: &Path, file: &File, progress: Progress) -> Result<PathBuf> {
        private_dir(dir)?;
        let done = dir.join(file.name);
        let part = dir.join(format!("{}.part", file.name));
        if done.exists() {
            if file.sum.matches(&mut fs::File::open(&done)?)? {
                return Ok(done);
            }
            remove_if_exists(&done)?;
        }
        let have = fs::metadata(&part).map_or(0, |m| m.len());
        if have >= file.size {
            remove_if_exists(&part)?;
        }
        let free = rustix::fs::statvfs(dir)?;
        ensure!(free.f_bavail * free.f_frsize > file.size.saturating_sub(have) + (64 << 20), "not enough free disk space");
        let (mut best, mut failures) = (0, 0);
        loop {
            let result = self.fetch(file, &part, progress);
            let have = fs::metadata(&part).map_or(0, |m| m.len());
            match result {
                Ok(()) if have >= file.size => break,
                _ if have > best => (best, failures) = (have, 0),
                Err(e) if failures + 1 == MAX_FAILURES => return Err(e.context("the download stopped; it continues from here next time")),
                _ if failures + 1 == MAX_FAILURES => bail!("the download was interrupted; it continues from here next time"),
                _ => {
                    failures += 1;
                    std::thread::sleep(self.pause * failures);
                }
            }
        }
        if fs::metadata(&part)?.len() != file.size || !file.sum.matches(&mut fs::File::open(&part)?)? {
            remove_if_exists(&part)?;
            bail!("the downloaded file does not match the checksum that {} publishes; it was deleted", file.publisher);
        }
        fs::rename(&part, &done)?;
        Ok(done)
    }

    /// One request: adds to `part` what the server sends.
    fn fetch(&self, file: &File, part: &Path, progress: Progress) -> Result<()> {
        let mut have = fs::metadata(part).map_or(0, |m| m.len());
        let mut request = self.agent.get(&file.url).config().timeout_recv_body(Some(REQUEST_TIME)).build();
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
        let mut out = fs::OpenOptions::new().create(true).write(true).append(resumed).truncate(!resumed).mode(0o600).open(part)?;
        // One byte more than announced is enough to notice that the file is not the announced one.
        let mut body = answer.body_mut().as_reader().take(file.size - have + 1);
        let mut buf = vec![0; 256 << 10];
        let mut shown = u64::MAX;
        loop {
            let percent = have * 100 / file.size;
            if percent != shown {
                shown = percent;
                progress(&format!("Downloading {}: {percent}% of {} MB", file.what, file.size / 1_000_000));
            }
            let n = body.read(&mut buf).context("the connection was interrupted")?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
            have += n as u64;
        }
        out.sync_all()?;
        Ok(())
    }
}
