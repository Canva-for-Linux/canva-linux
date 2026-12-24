use crate::bundle::{host_arch, Bundle};
use crate::codesign;
use crate::config::Config;
use crate::dmg::Image;
use crate::paths::{private_dir, remove_if_exists, write_atomic, Lock, Paths};
use crate::runtime::Runtime;
use crate::{desktop, prefix, CANVA_BUNDLE_ID, CANVA_SCHEME, CANVA_TEAM_ID};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// What is installed, written after the files are in place.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Receipt {
    pub version: String,
    pub build: String,
    pub dmg_sha256: String,
    pub installed_at: u64,
    /// Directory in `versions` that holds the replaced application.
    pub previous: Option<Box<Previous>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Previous {
    pub directory: String,
    pub receipt: Receipt,
}

/// Exists only while the application is being swapped.
#[derive(Debug, Serialize, Deserialize)]
struct Journal {
    /// Where the old application was moved, if there was one.
    kept: Option<PathBuf>,
    receipt: Receipt,
}

#[derive(Debug, Clone, Serialize)]
pub struct Inspection {
    pub sha256: String,
    pub size: u64,
    pub bundle: Bundle,
    /// Reasons not to install.
    pub problems: Vec<String>,
    pub notes: Vec<String>,
}

pub type Progress<'a> = &'a dyn Fn(&str);

/// Whether an image may be installed whose signer is not proven to be Canva.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signer {
    MustBeCanva,
    /// The user vouches for the file.
    Any,
}

fn judge(b: &Bundle, signer: Signer) -> (Vec<String>, Vec<String>) {
    let (mut problems, mut notes) = (Vec::new(), Vec::new());
    if b.identifier != CANVA_BUNDLE_ID {
        problems.push(format!("this is {}, not Canva ({CANVA_BUNDLE_ID})", b.identifier));
    }
    if !b.runs_on(host_arch()) {
        problems.push(format!("it has no {} code (only {})", host_arch(), b.architectures.join(", ")));
    }
    if b.claimed_identifier != b.identifier {
        problems.push("its signature belongs to another application".into());
    }
    if b.verified_team.as_deref() != Some(CANVA_TEAM_ID) {
        let why = match (&b.verified_team, &b.signer_problem) {
            (Some(t), _) => format!("it is signed by the team {t}"),
            (None, Some(e)) => e.clone(),
            (None, None) => "unknown signer".into(),
        };
        let text = format!("it is not proven to come from Canva ({why})");
        if signer == Signer::MustBeCanva { &mut problems } else { &mut notes }.push(text);
    }
    if !b.unsealed_files.is_empty() {
        problems.push(format!("{} files are not covered by its signature, such as {}", b.unsealed_files.len(), b.unsealed_files[0]));
    }
    if !b.url_schemes.iter().any(|s| s == CANVA_SCHEME) {
        notes.push("It does not register canva:// links, so signing in through the browser may not return to it.".into());
    }
    (problems, notes)
}

fn unpack(paths: &Paths, dmg: &Path, signer: Signer, progress: Progress) -> Result<(Inspection, PathBuf)> {
    progress("Checking the disk image");
    let image = Image::open(dmg)?;
    progress("Unpacking");
    remove_if_exists(&paths.staging())?;
    let app = image.extract_app(&paths.staging())?;
    progress("Verifying the application");
    let bundle = Bundle::read(&app)?.with_seal(codesign::verify(&app)?, &app);
    let (problems, notes) = judge(&bundle, signer);
    Ok((Inspection { sha256: image.sha256, size: image.size, bundle, problems, notes }, app))
}

/// Reads a disk image without installing it.
pub fn inspect(paths: &Paths, dmg: &Path, progress: Progress) -> Result<Inspection> {
    let _lock = Lock::acquire(paths)?;
    let r = unpack(paths, dmg, Signer::MustBeCanva, progress).map(|(i, _)| i);
    let _ = remove_if_exists(&paths.staging());
    r
}

