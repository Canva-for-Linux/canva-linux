//! Updates of this program itself, from its releases on GitHub. Canva's own updates are in `feed`, and neither knows
//! the other.
//!
//! What is installed is a package of the distribution, so its package manager installs it, as root, after the user
//! has agreed (`install_package`). Everything before that runs as the user: finding the release, downloading, checking.
//! A release is accepted when its list of checksums names the package, GitHub's own record of the file agrees, and the
//! package says that it is the announced version of this program. If RELEASE_KEY is set, the list must be signed too.
use crate::config::{Config, ProgramUpdates};
use crate::download::{Client, File, Sum};
use crate::feed::is_newer;
use crate::installer::Progress;
use crate::paths::{private_dir, remove_if_exists, write_atomic, Lock, Paths};
use crate::prefix::now;
use crate::runtime::{self, Runtime, Source};
use crate::{desktop, launcher, redact, APP_ID, PACKAGED};
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{Read, Seek, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const API: &str = "https://api.github.com/repos/Canva-for-Linux/canva-linux";
pub const SITE: &str = "https://github.com/Canva-for-Linux/canva-linux";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The Ed25519 key (32 bytes, hexadecimal) whose owner signs releases: `packaging/sign-release.sh` makes one. While it is
/// None releases carry no signature, and nothing here says that they do.
const RELEASE_KEY: Option<&str> = None;
const SUMS: &str = "SHA256SUMS";
const SIGNATURE: &str = "SHA256SUMS.sig";
const MAX_PACKAGE: u64 = 2 << 30;
const KEEP_EVENTS: usize = 50;
/// Between two looks at the clock while Canva runs.
const PAUSE: Duration = Duration::from_secs(15 * 60);

/// Which package manager owns this copy of the program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Deb,
    Pacman,
}

impl Kind {
    /// None: built from source, so there is no package to replace.
    pub fn detect() -> Option<Self> {
        let me = std::env::current_exe().ok()?;
        if !PACKAGED.iter().any(|p| me == Path::new(p)) {
            return None;
        }
        [Self::Deb, Self::Pacman].into_iter().find(|k| k.installed().is_some())
    }

    /// The version that the package manager has recorded.
    fn installed(self) -> Option<String> {
        let (program, args): (_, &[&str]) = match self {
            Self::Deb => ("/usr/bin/dpkg-query", &["-W", "-f=${db:Status-Status} ${Version}", "canva-linux"]),
            Self::Pacman => ("/usr/bin/pacman", &["-Q", "canva-linux"]),
        };
        let out = Command::new(program).args(args).env("LC_ALL", "C").output().ok().filter(|o| o.status.success())?;
        let text = String::from_utf8(out.stdout).ok()?;
        let (state, version) = text.trim().split_once(' ')?;
        (self == Self::Pacman || state == "installed").then(|| upstream(version))
    }

    /// Whether `name` is the package of `version` for this distribution and architecture.
    fn is_package(self, name: &str, version: &str) -> bool {
        match self {
            Self::Deb => name == format!("canva-linux_{version}_amd64.deb"),
            Self::Pacman => name
                .strip_prefix(&format!("canva-linux-{version}-"))
                .and_then(|n| n.strip_suffix("-x86_64.pkg.tar.zst"))
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())),
        }
    }

    fn command(self, package: &Path, downgrade: bool) -> Command {
        let mut c = match self {
            Self::Deb => {
                let mut c = Command::new("/usr/bin/apt-get");
                c.args(["install", "-y", "--no-remove", "-o", "DPkg::Lock::Timeout=60", "-o", "Dpkg::Options::=--force-confdef"]);
                c.args(["-o", "Dpkg::Options::=--force-confold"]).env("DEBIAN_FRONTEND", "noninteractive");
                if downgrade {
                    c.arg("--allow-downgrades");
                }
                c
            }
            Self::Pacman => {
                let mut c = Command::new("/usr/bin/pacman");
                c.args(["-U", "--noconfirm"]);
                c
            }
        };
        c.arg(package);
        c
    }
}

/// Without the number of the packaging: "0.1.2-1" is 0.1.2.
fn upstream(version: &str) -> String {
    version.rsplit_once('-').map_or(version, |(v, _)| v).to_owned()
}

// ---------------------------------------------------------------- releases

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    assets: Vec<Asset>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Asset {
    name: String,
    size: u64,
    /// GitHub's own checksum, "sha256:…". Older files have none.
    digest: Option<String>,
}

#[derive(Deserialize)]
struct Listed {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    assets: Vec<Asset>,
}

