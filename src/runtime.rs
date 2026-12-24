//! Finds, installs and switches Darling builds, and talks to the launcher.
use crate::config::{Config, Display};
use crate::paths::{private_dir, remove_if_exists, Paths};
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{BufReader, Read, Seek};
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum Source {
    Configured,
    Managed(String),
    System,
}

#[derive(Debug, Clone)]
pub struct Runtime {
    pub launcher: PathBuf,
    pub source: Source,
    prefix: PathBuf,
}

/// The parts of `darling status --json` that are used here. Unknown fields are ignored.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    pub schema: u32,
    pub darling: Build,
    pub mode: Mode,
    pub prefix: PrefixState,
    pub container: Container,
    pub image: Image,
    pub warnings: Vec<String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Build {
    pub branch: Option<String>,
    pub commit: Option<String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Mode {
    pub selected: Option<String>,
    pub reason: Option<String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PrefixState {
    pub state: Option<String>,
    pub error: Option<String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Container {
    pub running: bool,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Image {
    pub exists: Option<bool>,
    pub slices: Vec<String>,
}

impl Status {
    pub fn version(&self) -> String {
        match (&self.darling.branch, &self.darling.commit) {
            (Some(b), Some(c)) => format!("{b} @ {c}"),
            (None, Some(c)) => c.clone(),
            _ => "unknown version".into(),
        }
    }
}

fn current_link(paths: &Paths) -> PathBuf {
    paths.runtimes().join("current")
}
fn previous_link(paths: &Paths) -> PathBuf {
    paths.runtimes().join("previous")
}

fn link_name(link: &Path) -> Option<String> {
    let t = fs::read_link(link).ok()?;
    let name = t.to_str()?;
    valid_name(name).then(|| name.to_owned())
}

fn valid_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 80
        && !n.starts_with(['.', '-'])
        && !matches!(n, "current" | "previous")
        && n.chars().all(|c| c.is_ascii_alphanumeric() || "._-+".contains(c))
}

/// The variables that Darling, the graphics drivers and Canva have a use for.
fn passed_on(name: &str) -> bool {
    const NAMES: &[&str] = &[
        "HOME",
        "USER",
        "LOGNAME",
        "SHELL",
        "PATH",
        "TERM",
        "TZ",
        "TMPDIR",
        "LANG",
        "LANGUAGE",
        "DISPLAY",
        "XAUTHORITY",
        "WAYLAND_DISPLAY",
        "DBUS_SESSION_BUS_ADDRESS",
        "PULSE_SERVER",
        "PULSE_COOKIE",
        "PIPEWIRE_REMOTE",
        "DRI_PRIME",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        "GTK_USE_PORTAL",
    ];
    const FAMILIES: &[&str] =
        &["LC_", "XDG_", "DARLING_", "DSERVER_", "__GL", "__NV", "__EGL", "__VK", "VK_", "MESA_", "LIBGL_", "EGL_", "GBM_", "FONTCONFIG_"];
    NAMES.contains(&name)
        || FAMILIES.iter().any(|f| name.starts_with(f))
        || ["http_proxy", "https_proxy", "ftp_proxy", "all_proxy", "no_proxy"].contains(&name.to_ascii_lowercase().as_str())
}

impl Runtime {
    /// The configured launcher, else the managed one, else the one on PATH.
    pub fn find(paths: &Paths, config: &Config) -> Result<Self> {
        let prefix = paths.prefix();
        if let Some(l) = &config.darling {
            ensure!(l.is_absolute() && l.is_file(), "the configured Darling launcher {} does not exist", l.display());
            return Ok(Self { launcher: l.clone(), source: Source::Configured, prefix });
        }
        if let Some(name) = link_name(&current_link(paths)) {
            if let Some(l) = find_launcher(&paths.runtimes().join(&name)) {
                return Ok(Self { launcher: l, source: Source::Managed(name), prefix });
            }
        }
        let launcher = crate::host::find_program("darling").context("Darling is not installed")?;
        Ok(Self { launcher, source: Source::System, prefix })
    }

    /// A launcher command bound to the dedicated prefix.
    pub fn command(&self) -> Command {
        let mut c = Command::new(&self.launcher);
        // Every macOS process gets this environment, web pages included, so the tokens of other programs stay out.
        c.env_clear().envs(std::env::vars_os().filter(|(k, _)| k.to_str().is_some_and(passed_on)));
        c.env("DPREFIX", &self.prefix).stdin(Stdio::null());
        // A launcher that is not setuid root, such as one from an archive, uses a user namespace only when told to.
        if !self.setuid() && ["DARLING_ROOTLESS", "DARLING_NONROOT"].iter().all(|v| std::env::var_os(v).is_none()) {
            c.env("DARLING_ROOTLESS", "1");
        }
        c
    }

    /// A file of the macOS side of an installed runtime, by its path there.
    pub(crate) fn guest_file(&self, path: &str) -> Option<PathBuf> {
        let root = self.launcher.canonicalize().ok()?.parent()?.parent()?.to_owned();
        Some(root.join("libexec/darling").join(path.trim_start_matches('/'))).filter(|f| f.is_file())
    }

    /// Where an installed runtime keeps `name`, a file of the macOS side that belongs to Linux.
    pub(crate) fn host_file(&self, name: &str) -> Option<PathBuf> {
        let root = self.launcher.canonicalize().ok()?.parent()?.parent()?.to_owned();
        Some(root.join("libexec/darling/usr/libexec/darling").join(name)).filter(|f| f.is_file())
    }

    /// A Linux library that the runtime brings along.
    pub(crate) fn host_library(&self, name: &str) -> Option<PathBuf> {
        let root = self.launcher.canonicalize().ok()?.parent()?.parent()?.to_owned();
        Some(root.join("lib").join(name)).filter(|f| f.is_file())
    }

    pub(crate) fn server_program(&self) -> Option<PathBuf> {
        Some(self.launcher.canonicalize().ok()?.with_file_name("darlingserver")).filter(|f| f.is_file())
    }

    fn setuid(&self) -> bool {
        use std::os::unix::fs::MetadataExt;
        fs::metadata(&self.launcher).is_ok_and(|m| m.uid() == 0 && m.mode() & 0o4000 != 0)
    }

    pub fn apply_display(&self, c: &mut Command, display: Display) {
        match display {
            Display::Auto => {}
            Display::Wayland => {
                c.env("DARLING_APPKIT_BACKEND", "wayland");
            }
            Display::X11 => {
                c.env("DARLING_APPKIT_BACKEND", "x11");
            }
        }
        // Darling wants the absolute path of the compositor's socket.
        if let (Some(d), Some(r)) = (std::env::var_os("WAYLAND_DISPLAY"), std::env::var_os("XDG_RUNTIME_DIR")) {
            if !d.is_empty() && Path::new(&d).is_relative() {
                c.env("WAYLAND_DISPLAY", Path::new(&r).join(d));
            }
        }
    }

    fn output(&self, args: &[&str]) -> Result<std::process::Output> {
        self.command().args(args).output().with_context(|| format!("running {}", self.launcher.display()))
    }

    pub fn status(&self) -> Result<Status> {
        let out = self.output(&["status", "--json"])?;
        let s: Status = serde_json::from_slice(&out.stdout)
            .context("this Darling is too old: it has no `darling status --json`. Use a build from December 2026 or later")?;
        ensure!(s.schema >= 1, "unknown answer from `darling status --json`");
        Ok(s)
    }

    pub fn create_prefix(&self) -> Result<()> {
        private_dir(self.prefix.parent().context("prefix has no parent")?)?;
        if self.status()?.prefix.state.as_deref() == Some("initialized") {
            return Ok(());
        }
        let out = self.command().args(["prefix", "create"]).arg(&self.prefix).output()?;
        ensure!(
            out.status.success(),
            "Darling could not create its prefix: {}",
            crate::redact::redact(String::from_utf8_lossy(&out.stderr).trim())
        );
        fs::set_permissions(&self.prefix, fs::Permissions::from_mode(0o700))?;
        Ok(())
    }

    /// Stops the container of the dedicated prefix. Other prefixes are not affected.
    pub fn shutdown(&self) -> Result<()> {
        if !self.is_active()? {
            return Ok(());
        }
        let out = self.output(&["shutdown"])?;
        // The container is gone a moment after the command returns.
        for _ in 0..50 {
            if !self.is_active()? {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        if let Some(pid) = self.server() {
            bail!("Darling did not stop. End its process {pid} (kill {pid}) or restart the computer");
        }
        bail!("Darling did not stop: {}", crate::redact::redact(String::from_utf8_lossy(&out.stderr).trim()))
    }

    /// The process that serves this prefix. `darling status` finds it through a file in the prefix, which can be missing.
    fn server(&self) -> Option<u32> {
        fs::read_dir("/proc").ok()?.flatten().find_map(|e| {
            let pid = e.file_name().to_str()?.parse().ok()?;
            serves(&fs::read(e.path().join("cmdline")).ok()?, &self.prefix).then_some(pid)
        })
    }

    fn is_active(&self) -> Result<bool> {
        Ok(self.status()?.container.running || self.server().is_some())
    }

    /// The prefix is an overlay, so its files may only change while nothing runs in it.
    pub fn require_stopped(&self) -> Result<()> {
        ensure!(!self.is_active()?, "Canva's Darling container is running. Quit Canva and stop it first (canva-linux stop)");
        Ok(())
    }
}

fn serves(cmdline: &[u8], prefix: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let mut args = cmdline.split(|b| *b == 0);
    args.next().is_some_and(|a| a.rsplit(|b| *b == b'/').next() == Some(b"darlingserver"))
        && args.next() == Some(prefix.as_os_str().as_bytes())
}

fn find_launcher(root: &Path) -> Option<PathBuf> {
    ["bin/darling", "usr/bin/darling", "usr/local/bin/darling", "darling/bin/darling"]
        .iter()
        .map(|p| root.join(p))
        .find(|p| fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
}

/// Names of the managed runtimes, and which one is in use.
pub fn list(paths: &Paths) -> (Vec<String>, Option<String>) {
    let mut names: Vec<String> = fs::read_dir(paths.runtimes())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| valid_name(n))
        .collect();
    names.sort();
    (names, link_name(&current_link(paths)))
}

/// Unpacks a Darling build (a tar archive with bin/darling) next to the others and switches to it.
/// The previous one is kept for `rollback`.
pub fn add(paths: &Paths, archive: &Path, name: &str) -> Result<()> {
    ensure!(valid_name(name), "a runtime name may contain letters, digits, dots, dashes and underscores");
    let dest = paths.runtimes().join(name);
    ensure!(!dest.exists(), "there already is a runtime called {name}");
    private_dir(&paths.runtimes())?;
    let tmp = paths.runtimes().join(format!(".unpack-{}", std::process::id()));
    remove_if_exists(&tmp)?;
    private_dir(&tmp)?;
    let result = unpack(archive, &tmp).and_then(|()| {
        // An archive usually has one top directory.
        let entries: Vec<_> = fs::read_dir(&tmp)?.flatten().collect();
        let root = if find_launcher(&tmp).is_some() {
            tmp.clone()
        } else if entries.len() == 1 && find_launcher(&entries[0].path()).is_some() {
            entries[0].path()
        } else {
            bail!("the archive contains no Darling launcher (bin/darling)")
        };
        fs::rename(root, &dest)?;
        Ok(())
    });
    let _ = remove_if_exists(&tmp);
    result?;
    select(paths, name)
}

fn unpack(archive: &Path, dir: &Path) -> Result<()> {
    unpack_tar(decompress(File::open(archive).with_context(|| format!("opening {}", archive.display()))?)?, dir)
}

/// Reads through gzip, zstd, xz or no compression.
pub(crate) fn decompress(mut f: impl Read + Seek + 'static) -> Result<Box<dyn Read>> {
    let mut magic = [0u8; 6];
    let n = f.read(&mut magic)?;
    f.rewind()?;
    let f = BufReader::new(f);
    Ok(match &magic[..n] {
        [0x1f, 0x8b, ..] => Box::new(flate2::read::MultiGzDecoder::new(f)),
        [0x28, 0xb5, 0x2f, 0xfd, ..] => Box::new(zstd::Decoder::new(f)?),
        [0xfd, b'7', b'z', b'X', b'Z', 0] => Box::new(xz2::read::XzDecoder::new_multi_decoder(f)),
        _ => Box::new(f),
    })
}

/// Unpacks a tar stream; `tar` refuses entries outside `dir`. Ownership and setuid bits are not kept.
pub(crate) fn unpack_tar(reader: impl Read, dir: &Path) -> Result<()> {
    let mut tar = tar::Archive::new(reader);
    tar.set_preserve_permissions(false);
    tar.set_preserve_mtime(true);
    for e in tar.entries()? {
        let mut e = e.context("the archive is damaged")?;
        use tar::EntryType::*;
        ensure!(
            matches!(e.header().entry_type(), Regular | Directory | Symlink | Link | Continuous | GNUSparse),
            "the archive contains a special file"
        );
        let path = e.path()?.into_owned();
        ensure!(e.unpack_in(dir).context("the archive is damaged")?, "unsafe path in archive: {}", path.display());
    }
    // The archive ends before the compressed file does. Its checksum is at the very end and is only compared when read.
    std::io::copy(&mut tar.into_inner(), &mut std::io::sink()).context("the archive is damaged")?;
    Ok(())
}

pub fn select(paths: &Paths, name: &str) -> Result<()> {
    ensure!(valid_name(name), "no such runtime");
    ensure!(find_launcher(&paths.runtimes().join(name)).is_some(), "there is no runtime called {name}");
    let old = link_name(&current_link(paths));
    if old.as_deref() == Some(name) {
        return Ok(());
    }
    if let Some(old) = old {
        replace_link(&previous_link(paths), &old)?;
    }
    replace_link(&current_link(paths), name)
}

pub fn rollback(paths: &Paths) -> Result<String> {
    let name = link_name(&previous_link(paths)).context("there is no earlier runtime to go back to")?;
    select(paths, &name)?;
    Ok(name)
}

pub fn remove(paths: &Paths, name: &str) -> Result<()> {
    ensure!(valid_name(name), "no such runtime");
    ensure!(link_name(&current_link(paths)).as_deref() != Some(name), "{name} is in use; switch to another runtime first");
    ensure!(paths.runtimes().join(name).is_dir(), "there is no runtime called {name}");
    if link_name(&previous_link(paths)).as_deref() == Some(name) {
        remove_if_exists(&previous_link(paths))?;
    }
    remove_if_exists(&paths.runtimes().join(name))
}

fn replace_link(link: &Path, target: &str) -> Result<()> {
    let tmp = link.with_extension("new");
    remove_if_exists(&tmp)?;
    symlink(target, &tmp)?;
    fs::rename(&tmp, link)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_of_other_programs_stay_out_of_canva() {
        for name in ["HOME", "LC_TIME", "XDG_RUNTIME_DIR", "WAYLAND_DISPLAY", "DARLING_NONROOT", "HTTPS_PROXY", "VK_ICD_FILENAMES"] {
            assert!(passed_on(name), "{name}");
        }
        for name in ["SSH_AUTH_SOCK", "GITHUB_TOKEN", "AWS_SECRET_ACCESS_KEY", "GPG_AGENT_INFO", "CANVA_SANDBOX", "LD_PRELOAD", "DBUS_X"] {
            assert!(!passed_on(name), "{name}");
        }
    }

    #[test]
    fn names() {
        for (n, ok) in [("nightly-20261223", true), ("..", false), ("current", false), ("a/b", false), ("-x", false), ("", false)] {
            assert_eq!(valid_name(n), ok, "{n}");
        }
    }

    #[test]
    fn the_server_of_a_prefix_is_recognised() {
        let p = Path::new("/home/a/prefix");
        assert!(serves(b"darlingserver\0/home/a/prefix\0\x31000\0\x31000\0", p));
        for other in [&b"darlingserver\0/home/a/.darling\0"[..], b"cat\0/home/a/prefix\0", b"darlingserver", b""] {
            assert!(!serves(other, p));
        }
    }

    #[test]
    fn status_of_an_unknown_future_version_is_read() {
        let s: Status = serde_json::from_str(
            r#"{"schema":2,"new":{},"darling":{"branch":"master","commit":"abc","x":1},"container":{"running":true},"prefix":{"state":null}}"#,
        )
        .unwrap();
        assert!(s.container.running);
        assert_eq!(s.version(), "master @ abc");
    }
}