pub fn receipt(paths: &Paths) -> Option<Receipt> {
    serde_json::from_slice(&fs::read(paths.receipt()).ok()?).ok()
}

/// The guest's /Applications, refused when it is a link: writing through it could leave the prefix.
fn applications(paths: &Paths) -> Result<PathBuf> {
    let dir = paths.prefix().join("Applications");
    match fs::symlink_metadata(&dir) {
        Ok(m) => ensure!(m.is_dir(), "{} is not a directory", dir.display()),
        Err(_) => fs::create_dir(&dir).with_context(|| format!("creating {}", dir.display()))?,
    }
    Ok(dir)
}

pub fn install(paths: &Paths, config: &Config, dmg: &Path, signer: Signer, progress: Progress) -> Result<Receipt> {
    let runtime = Runtime::find(paths, config)?;
    let _lock = Lock::acquire(paths)?;
    recover(paths)?;
    runtime.require_stopped()?;
    let result = (|| {
        let (found, staged) = unpack(paths, dmg, signer, progress)?;
        ensure!(found.problems.is_empty(), "This disk image cannot be installed: {}", found.problems.join("; "));
        progress("Preparing the Darling prefix");
        runtime.create_prefix()?;
        runtime.require_stopped()?;
        progress("Installing");
        let old = receipt(paths).filter(|_| paths.installed_app().exists());
        let new = Receipt {
            version: found.bundle.version,
            build: found.bundle.build,
            dmg_sha256: found.sha256,
            installed_at: prefix::now(),
            previous: None,
        };
        swap(paths, &staged, new, old)
    })();
    let _ = remove_if_exists(&paths.staging());
    let done = result?;
    progress("Adding Canva to the applications menu");
    desktop::install(paths)?;
    Ok(done)
}

/// Puts `staged` in place of the installed application. Every step can be undone by `recover`.
fn swap(paths: &Paths, staged: &Path, mut new: Receipt, old: Option<Receipt>) -> Result<Receipt> {
    applications(paths)?;
    private_dir(&paths.versions())?;
    let target = paths.installed_app();
    let kept = target.exists().then(|| {
        let stamp = old.as_ref().map_or_else(|| "unknown".into(), |r| r.version.clone());
        let mut dir = format!("{stamp}-{}", prefix::now());
        while paths.versions().join(&dir).exists() {
            dir.push('x');
        }
        dir
    });
    let stale = old.as_ref().and_then(|r| r.previous.as_ref()).map(|p| p.directory.clone());
    if let (Some(d), Some(mut r)) = (&kept, old) {
        r.previous = None;
        new.previous = Some(Box::new(Previous { directory: d.clone(), receipt: r }));
    }
    let journal = Journal { kept: kept.map(|d| paths.versions().join(d)), receipt: new.clone() };
    write_atomic(&paths.journal(), &serde_json::to_vec_pretty(&journal)?)?;
    let moved = (|| {
        if let Some(k) = &journal.kept {
            fs::rename(&target, k)?;
        }
        fs::rename(staged, &target)?;
        write_atomic(&paths.receipt(), &serde_json::to_vec_pretty(&new)?)
    })();
    if let Err(e) = moved {
        recover(paths)?;
        return Err(e.context("the installation was undone"));
    }
    remove_if_exists(&paths.journal())?;
    // Only one earlier version is kept, and only removed once the new one is in place.
    if let Some(s) = stale.filter(|s| crate::paths::check_relative(s).is_ok_and(|p| p.components().count() == 1)) {
        if new.previous.as_ref().is_none_or(|p| p.directory != s) {
            let _ = remove_if_exists(&paths.versions().join(s));
        }
    }
    Ok(new)
}