fn plain_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with(['.', '-']) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// Stable releases, the newest first. Anything unusual in the list is left out.
fn parse(list: &[u8]) -> Result<Vec<Release>> {
    let list: Vec<Listed> = serde_json::from_slice(list).context("GitHub's list of releases has an unknown format")?;
    let mut releases: Vec<_> = list
        .into_iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter_map(|r| {
            let version = r.tag_name.strip_prefix('v')?.to_owned();
            is_newer(&version, "0").then_some(())?;
            let assets = r.assets.into_iter().filter(|a| plain_name(&a.name) && (1..=MAX_PACKAGE).contains(&a.size)).collect();
            Some(Release { version, assets })
        })
        .collect();
    releases.sort_by(|a, b| is_newer(&b.version, &a.version).cmp(&is_newer(&a.version, &b.version)));
    Ok(releases)
}

impl Release {
    fn asset(&self, wanted: impl Fn(&str) -> bool) -> Option<&Asset> {
        self.assets.iter().find(|a| wanted(&a.name))
    }

    fn package(&self, kind: Kind) -> Option<&Asset> {
        self.asset(|n| kind.is_package(n, &self.version))
    }

    /// The Darling build that this version was made for.
    fn runtime(&self) -> Option<&Asset> {
        self.asset(|n| n.starts_with(RUNTIME) && n.ends_with(RUNTIME_END))
    }
}

const RUNTIME: &str = "darling-canva-";
const RUNTIME_END: &str = "-x86_64.tar.zst";

/// The checksum of `name` in the format of sha256sum(1).
fn listed_sum(sums: &str, name: &str) -> Result<Vec<u8>> {
    let mut found = sums.lines().filter_map(|l| l.split_once([' ', '\t'])).filter(|(_, n)| n.trim_start_matches([' ', '*']) == name);
    let (sum, _) = found.next().with_context(|| format!("the release's list of checksums does not name {name}"))?;
    ensure!(found.next().is_none(), "the release's list of checksums names {name} twice");
    let sum = hex::decode(sum).ok().filter(|s| s.len() == 32);
    sum.with_context(|| format!("the release's list of checksums has no usable checksum for {name}"))
}

fn check_signature(key: &str, list: &[u8], signature: &[u8]) -> Result<()> {
    use aws_lc_rs::signature::{UnparsedPublicKey, ED25519};
    let key = hex::decode(key).context("the key for release signatures is damaged")?;
    UnparsedPublicKey::new(&ED25519, key)
        .verify(list, signature)
        .map_err(|_| anyhow::anyhow!("the release's list of checksums is not signed by the maker of this program"))
}

/// Reads the checksum list in `dir`, and proves its signature if this build has a key to do so.
fn trusted_sum(dir: &Path, key: Option<&str>, name: &str) -> Result<Vec<u8>> {
    let list = fs::read(dir.join(SUMS)).context("the release has no list of checksums")?;
    if let Some(key) = key {
        let signature = fs::read(dir.join(SIGNATURE)).context("the release is not signed")?;
        check_signature(key, &list, &signature)?;
    }
    listed_sum(std::str::from_utf8(&list).context("the release's list of checksums is damaged")?, name)
}

// ---------------------------------------------------------------- packages

/// Name, version and architecture, as the package itself states them.
fn identity(package: &Path) -> Result<(String, String, String)> {
    let mut f = fs::File::open(package).with_context(|| format!("opening {}", package.display()))?;
    let mut magic = [0; 8];
    f.read_exact(&mut magic)?;
    let (text, sep, names) = if &magic == b"!<arch>\n" {
        (member(runtime::decompress(std::io::Cursor::new(deb_control(&mut f)?))?, "control")?, ':', ["Package", "Version", "Architecture"])
    } else {
        f.rewind()?;
        (member(runtime::decompress(f)?, ".PKGINFO")?, '=', ["pkgname", "pkgver", "arch"])
    };
    let field = |name: &str| {
        let mut values = text.lines().filter_map(|l| l.split_once(sep)).filter(|(k, _)| k.trim_end() == name);
        values.next().map(|(_, v)| v.trim().to_owned()).with_context(|| format!("the package does not state its {name}"))
    };
    Ok((field(names[0])?, field(names[1])?, field(names[2])?))
}

/// control.tar.* of a Debian package, which is an ar(1) archive.
fn deb_control(f: &mut fs::File) -> Result<Vec<u8>> {
    loop {
        let mut header = [0; 60];
        f.read_exact(&mut header).context("the package is damaged")?;
        let text = |r: std::ops::Range<usize>| std::str::from_utf8(&header[r]).map(str::trim).context("the package is damaged");
        let size: u64 = text(48..58)?.parse().context("the package is damaged")?;
        if text(0..16)?.starts_with("control.tar") {
            ensure!(size <= 4 << 20, "the package is damaged");
            let mut data = vec![0; size as usize];
            f.read_exact(&mut data)?;
            return Ok(data);
        }
        f.seek(std::io::SeekFrom::Current((size + size % 2) as i64))?;
    }
}

