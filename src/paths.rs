use anyhow::{bail, Context, Result};
use std::fs;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

/// Every location this program writes to. All of them are private to the user.
#[derive(Debug, Clone)]
pub struct Paths {
    pub config: PathBuf,
    pub data: PathBuf,
    pub state: PathBuf,
    /// `$XDG_DATA_HOME`, for desktop files and icons.
    pub xdg_data: PathBuf,
}

impl Paths {
    pub fn from_env() -> Result<Self> {
        let home = std::env::var_os("HOME").map(PathBuf::from).filter(|p| p.is_absolute()).context("HOME is not set")?;
        // The XDG specification says relative values must be ignored.
        let dir = |var: &str, default: &str| {
            std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(default))
        };
        let xdg_data = dir("XDG_DATA_HOME", ".local/share");
        Ok(Self {
            config: dir("XDG_CONFIG_HOME", ".config").join("canva-linux"),
            data: xdg_data.join("canva-linux"),
            state: dir("XDG_STATE_HOME", ".local/state").join("canva-linux"),
            xdg_data,
        })
    }

    pub fn config_file(&self) -> PathBuf {
        self.config.join("config.toml")
    }
    /// The DPREFIX used for Canva and nothing else.
    pub fn prefix(&self) -> PathBuf {
        self.data.join("prefix")
    }
    pub fn runtimes(&self) -> PathBuf {
        self.data.join("runtimes")
    }
    pub fn versions(&self) -> PathBuf {
        self.data.join("versions")
    }
    pub fn staging(&self) -> PathBuf {
        self.data.join("staging")
    }
    pub fn backups(&self) -> PathBuf {
        self.data.join("backups")
    }
    pub fn receipt(&self) -> PathBuf {
        self.data.join("install.json")
    }
    pub fn journal(&self) -> PathBuf {
        self.data.join("transaction.json")
    }
    pub fn logs(&self) -> PathBuf {
        self.state.join("logs")
    }
    /// Exists from the moment the user stops Canva until it has ended.
    pub fn stop_wanted(&self) -> PathBuf {
        self.state.join("stop-wanted")
    }
    pub fn last_launch(&self) -> PathBuf {
        self.state.join("last-launch.json")
    }
    pub fn downloads(&self) -> PathBuf {
        self.data.join("downloads")
    }
    pub fn last_check(&self) -> PathBuf {
        self.state.join("last-update-check")
    }
    /// Downloads of this program itself, one directory for each version.
    pub fn updates(&self) -> PathBuf {
        self.data.join("updates")
    }
    pub fn update_journal(&self) -> PathBuf {
        self.updates().join("transaction.json")
    }
    pub fn program_updates(&self) -> PathBuf {
        self.state.join("program-updates.json")
    }
    pub fn graphics_failure(&self) -> PathBuf {
        self.state.join("graphics-failure.json")
    }
    pub fn installed_app(&self) -> PathBuf {
        self.prefix().join("Applications/Canva.app")
    }
}

/// Creates a directory readable only by its owner, and tightens one that already exists.
pub fn private_dir(path: &Path) -> Result<()> {
    fs::DirBuilder::new().recursive(true).mode(0o700).create(path).with_context(|| format!("creating {}", path.display()))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    Ok(())
}

/// Writes a file so that a crash leaves either the old or the new content, readable only by its owner.
pub fn write_atomic(path: &Path, content: &[u8]) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let dir = path.parent().context("path has no parent")?;
    private_dir(dir)?;
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
    f.write_all(content)?;
    f.sync_all()?;
    fs::rename(&tmp, path)?;
    fs::File::open(dir)?.sync_all()?;
    Ok(())
}

/// Accepts only a plain relative path: no root, no `..`, no NUL or control characters.
pub fn check_relative(name: &str) -> Result<&Path> {
    if name.is_empty() || name.chars().any(|c| c.is_control()) {
        bail!("unsafe path in archive: {name:?}");
    }
    let path = Path::new(name);
    if path.components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) {
        bail!("unsafe path in archive: {name:?}");
    }
    Ok(path)
}

/// Whether the symbolic link at `link` (relative to `root`) stays inside `root` when followed lexically.
pub fn link_stays_inside(link: &Path, target: &Path) -> bool {
    let mut depth = link.parent().map_or(0, |p| p.components().filter(|c| matches!(c, Component::Normal(_))).count());
    for c in target.components() {
        match c {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir => match depth.checked_sub(1) {
                Some(d) => depth = d,
                None => return false,
            },
            _ => return false,
        }
    }
    true
}

pub fn remove_if_exists(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
    .with_context(|| format!("removing {}", path.display()))
}

/// Held while something in the data directory changes, so that two managers cannot do it at once.
pub struct Lock(#[allow(dead_code)] fs::File);

impl Lock {
    pub fn acquire(paths: &Paths) -> Result<Self> {
        Self::at(&paths.data)
    }

    /// For something else than Canva and Darling, which has its own directory.
    pub fn at(dir: &Path) -> Result<Self> {
        private_dir(dir)?;
        let file = fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("lock"))?;
        // A program that another thread is just starting shares the lock for a moment, so one refusal means nothing.
        for _ in 0..20 {
            if rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive).is_ok() {
                return Ok(Self(file));
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        bail!("another canva-linux operation is in progress")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths() {
        assert!(check_relative("Vol/Canva.app/Contents/Info.plist").is_ok());
        for bad in ["", "/etc/passwd", "../x", "a/../../x", "a\nb", "a\0b"] {
            assert!(check_relative(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_lock_waits_a_moment_and_then_refuses() {
        let d = tempfile::tempdir().unwrap();
        let p = |n: &str| d.path().join(n);
        let paths = Paths { config: p("c"), data: p("d"), state: p("s"), xdg_data: p("x") };
        let held = Lock::acquire(&paths).unwrap();
        assert!(Lock::acquire(&paths).is_err());
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            drop(held);
        });
        assert!(Lock::acquire(&paths).is_ok());
        release.join().unwrap();
    }

    #[test]
    fn links() {
        let ok = |l: &str, t: &str| link_stays_inside(Path::new(l), Path::new(t));
        assert!(ok("F.framework/Resources", "Versions/Current/Resources"));
        assert!(ok("a/b/c", "../../d"));
        assert!(!ok("a/b", "../../etc"));
        assert!(!ok("a", "/etc/passwd"));
        assert!(!ok("a/b", "x/../../../y"));
    }
}