/// Finishes or undoes an installation that was interrupted. Returns whether there was one.
pub fn recover(paths: &Paths) -> Result<bool> {
    let Ok(raw) = fs::read(paths.journal()) else { return Ok(false) };
    let journal: Journal = serde_json::from_slice(&raw).context("the installation journal is damaged")?;
    let target = paths.installed_app();
    let committed = receipt(paths).as_ref() == Some(&journal.receipt) && target.exists();
    if !committed {
        let nothing_before = journal.kept.is_none();
        if let Some(kept) = journal.kept.filter(|k| k.starts_with(paths.versions()) && k.exists()) {
            remove_if_exists(&target)?;
            fs::rename(kept, &target)?;
        } else if nothing_before {
            // There was no application before, so what is there now is from the unfinished installation.
            remove_if_exists(&target)?;
        }
    }
    remove_if_exists(&paths.staging())?;
    remove_if_exists(&paths.journal())?;
    Ok(true)
}

/// Swaps the installed version with the one it replaced. Running it twice goes back again.
pub fn rollback(paths: &Paths, config: &Config) -> Result<Receipt> {
    let runtime = Runtime::find(paths, config)?;
    let _lock = Lock::acquire(paths)?;
    recover(paths)?;
    runtime.require_stopped()?;
    let current = receipt(paths).context("Canva is not installed")?;
    let previous = current.previous.clone().context("there is no earlier version to go back to")?;
    ensure!(crate::paths::check_relative(&previous.directory)?.components().count() == 1, "the receipt is damaged");
    let app = paths.versions().join(&previous.directory);
    ensure!(app.is_dir(), "the earlier version is missing");
    codesign::verify(&app)?;
    swap(paths, &app, previous.receipt, Some(current))
}

/// Verifies the installed files, recovers an interrupted installation and writes the menu entries again.
pub fn repair(paths: &Paths) -> Result<usize> {
    let _lock = Lock::acquire(paths)?;
    recover(paths)?;
    ensure!(receipt(paths).is_some(), "Canva is not installed");
    let app = paths.installed_app();
    let seal = codesign::verify(&app).context("Install Canva again from its disk image")?;
    ensure!(
        seal.unsealed.is_empty(),
        "there are {} unknown files in the application. Install Canva again from its disk image",
        seal.unsealed.len()
    );
    desktop::install(paths)?;
    Ok(seal.checked_files)
}

/// Removes Canva. With `user_data`, also the prefix with the signed-in session. Returns the copies of the session that
/// stay: backups, and prefixes that a restore moved aside.
pub fn uninstall(paths: &Paths, config: &Config, user_data: bool) -> Result<Vec<PathBuf>> {
    let _lock = Lock::acquire(paths)?;
    recover(paths)?;
    let runtime = Runtime::find(paths, config);
    // Before anything is removed: without Darling its prefix cannot be deleted.
    ensure!(!user_data || !paths.prefix().exists() || runtime.is_ok(), "Darling is needed to delete its prefix, and was not found");
    if let Ok(r) = &runtime {
        r.require_stopped()?;
    }
    desktop::remove(paths)?;
    if user_data && paths.prefix().exists() {
        // Darling removes its own work directory too, and refuses while something runs.
        let out = runtime?.command().args(["prefix", "delete", "--force"]).arg(paths.prefix()).output()?;
        ensure!(
            out.status.success(),
            "Darling could not delete its prefix: {}",
            crate::redact::redact(String::from_utf8_lossy(&out.stderr).trim())
        );
    } else if paths.installed_app().exists() {
        applications(paths)?;
        remove_if_exists(&paths.installed_app())?;
    }
    for p in [
        paths.versions(),
        paths.staging(),
        paths.receipt(),
        paths.journal(),
        paths.last_launch(),
        paths.stop_wanted(),
        paths.last_check(),
        paths.graphics_failure(),
        paths.logs(),
        paths.downloads(),
    ] {
        remove_if_exists(&p)?;
    }
    let mut copies = prefix::backups(paths);
    copies.extend(prefix::replaced(paths));
    Ok(copies)
}