fn member(archive: impl Read, name: &str) -> Result<String> {
    for e in tar::Archive::new(archive).entries()? {
        let mut e = e.context("the package is damaged")?;
        if e.path()?.strip_prefix(".").unwrap_or(&e.path()?) == Path::new(name) {
            let mut text = String::new();
            e.by_ref().take(1 << 20).read_to_string(&mut text)?;
            return Ok(text);
        }
    }
    bail!("the package has no {name}")
}

/// A correct checksum proves which file it is; this proves that it is the package that was announced.
fn check_identity(package: &Path, kind: Kind, version: &str) -> Result<()> {
    let (name, found, arch) = identity(package)?;
    let (wanted, stated) = match kind {
        Kind::Deb => ("amd64", found.clone()),
        Kind::Pacman => ("x86_64", upstream(&found)),
    };
    ensure!(
        name == "canva-linux" && stated == version && arch == wanted,
        "the package is {name} {found} for {arch}, not canva-linux {version} for {wanted}"
    );
    Ok(())
}

// ---------------------------------------------------------------- state

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Installed,
    RolledBack,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub at: u64,
    pub from: String,
    pub to: String,
    pub outcome: Outcome,
    #[serde(default)]
    pub detail: String,
    /// The Darling build in use before, if the update brought another.
    #[serde(default)]
    pub runtime: Option<String>,
}

impl Event {
    pub fn age(&self) -> String {
        match now().saturating_sub(self.at) / 3600 {
            0 => "less than an hour ago".into(),
            h @ 1..48 => format!("{h} h ago"),
            h => format!("{} days ago", h / 24),
        }
    }

    pub fn describe(&self) -> String {
        let (from, to) = (&self.from, &self.to);
        match self.outcome {
            Outcome::Installed => format!("{from} was updated to {to}"),
            Outcome::RolledBack => format!("went back from {from} to {to}"),
            Outcome::Failed => format!("{to} was not installed over {from}: {}", self.detail),
        }
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub checked_at: u64,
    /// The newest release seen, if it is newer than this program.
    pub available: Option<String>,
    /// Told to the user already.
    notified: Option<String>,
    /// Not installed automatically (again): it failed, was declined, or the user went back from it.
    pub held: Option<String>,
    pub history: Vec<Event>,
}

/// Written before the package manager starts and removed after it.
#[derive(Debug, Serialize, Deserialize)]
struct Journal {
    from: String,
    to: String,
}

impl State {
    pub fn load(paths: &Paths) -> Self {
        fs::read(paths.program_updates()).ok().and_then(|s| serde_json::from_slice(&s).ok()).unwrap_or_default()
    }

    fn save(&self, paths: &Paths) -> Result<()> {
        write_atomic(&paths.program_updates(), &serde_json::to_vec_pretty(self)?)
    }

    fn record(&mut self, from: &str, to: &str, outcome: Outcome, detail: &str) {
        let detail = redact::redact(detail);
        self.history.push(Event { at: now(), from: from.into(), to: to.into(), outcome, detail, runtime: None });
        self.history.drain(..self.history.len().saturating_sub(KEEP_EVENTS));
    }

    /// The version to go back to: the one that the last successful update replaced.
    pub fn previous(&self, installed: &str) -> Option<&Event> {
        self.history.iter().rev().find(|e| e.outcome != Outcome::Failed).filter(|e| e.outcome == Outcome::Installed && e.to == installed)
    }

    /// Whether `version` was held back.
    fn holds(&self, version: &str) -> bool {
        self.held.as_deref().is_some_and(|h| !is_newer(version, h))
    }
}

pub fn due(paths: &Paths, config: &Config) -> bool {
    config.program_updates != ProgramUpdates::Off
        && now().abs_diff(State::load(paths).checked_at) >= u64::from(config.program_update_hours) * 3600
}

// ---------------------------------------------------------------- updating

/// What the root part is asked to do.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub package: PathBuf,
    pub version: String,
    /// The package of the version in use, to return to if the new one does not work.
    pub fallback: Option<(PathBuf, String)>,
    pub downgrade: bool,
}

type RunAsRoot = Box<dyn Fn(&Request) -> Result<()> + Send + Sync>;

pub struct Updater {
    client: Client,
    api: String,
    site: String,
    key: Option<String>,
    pub kind: Option<Kind>,
    installed: Box<dyn Fn() -> Option<String> + Send + Sync>,
    run_as_root: RunAsRoot,
}

impl Updater {
    pub fn official() -> Self {
        let kind = Kind::detect();
        Self {
            client: Client::new(true),
            api: API.into(),
            site: SITE.into(),
            key: RELEASE_KEY.map(Into::into),
            kind,
            installed: Box::new(move || kind.map_or(Some(VERSION.into()), Kind::installed)),
            run_as_root: Box::new(ask_for_root),
        }
    }

