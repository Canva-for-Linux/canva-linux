use anyhow::{Context, Result};
use canva_linux::{config::*, *};
use clap::{Parser, Subcommand};
use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;

/// Installs and runs the macOS Canva app through Darling. Unofficial; not affiliated with Canva or Apple.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Open the manager window (the default)
    Gui,
    /// Check a Canva disk image without installing it
    Inspect {
        dmg: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Download the current Canva from Canva's release server and install it
    Install {
        /// Use this macOS disk image instead of downloading one
        #[arg(long)]
        dmg: Option<PathBuf>,
        /// Install the image even if Apple's certificates do not prove that Canva signed it. You vouch for the file
        #[arg(long, requires = "dmg")]
        allow_unverified_signer: bool,
    },
    /// Install a newer Canva if there is one
    Update,
    /// Start Canva, or hand it links and files
    Run { targets: Vec<String> },
    /// Stop Canva's Darling container
    Stop,
    /// Verify the installed files and write the menu entries again
    Repair,
    /// Go back to the version of Canva that was replaced last
    Rollback,
    /// Remove Canva
    Uninstall {
        /// Also delete the prefix: the signed-in session and local files in it
        #[arg(long)]
        user_data: bool,
    },
    /// Back up or restore the prefix
    #[command(subcommand)]
    Prefix(PrefixCmd),
    /// Manage Darling builds
    #[command(subcommand)]
    Runtime(RuntimeCmd),
    /// Update Canva for Linux itself. Canva has its own command: update
    #[command(subcommand)]
    Program(ProgramCmd),
    /// The part of an update that runs as root
    #[command(hide = true)]
    InstallPackage {
        #[arg(long)]
        package: PathBuf,
        #[arg(long)]
        sha256: String,
        #[arg(long)]
        as_version: String,
        #[arg(long, requires_all = ["fallback_sha256", "fallback_version"])]
        fallback: Option<PathBuf>,
        #[arg(long)]
        fallback_sha256: Option<String>,
        #[arg(long)]
        fallback_version: Option<String>,
        #[arg(long)]
        downgrade: bool,
    },
    /// Change settings; without options, show them
    Config {
        #[arg(long, value_parser = ["auto", "wayland", "x11"])]
        display: Option<String>,
        #[arg(long, value_parser = ["auto", "software"])]
        gpu: Option<String>,
        /// "off" lets Canva start when its web pages cannot be confined. They then have all your rights
        #[arg(long, value_parser = ["required", "off"])]
        sandbox: Option<String>,
        /// 0.5 to 4, or 0 for what the display reports
        #[arg(long)]
        scale: Option<f64>,
        #[arg(long)]
        collect_missing_symbols: Option<bool>,
        #[arg(long)]
        auto_update: Option<bool>,
        /// New versions of Canva for Linux itself: only tell about them, or also install them when Canva is closed
        #[arg(long, value_parser = ["off", "notify", "automatic"])]
        program_updates: Option<String>,
        /// Hours between two looks for one, 1 to 720
        #[arg(long)]
        program_update_hours: Option<u32>,
    },
    /// Show what works and what does not
    Diagnose {
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum PrefixCmd {
    /// Write a backup. It contains the signed-in session
    Backup,
    /// List backups
    List,
    /// Replace the prefix with a backup; the present one is moved aside
    Restore { archive: PathBuf },
}

#[derive(Subcommand)]
enum ProgramCmd {
    /// Look for a new version and download it, without installing it
    Check,
    /// Install the newest version
    Update,
    /// Go back to the version that the last update replaced
    Rollback,
    /// Show the installed version and earlier updates
    History,
}

#[derive(Subcommand)]
enum RuntimeCmd {
    /// Install the build that belongs to this version of Canva for Linux
    Update,
    /// List managed builds
    List,
    /// Add a build from a tar archive and use it
    Add {
        archive: PathBuf,
        #[arg(long)]
        name: String,
    },
    /// Switch to a build
    Use { name: String },
    /// Go back to the build used before
    Rollback,
    /// Delete a build that is not in use
    Remove { name: String },
}

fn run(cli: Cli) -> Result<ExitCode> {
    let paths = paths::Paths::from_env()?;
    let say = |m: &str| eprintln!("{m}…");
    let config = || Config::load(&paths);
    match cli.command.unwrap_or(Cmd::Gui) {
        Cmd::Gui => {
            #[cfg(feature = "gui")]
            return Ok(ui::run(paths));
            #[cfg(not(feature = "gui"))]
            anyhow::bail!("this build has no graphical interface; see canva-linux --help");
        }
        Cmd::Inspect { dmg, json } => {
            let i = installer::inspect(&paths, &dmg, &say)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&i)?);
            } else {
                let b = &i.bundle;
                println!("{} {} (build {})", b.identifier, b.version, b.build);
                println!("SHA-256        {}", i.sha256);
                println!("Architectures  {}", b.architectures.join(", "));
                println!("Requires       macOS {}", b.minimum_macos.as_deref().unwrap_or("?"));
                if let Some(e) = &b.electron {
                    println!("Electron       {e}");
                }
                println!("Links          {} system libraries", b.system_libraries.len());
                println!("Signature      {} files intact", b.verified_files);
                println!(
                    "Signer         {}",
                    b.verified_team.as_deref().map_or("not proven".into(), |t| format!("team {t}, proven up to Apple's root certificate"))
                );
                for n in &i.notes {
                    println!("Note: {n}");
                }
                for p in &i.problems {
                    println!("Problem: {p}");
                }
            }
            if !i.problems.is_empty() {
                return Ok(ExitCode::from(2));
            }
        }
        Cmd::Install { dmg: Some(dmg), allow_unverified_signer } => {
            let signer = if allow_unverified_signer { installer::Signer::Any } else { installer::Signer::MustBeCanva };
            println!("Installed Canva {}", installer::install(&paths, &config()?, &dmg, signer, &say)?.version)
        }
        Cmd::Install { dmg: None, .. } | Cmd::Update => match feed::Feed::official().install_latest(&paths, &config()?, &say)? {
            Some(r) => println!("Installed Canva {}", r.version),
            None => println!("Canva is up to date"),
        },
        Cmd::Run { targets } => {
            let c = config()?;
            let running = launcher::is_running(&paths);
            if running {
                // Without targets this brings the running application to the front.
                launcher::open(&paths, &c, &targets)?;
                return Ok(ExitCode::SUCCESS);
            }
            if targets.is_empty() {
                let p = paths.clone();
                std::thread::spawn(move || update::Updater::official().watch(&p));
                let l = launcher::launch(&paths, &c, &[])?;
                if let Some(f) = &l.finding {
                    eprintln!("{}: {}", f.kind, f.detail);
                }
                eprintln!("Canva ran for {} s. Log: {}", l.seconds.unwrap_or(0), l.log.display());
                if let (Some(f), false) = (&l.finding, l.exit_code == Some(0) || std::io::stderr().is_terminal()) {
                    desktop::notify_failure(&redact::redact(&f.detail));
                }
                // Canva is closed now, so an update disturbs nobody. A failure is not Canva's and is only mentioned.
                if l.exit_code == Some(0) && feed::check_due(&paths, &c) {
                    let update = runtime::Runtime::find(&paths, &c)
                        .and_then(|r| r.shutdown())
                        .and_then(|()| feed::Feed::official().install_latest(&paths, &c, &say));
                    if let Err(e) = update {
                        eprintln!("No update: {}", redact::redact(&format!("{e:#}")));
                    }
                }
                // Read again: the user may have changed it meanwhile.
                let c = config()?;
                if l.exit_code == Some(0) && c.program_updates == ProgramUpdates::Automatic && !launcher::is_running(&paths) {
                    let update = runtime::Runtime::find(&paths, &c)
                        .and_then(|r| r.shutdown())
                        .and_then(|()| update::Updater::official().automatic(&paths, &c, &say));
                    match update {
                        Ok(Some(v)) => desktop::notify(APP_ID, "Canva for Linux was updated", &format!("Version {v} is installed.")),
                        Ok(None) => {}
                        Err(e) => {
                            let why = redact::redact(&format!("{e:#}"));
                            eprintln!("No update of Canva for Linux: {why}");
                            desktop::notify(APP_ID, "Canva for Linux was not updated", &why);
                        }
                    }
                }
                return Ok(match l.exit_code {
                    Some(0) => ExitCode::SUCCESS,
                    _ if l.stopped => ExitCode::SUCCESS,
                    _ => ExitCode::FAILURE,
                });
            }
            launcher::open(&paths, &c, &targets)?;
        }
        Cmd::Stop => launcher::stop(&paths, &config()?)?,
        Cmd::Repair => println!("{} files are intact", installer::repair(&paths)?),
        Cmd::Rollback => println!("Canva {} is installed again", installer::rollback(&paths, &config()?)?.version),
        Cmd::Uninstall { user_data } => {
            let copies = installer::uninstall(&paths, &config()?, user_data)?;
            println!("Canva was removed{}", if user_data { "" } else { ". Its prefix was kept" });
            if user_data && !copies.is_empty() {
                println!("These copies still hold your session. Delete them if you do not need them:");
                copies.iter().for_each(|c| println!("  {}", c.display()));
            }
        }
        Cmd::Prefix(c) => match c {
            PrefixCmd::Backup => println!("{}", prefix::backup(&paths, &runtime::Runtime::find(&paths, &config()?)?)?.display()),
            PrefixCmd::List => prefix::backups(&paths).iter().for_each(|b| println!("{}", b.display())),
            PrefixCmd::Restore { archive } => {
                if let Some(old) = prefix::restore(&paths, &runtime::Runtime::find(&paths, &config()?)?, &archive)? {
                    println!("The earlier prefix is now {}", old.display());
                }
            }
        },
        Cmd::Runtime(c) => {
            if matches!(c, RuntimeCmd::List) {
                let (names, current) = runtime::list(&paths);
                for n in names {
                    println!("{} {n}", if current.as_deref() == Some(&n) { "*" } else { " " });
                }
                return Ok(ExitCode::SUCCESS);
            }
            if matches!(c, RuntimeCmd::Update) {
                match update::Updater::official().update_runtime(&paths, &config()?, &say)? {
                    Some(n) => println!("Using {n}"),
                    None => println!("The Darling build in use is the right one"),
                }
                return Ok(ExitCode::SUCCESS);
            }
            let _lock = paths::Lock::acquire(&paths)?;
            // The new build must not take over a container that the old one started.
            if let Ok(r) = runtime::Runtime::find(&paths, &config()?) {
                r.require_stopped()?;
            }
            match c {
                RuntimeCmd::List | RuntimeCmd::Update => {}
                RuntimeCmd::Add { archive, name } => runtime::add(&paths, &archive, &name)?,
                RuntimeCmd::Use { name } => runtime::select(&paths, &name)?,
                RuntimeCmd::Rollback => println!("Using {}", runtime::rollback(&paths)?),
                RuntimeCmd::Remove { name } => runtime::remove(&paths, &name)?,
            }
        }
        Cmd::Program(c) => program(&paths, c, &say)?,
        Cmd::InstallPackage { package, sha256, as_version, fallback, fallback_sha256, fallback_version, downgrade } => {
            let request = update::Request { package, version: as_version, fallback: fallback.zip(fallback_version), downgrade };
            update::install_package(&request, &sha256, fallback_sha256.as_deref())?;
        }
        Cmd::Config { display, gpu, sandbox, scale, collect_missing_symbols, auto_update, program_updates, program_update_hours } => {
            let mut c = config()?;
            if let Some(d) = display {
                c.display = match d.as_str() {
                    "wayland" => Display::Wayland,
                    "x11" => Display::X11,
                    _ => Display::Auto,
                };
            }
            if let Some(g) = gpu {
                c.gpu = if g == "software" { Gpu::Software } else { Gpu::Auto };
                graphics::forget(&paths)?;
            }
            if let Some(s) = sandbox {
                c.sandbox = if s == "off" { Sandbox::Off } else { Sandbox::Required };
            }
            if let Some(s) = scale {
                c.scale = (s != 0.0).then_some(s);
            }
            if let Some(m) = collect_missing_symbols {
                c.collect_missing_symbols = m;
            }
            if let Some(a) = auto_update {
                c.auto_update = a;
            }
            if let Some(p) = program_updates {
                c.program_updates = match p.as_str() {
                    "off" => ProgramUpdates::Off,
                    "automatic" => ProgramUpdates::Automatic,
                    _ => ProgramUpdates::Notify,
                };
            }
            if let Some(h) = program_update_hours {
                c.program_update_hours = h;
            }
            c.save(&paths)?;
            print!("{}", toml_text(&c)?);
        }
        Cmd::Diagnose { json } => {
            let c = config()?;
            if json {
                println!("{}", diagnostics::report_json(&paths, &c));
            } else {
                let r = diagnostics::report(&paths, &c);
                println!(
                    "{} · {} · {} MiB\n{}\n{}",
                    r.host.distribution,
                    r.host.kernel,
                    r.host.memory_mib,
                    r.host.cpu,
                    r.host.gpus.join("\n")
                );
                for k in r.checks {
                    println!("{} {}: {}", if k.ok { "ok  " } else { "FAIL" }, k.name, k.detail);
                }
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn program(paths: &paths::Paths, command: ProgramCmd, say: &dyn Fn(&str)) -> Result<()> {
    let u = update::Updater::official();
    match command {
        ProgramCmd::Check => match u.prepare(paths, say)? {
            Some(r) if u.kind.is_some() => {
                println!("Version {} is ready, {}. Install it with: canva-linux program update", r.version, u.trust())
            }
            Some(r) => println!("Version {} is available: {}/releases", r.version, update::SITE),
            None => println!("Version {} is the newest", u.installed_version()?),
        },
        ProgramCmd::Update => match u.update(paths, &Config::load(paths)?, say)? {
            Some(v) => println!("Canva for Linux {v} is installed"),
            None => println!("Version {} is the newest", u.installed_version()?),
        },
        ProgramCmd::Rollback => println!("Canva for Linux {} is installed again", u.rollback(paths, &Config::load(paths)?, say)?),
        ProgramCmd::History => {
            println!("Installed: {}", u.installed_version()?);
            for e in update::State::load(paths).history.iter().rev() {
                println!("{}: {}", e.age(), e.describe());
            }
        }
    }
    Ok(())
}

fn toml_text(c: &Config) -> Result<String> {
    toml::to_string(c).context("showing the settings")
}

#[cfg(feature = "gui")]
mod ui;

fn main() -> ExitCode {
    let cli = Cli::parse();
    let starts_canva = matches!(cli.command, Some(Cmd::Run { .. }));
    match run(cli) {
        Ok(c) => c,
        Err(e) => {
            let text = redact::redact(&format!("{e:#}"));
            eprintln!("canva-linux: {text}");
            if starts_canva && !std::io::stderr().is_terminal() {
                desktop::notify_failure(&text);
            }
            ExitCode::FAILURE
        }
    }
}