    /// For tests: another server, which may use plain HTTP, and stand-ins for the package manager.
    pub fn for_tests(
        base: &str,
        kind: Option<Kind>,
        key: Option<&str>,
        installed: impl Fn() -> Option<String> + Send + Sync + 'static,
        run_as_root: impl Fn(&Request) -> Result<()> + Send + Sync + 'static,
    ) -> Self {
        Self {
            client: Client::new(false),
            api: base.into(),
            site: base.into(),
            key: key.map(Into::into),
            kind,
            installed: Box::new(installed),
            run_as_root: Box::new(run_as_root),
        }
    }

    #[doc(hidden)]
    pub fn set_installed_for_tests(&mut self, version: &'static str) {
        self.installed = Box::new(move || Some(version.into()));
    }

    pub fn installed_version(&self) -> Result<String> {
        (self.installed)().context("the package manager does not know this program")
    }

    fn releases(&self) -> Result<Vec<Release>> {
        parse(&self.client.get(&format!("{}/releases?per_page=50", self.api), 8 << 20).context("GitHub cannot be reached")?)
    }

    /// The newest stable release that is newer than this program and has a package for it.
    pub fn check(&self, paths: &Paths) -> Result<Option<Release>> {
        let releases = self.releases()?;
        let installed = self.installed_version()?;
        let found = releases
            .into_iter()
            .filter(|r| self.kind.is_none_or(|k| r.package(k).is_some() && r.asset(|n| n == SUMS).is_some()))
            .find(|r| is_newer(&r.version, &installed));
        let mut state = State::load(paths);
        state.checked_at = now();
        state.available = found.as_ref().map(|r| r.version.clone());
        state.save(paths)?;
        Ok(found)
    }

    fn release(&self, version: &str) -> Result<Release> {
        self.releases()?.into_iter().find(|r| r.version == version).with_context(|| format!("version {version} is no longer published"))
    }

    fn address(&self, release: &Release, name: &str) -> String {
        // Built here: the list cannot send the download elsewhere.
        format!("{}/releases/download/v{}/{name}", self.site, release.version)
    }

    /// Downloads a file of a release and proves that it is the published one.
    fn fetch(&self, paths: &Paths, release: &Release, asset: &Asset, progress: Progress) -> Result<PathBuf> {
        let dir = paths.updates().join(&release.version);
        private_dir(&dir)?;
        let small = |name: &str| -> Result<()> {
            let data = self.client.get(&self.address(release, name), 1 << 20).with_context(|| format!("the release has no {name}"))?;
            write_atomic(&dir.join(name), &data)
        };
        small(SUMS)?;
        if self.key.is_some() {
            small(SIGNATURE)?;
        }
        let sum = trusted_sum(&dir, self.key.as_deref(), &asset.name)?;
        if let Some(d) = &asset.digest {
            ensure!(
                *d == format!("sha256:{}", hex::encode(&sum)),
                "the release's checksum of {} is not the one that GitHub has",
                asset.name
            );
        }
        let file = File {
            url: self.address(release, &asset.name),
            name: &asset.name,
            size: asset.size,
            sum: Sum::Sha256(sum),
            what: format!("Canva for Linux {}", release.version),
            publisher: "the release",
        };
        self.client.download(&dir, &file, progress)
    }

    fn fetch_package(&self, paths: &Paths, release: &Release, kind: Kind, progress: Progress) -> Result<PathBuf> {
        let asset = release.package(kind).with_context(|| format!("version {} has no package for this distribution", release.version))?;
        let package = self.fetch(paths, release, asset, progress)?;
        if let Err(e) = check_identity(&package, kind, &release.version) {
            remove_if_exists(&package)?;
            return Err(e);
        }
        Ok(package)
    }

    /// Looks for an update and downloads it, for `watch` and the window. Changes nothing that is in use.
    pub fn prepare(&self, paths: &Paths, progress: Progress) -> Result<Option<Release>> {
        let _lock = Lock::at(&paths.updates())?;
        let Some(release) = self.check(paths)? else { return Ok(None) };
        if let Some(kind) = self.kind.filter(|_| !State::load(paths).holds(&release.version)) {
            self.fetch_package(paths, &release, kind, progress)?;
        }
        Ok(Some(release))
    }

    fn safe_point(&self, paths: &Paths, config: &Config) -> Result<()> {
        ensure!(!launcher::is_running(paths), "Canva is running. The update is installed when it is closed");
        match Runtime::find(paths, config) {
            Ok(r) => r.require_stopped(),
            Err(_) => Ok(()),
        }
    }

    /// Installs the newest release. None: there is nothing newer.
    pub fn update(&self, paths: &Paths, config: &Config, progress: Progress) -> Result<Option<String>> {
        let _lock = Lock::at(&paths.updates())?;
        self.recover(paths)?;
        progress("Looking for a new version of Canva for Linux");
        let Some(release) = self.check(paths)? else { return Ok(None) };
        let Some(kind) = self.kind else {
            bail!("version {} is available. This copy was built from source: update it the same way, from {}", release.version, SITE)
        };
        self.safe_point(paths, config)?;
        let from = self.installed_version()?;
        let package = self.fetch_package(paths, &release, kind, progress)?;
        let mut done = self.replace(paths, kind, &from, &release.version, package, false, progress);
        if done.is_ok() {
            // Not a reason to undo the update: the old build is still there, and `runtime update` tries again.
            match self.runtime_of(paths, config, &release, progress) {
                Ok(old) => {
                    let mut state = State::load(paths);
                    if let Some(e) = state.history.last_mut() {
                        e.runtime = old;
                    }
                    state.save(paths)?;
                }
                Err(e) => done = Err(e.context(format!("Canva for Linux {} is installed, but not its Darling build", release.version))),
            }
        }
        self.tidy(paths, &[&from, &release.version])?;
        done.map(|()| Some(release.version))
    }

    /// Returns to the version that the last update replaced.
    pub fn rollback(&self, paths: &Paths, config: &Config, progress: Progress) -> Result<String> {
        let _lock = Lock::at(&paths.updates())?;
        self.recover(paths)?;
        let kind = self.kind.context("this copy was built from source; there is no earlier package")?;
        self.safe_point(paths, config)?;
        let from = self.installed_version()?;
        let event = State::load(paths).previous(&from).cloned().context("there is no earlier version to go back to")?;
        let package = match self.kept(paths, kind, &event.from) {
            Some(p) => p,
            None => self.fetch_package(paths, &self.release(&event.from)?, kind, progress)?,
        };
        self.replace(paths, kind, &from, &event.from, package, true, progress)?;
        let mut state = State::load(paths);
        state.held = Some(from);
        state.save(paths)?;
        if let Some(old) = event.runtime.filter(|n| runtime::list(paths).0.contains(n)) {
            let _lock = Lock::acquire(paths)?;
            runtime::select(paths, &old)?;
        }
        if !is_newer(&event.from, "0.1.2") {
            config.for_0_1_2().save(paths)?;
        }
        Ok(event.from)
    }

    /// A package from an earlier update, checked again.
    fn kept(&self, paths: &Paths, kind: Kind, version: &str) -> Option<PathBuf> {
        let dir = paths.updates().join(version);
        let name =
            fs::read_dir(&dir).ok()?.flatten().filter_map(|e| e.file_name().into_string().ok()).find(|n| kind.is_package(n, version))?;
        let sum = Sum::Sha256(trusted_sum(&dir, self.key.as_deref(), &name).ok()?);
        let package = dir.join(name);
        (sum.matches(&mut fs::File::open(&package).ok()?).ok()? && check_identity(&package, kind, version).is_ok()).then_some(package)
    }

    #[allow(clippy::too_many_arguments)]
    fn replace(
        &self,
        paths: &Paths,
        kind: Kind,
        from: &str,
        to: &str,
        package: PathBuf,
        downgrade: bool,
        progress: Progress,
    ) -> Result<()> {
        ensure!(downgrade || is_newer(to, from), "version {to} is not newer than {from}");
        // Fetched now, while the network and this version work. A version that was never published has none.
        let fallback = self.kept(paths, kind, from).or_else(|| {
            let release = self.release(from).ok()?;
            self.fetch_package(paths, &release, kind, progress).ok()
        });
        let request = Request { package, version: to.into(), fallback: fallback.map(|p| (p, from.to_owned())), downgrade };
        write_atomic(&paths.update_journal(), &serde_json::to_vec(&Journal { from: from.into(), to: to.into() })?)?;
        progress("Installing. The system may ask for your password");
        let result = (self.run_as_root)(&request);
        let installed = self.installed_version();
        let mut state = State::load(paths);
        let result = match (result, installed) {
            (Ok(()), Ok(v)) if v == to => {
                let outcome = if downgrade { Outcome::RolledBack } else { Outcome::Installed };
                state.record(from, to, outcome, "");
                state.available = None;
                Ok(())
            }
            (r, v) => {
                let why = r.err().unwrap_or_else(|| anyhow::anyhow!("the package manager still has version {}", v.unwrap_or_default()));
                state.record(from, to, Outcome::Failed, &format!("{why:#}"));
                state.held = Some(to.into());
                Err(why)
            }
        };
        state.save(paths)?;
        remove_if_exists(&paths.update_journal())?;
        result
    }

    /// Finds out how an update ended that this program could not wait for. True if there was one.
    pub fn recover(&self, paths: &Paths) -> Result<bool> {
        let Ok(journal) = fs::read(paths.update_journal()) else { return Ok(false) };
        if let Ok(j) = serde_json::from_slice::<Journal>(&journal) {
            let mut state = State::load(paths);
            if self.installed_version()? == j.to {
                let outcome = if is_newer(&j.to, &j.from) { Outcome::Installed } else { Outcome::RolledBack };
                state.record(&j.from, &j.to, outcome, "finished after an interruption");
            } else {
                state.record(&j.from, &j.to, Outcome::Failed, "interrupted; the earlier version is in use");
            }
            state.save(paths)?;
        }
        remove_if_exists(&paths.update_journal())?;
        Ok(true)
    }

    /// Keeps the packages of these versions, for the way back.
    fn tidy(&self, paths: &Paths, keep: &[&str]) -> Result<()> {
        for e in fs::read_dir(paths.updates())?.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())) {
            if !keep.iter().any(|k| e.file_name() == *k) {
                remove_if_exists(&e.path())?;
            }
        }
        Ok(())
    }

    /// Installs the Darling build that belongs to this version of the program. None: it is in use already, or the
    /// user has chosen another one, or it is in the package.
    pub fn update_runtime(&self, paths: &Paths, config: &Config, progress: Progress) -> Result<Option<String>> {
        let _lock = Lock::at(&paths.updates())?;
        self.safe_point(paths, config)?;
        let before = runtime::list(paths).1;
        self.runtime_of(paths, config, &self.release(&self.installed_version()?)?, progress)?;
        Ok(runtime::list(paths).1.filter(|now| Some(now) != before.as_ref()))
    }

    /// Returns the name of the build that was replaced.
    fn runtime_of(&self, paths: &Paths, config: &Config, release: &Release, progress: Progress) -> Result<Option<String>> {
        let old = match Runtime::find(paths, config).map(|r| r.source) {
            Ok(Source::Managed(n)) if n != "system" => Some(n),
            // The Debian package has one in it, which the launcher links to.
            Err(_) if self.kind != Some(Kind::Deb) => None,
            _ => return Ok(None),
        };
        let Some(asset) = release.runtime() else { return Ok(None) };
        let name = asset.name.trim_end_matches(".tar.zst");
        if old.as_deref() == Some(name) {
            return Ok(None);
        }
        if runtime::list(paths).0.iter().any(|n| n == name) {
            let _lock = Lock::acquire(paths)?;
            runtime::select(paths, name)?;
            return Ok(old);
        }
        let archive = self.fetch(paths, release, asset, progress)?;
        let _lock = Lock::acquire(paths)?;
        self.safe_point(paths, config)?;
        progress("Unpacking the Darling build");
        runtime::add(paths, &archive, name)?;
        remove_if_exists(&archive)?;
        // Builds of releases before the last one. Others were added by the user.
        for n in runtime::list(paths).0.iter().filter(|n| n.starts_with(RUNTIME) && *n != name && Some(*n) != old.as_ref()) {
            runtime::remove(paths, n)?;
        }
        Ok(old)
    }

    /// Runs beside Canva: looks for updates at the chosen interval, downloads them and says so.
    pub fn watch(&self, paths: &Paths) {
        loop {
            if let Ok(config) = Config::load(paths) {
                if due(paths, &config) {
                    if let Err(e) = self.prepare(paths, &|_| {}).and_then(|_| self.announce(paths, &config)) {
                        eprintln!("No update of Canva for Linux: {}", redact::redact(&format!("{e:#}")));
                    }
                }
            }
            std::thread::sleep(PAUSE);
        }
    }

    /// Tells once about each version.
    fn announce(&self, paths: &Paths, config: &Config) -> Result<()> {
        let mut state = State::load(paths);
        let Some(v) = state.available.clone().filter(|v| state.notified.as_ref() != Some(v) && !state.holds(v)) else { return Ok(()) };
        let text = match (self.kind, config.program_updates) {
            (None, _) => "Get it the way you got this one.",
            (_, ProgramUpdates::Automatic) => "It is installed when you close Canva. The system asks for your password.",
            _ => "Open Canva for Linux to install it.",
        };
        desktop::notify(APP_ID, &format!("Canva for Linux {v} is available"), text);
        state.notified = Some(v);
        state.save(paths)
    }

    /// Installs a waiting update if the user wants that done automatically. For moments when nothing is in use.
    pub fn automatic(&self, paths: &Paths, config: &Config, progress: Progress) -> Result<Option<String>> {
        let state = State::load(paths);
        let wanted = config.program_updates == ProgramUpdates::Automatic && self.kind.is_some();
        if !wanted || !state.available.is_some_and(|v| !State::load(paths).holds(&v)) {
            return Ok(None);
        }
        self.update(paths, config, progress)
    }

    /// How releases are proven, for people.
    pub fn trust(&self) -> &'static str {
        match self.key {
            Some(_) => "signed by the maker, and with matching checksums",
            None => "with matching checksums over HTTPS; releases are not signed",
        }
    }
}

// ---------------------------------------------------------------- as root

/// Starts `install_package` through polkit, which asks for the password.
fn ask_for_root(r: &Request) -> Result<()> {
    let pkexec = crate::host::find_program("pkexec")
        .context("pkexec is missing, which asks for your password. Install polkit, or the package itself with your package manager")?;
    let mut c = Command::new(pkexec);
    c.args([PACKAGED[1], "install-package"]).args(arguments(r)?);
    let out = c.output().context("starting pkexec")?;
    let said = String::from_utf8_lossy(&out.stderr);
    match out.status.code() {
        Some(0) => Ok(()),
        // pkexec's own answers
        Some(126) => bail!("the update was not installed: permission was not given"),
        Some(127) => bail!(
            "the update was not installed: the system could not ask for your password. Run it in a terminal: canva-linux program update"
        ),
        _ => bail!("{}", said.trim().trim_start_matches("canva-linux: ")),
    }
}

fn arguments(r: &Request) -> Result<Vec<String>> {
    let sum = |p: &Path| -> Result<String> {
        use sha2::Digest;
        let mut hash = sha2::Sha256::new();
        std::io::copy(&mut fs::File::open(p)?, &mut hash)?;
        Ok(hex::encode(hash.finalize()))
    };
    let path = |p: &Path| p.to_str().map(str::to_owned).context("the package has an unusual path");
    let mut a = vec!["--package".into(), path(&r.package)?, "--sha256".into(), sum(&r.package)?, "--as-version".into(), r.version.clone()];
    if let Some((p, v)) = &r.fallback {
        a.extend(["--fallback".into(), path(p)?, "--fallback-sha256".into(), sum(p)?, "--fallback-version".into(), v.clone()]);
    }
    if r.downgrade {
        a.push("--downgrade".into());
    }
    Ok(a)
}

/// Runs as root and trusts nothing that the user's side says: it works on its own copies, checks them again, and
/// has the distribution's package manager install them. If the new version does not start, the old one returns.
pub fn install_package(r: &Request, sha256: &str, fallback_sha256: Option<&str>) -> Result<()> {
    ensure!(rustix::process::geteuid().is_root(), "this part of an update runs as root");
    let kind =
        [Kind::Deb, Kind::Pacman].into_iter().find(|k| k.installed().is_some()).context("canva-linux is not installed as a package")?;
    let installed = kind.installed().context("canva-linux is not installed as a package")?;
    ensure!(r.downgrade || is_newer(&r.version, &installed), "version {} is not newer than {installed}", r.version);
    ensure!(!in_use(), "Canva is running for a user of this computer. Close it and try again");
    let dir = PathBuf::from(format!("/var/cache/canva-linux-update-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o755).create(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let result = (|| {
        let package = own_copy(&dir, &r.package, sha256, kind, &r.version)?;
        let fallback = match (&r.fallback, fallback_sha256) {
            // Only the version that is installed now: this is a way back, not a way to choose.
            (Some((p, v)), Some(sum)) if *v == installed => Some(own_copy(&dir, p, sum, kind, v)?),
            _ => None,
        };
        let failed = match run(kind, &package, r.downgrade).and_then(|()| starts(&r.version)) {
            Ok(()) => return Ok(()),
            Err(e) => e,
        };
        if starts(&installed).is_ok() && kind.installed().as_deref() == Some(&installed) {
            return Err(failed.context(format!("the update failed; version {installed} is unchanged")));
        }
        let Some(old) = fallback else { return Err(failed.context("the update failed, and there is no earlier package to return to")) };
        run(kind, &old, true)
            .and_then(|()| starts(&installed))
            .with_context(|| format!("returning to {installed} failed after: {failed:#}"))?;
        Err(failed.context(format!("version {} did not work; {installed} is installed again", r.version)))
    })();
    let _ = remove_if_exists(&dir);
    result
}

fn own_copy(dir: &Path, package: &Path, sha256: &str, kind: Kind, version: &str) -> Result<PathBuf> {
    let name = package.file_name().and_then(|n| n.to_str()).filter(|n| kind.is_package(n, version)).context("unexpected package name")?;
    let no_link = |p: &Path| {
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(p)
            .with_context(|| format!("opening {}", p.display()))
    };
    let mine = dir.join(name);
    let mut out = fs::OpenOptions::new().write(true).create_new(true).mode(0o644).open(&mine)?;
    let size = std::io::copy(&mut no_link(package)?.take(MAX_PACKAGE + 1), &mut out)?;
    ensure!(size <= MAX_PACKAGE, "the package is too large");
    out.sync_all()?;
    let mut sum = hex::decode(sha256).context("bad checksum")?;
    if RELEASE_KEY.is_some() {
        for f in [SUMS, SIGNATURE] {
            let mut data = Vec::new();
            no_link(&package.with_file_name(f))?.take(1 << 20).read_to_end(&mut data)?;
            fs::File::create(dir.join(f))?.write_all(&data)?;
        }
        sum = trusted_sum(dir, RELEASE_KEY, name)?;
    }
    ensure!(Sum::Sha256(sum).matches(&mut fs::File::open(&mine)?)?, "the package was changed after it was checked");
    check_identity(&mine, kind, version)?;
    Ok(mine)
}

/// Whether any user's Canva runs from the packaged Darling.
fn in_use() -> bool {
    let runtime = Path::new(PACKAGED[1]).with_file_name("runtime");
    let programs = fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|e| fs::read_link(e.path().join("exe")).ok());
    programs.into_iter().any(|p| p.starts_with(&runtime))
}

fn run(kind: Kind, package: &Path, downgrade: bool) -> Result<()> {
    let out = kind
        .command(package, downgrade)
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .output()
        .context("starting the package manager")?;
    let said = String::from_utf8_lossy(&out.stderr);
    ensure!(out.status.success(), "the package manager refused the package: {}", said.trim());
    Ok(())
}

/// The installed program has to run and be the right one. This finds libraries that this system does not have.
fn starts(version: &str) -> Result<()> {
    let out = Command::new(PACKAGED[1]).arg("--version").env_clear().output().context("starting the new version")?;
    let said = String::from_utf8_lossy(&out.stdout);
    ensure!(
        out.status.success() && said.trim() == format!("canva-linux {version}"),
        "the new version does not start: {}{}",
        said.trim(),
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(tag: &str, extra: &str, assets: &[&str]) -> String {
        let assets: Vec<_> = assets.iter().map(|n| format!(r#"{{"name":"{n}","size":5,"digest":null}}"#)).collect();
        format!(r#"{{"tag_name":"{tag}"{extra},"assets":[{}]}}"#, assets.join(","))
    }

    #[test]
    fn only_stable_releases_with_ordinary_names_count() {
        let list = [
            listed("v0.9.0", "", &["canva-linux_0.9.0_amd64.deb", "../evil", "a/b", ".hidden", ""]),
            listed("v0.10.0", "", &[]),
            listed("v9.0.0", r#","draft":true"#, &[]),
            listed("v8.0.0", r#","prerelease":true"#, &[]),
            listed("nightly", "", &[]),
            listed("v7.0.0-rc1", "", &[]),
            listed("v0.2.0", "", &[]),
        ];
        let r = parse(format!("[{}]", list.join(",")).as_bytes()).unwrap();
        assert_eq!(r.iter().map(|r| r.version.as_str()).collect::<Vec<_>>(), ["0.10.0", "0.9.0", "0.2.0"]);
        assert_eq!(r[1].assets.len(), 1);
        assert!(parse(br#"{"message":"API rate limit exceeded"}"#).is_err());
    }

    #[test]
    fn packages_are_chosen_for_the_distribution_and_architecture() {
        for (k, n, ok) in [
            (Kind::Deb, "canva-linux_1.2.3_amd64.deb", true),
            (Kind::Deb, "canva-linux_1.2.3_arm64.deb", false),
            (Kind::Deb, "canva-linux_1.2.4_amd64.deb", false),
            (Kind::Deb, "canva-linux-1.2.3-1-x86_64.pkg.tar.zst", false),
            (Kind::Pacman, "canva-linux-1.2.3-1-x86_64.pkg.tar.zst", true),
            (Kind::Pacman, "canva-linux-1.2.3-12-x86_64.pkg.tar.zst", true),
            (Kind::Pacman, "canva-linux-1.2.3-1-aarch64.pkg.tar.zst", false),
            (Kind::Pacman, "canva-linux-1.2.3-debug-1-x86_64.pkg.tar.zst", false),
        ] {
            assert_eq!(k.is_package(n, "1.2.3"), ok, "{n}");
        }
    }

    #[test]
    fn checksum_lists() {
        let sum = "ab".repeat(32);
        assert_eq!(listed_sum(&format!("{sum}  a.deb\n{} *b.deb\n", "cd".repeat(32)), "b.deb").unwrap(), [0xcd; 32]);
        for bad in [format!("{sum}  xa.deb"), format!("{sum}  a.deb\n{sum}  a.deb"), "abcd  a.deb".into(), String::new()] {
            assert!(listed_sum(&bad, "a.deb").is_err(), "{bad}");
        }
    }

    #[test]
    fn signatures() {
        use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
        let pair = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
        let key = hex::encode(pair.public_key().as_ref());
        let good = pair.sign(b"list");
        assert!(check_signature(&key, b"list", good.as_ref()).is_ok());
        assert!(check_signature(&key, b"List", good.as_ref()).is_err());
        assert!(check_signature(&hex::encode([1; 32]), b"list", good.as_ref()).is_err());
        assert!(check_signature(&key, b"list", b"").is_err());
        if let Some(k) = RELEASE_KEY {
            assert_eq!(hex::decode(k).unwrap().len(), 32);
        }
    }

    #[test]
    fn versions_that_are_held_back() {
        let s = State { held: Some("1.2.0".into()), ..Default::default() };
        assert!(s.holds("1.2.0") && s.holds("1.1.0") && !s.holds("1.2.1"));
    }
}
