use crate::graphics::{self, Choice};
use crate::paths::{write_atomic, Paths};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Display {
    /// Wayland when the session has it, else X11.
    #[default]
    Auto,
    Wayland,
    X11,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Gpu {
    /// The graphics card when there is one and it works, else software.
    #[default]
    Auto,
    Software,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Sandbox {
    /// Canva starts only if its web pages are confined.
    #[default]
    Required,
    /// Web pages run with all the rights of the user. For systems that cannot confine them.
    Off,
}

/// What to do about new versions of this program. Canva's own updates are `auto_update`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ProgramUpdates {
    Off,
    /// Download them and tell.
    #[default]
    Notify,
    /// Also install them when Canva is closed.
    Automatic,
}

const PROGRAM_UPDATE_HOURS: u32 = 24;

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// Version 0.1.2 and earlier refuse a file with settings that they do not know, so later ones are only written when
/// they differ from the default. That way a user can go back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub display: Display,
    pub gpu: Gpu,
    #[serde(skip_serializing_if = "is_default")]
    pub sandbox: Sandbox,
    /// Device scale factor for Chromium; none keeps what the display reports.
    pub scale: Option<f64>,
    /// A Darling launcher to use instead of the managed or system one.
    pub darling: Option<PathBuf>,
    /// Have dyld list every missing symbol of a launch. Slower; for diagnosis.
    pub collect_missing_symbols: bool,
    /// Look for a new Canva once a day, when the manager opens or Canva closes, and install it.
    pub auto_update: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub program_updates: ProgramUpdates,
    /// Hours between two looks for a new version of this program.
    #[serde(skip_serializing_if = "is_usual_interval")]
    pub program_update_hours: u32,
    /// Settings of a later version, or mistyped ones.
    #[serde(flatten)]
    pub unknown: toml::Table,
}

fn is_usual_interval(hours: &u32) -> bool {
    *hours == PROGRAM_UPDATE_HOURS
}

impl Default for Config {
    fn default() -> Self {
        Self {
            display: Display::Auto,
            gpu: Gpu::default(),
            sandbox: Sandbox::default(),
            scale: None,
            darling: None,
            collect_missing_symbols: false,
            auto_update: true,
            program_updates: ProgramUpdates::default(),
            program_update_hours: PROGRAM_UPDATE_HOURS,
            unknown: toml::Table::new(),
        }
    }
}

impl Config {
    pub fn load(paths: &Paths) -> Result<Self> {
        let file = paths.config_file();
        match std::fs::read_to_string(&file) {
            Ok(s) => {
                let c: Self = toml::from_str(&s).with_context(|| format!("reading {}", file.display()))?;
                c.check()?;
                if !c.unknown.is_empty() {
                    let names: Vec<_> = c.unknown.keys().map(String::as_str).collect();
                    eprintln!("Not used from {}: {}", file.display(), names.join(", "));
                }
                Ok(c)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("reading {}", file.display())),
        }
    }

    pub fn save(&self, paths: &Paths) -> Result<()> {
        self.check()?;
        write_atomic(&paths.config_file(), toml::to_string(self)?.as_bytes())
    }

    fn check(&self) -> Result<()> {
        if let Some(s) = self.scale {
            anyhow::ensure!((0.5..=4.0).contains(&s), "scale must be between 0.5 and 4");
        }
        anyhow::ensure!((1..=720).contains(&self.program_update_hours), "the interval must be between 1 and 720 hours");
        Ok(())
    }

    /// Without the settings that version 0.1.2 refuses.
    pub(crate) fn for_0_1_2(&self) -> Self {
        let usual = Self::default();
        Self {
            sandbox: usual.sandbox,
            program_updates: usual.program_updates,
            program_update_hours: usual.program_update_hours,
            unknown: usual.unknown,
            ..self.clone()
        }
    }

    /// Switches for the application itself. All of them are Chromium's own.
    pub fn app_args(&self, graphics: &Choice) -> Vec<String> {
        let mut args = vec![graphics::switches(graphics).to_owned()];
        if let Some(s) = self.scale {
            args.push(format!("--force-device-scale-factor={s}"));
        }
        args
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_limits() {
        let c = Config { display: Display::X11, gpu: Gpu::Software, scale: Some(1.5), ..Default::default() };
        assert_eq!(toml::from_str::<Config>(&toml::to_string(&c).unwrap()).unwrap(), c);
        assert_eq!(c.app_args(&Choice::Software(String::new())), ["--disable-gpu", "--force-device-scale-factor=1.5"]);
        assert!(Config { scale: Some(9.0), ..Default::default() }.check().is_err());
        assert!(Config { program_update_hours: 0, ..Default::default() }.check().is_err());
        // kept, so that going back to an earlier version and forth again loses nothing
        let later = toml::from_str::<Config>("later = 1\nscale = 2.0").unwrap();
        assert!(later.scale == Some(2.0) && toml::to_string(&later).unwrap().contains("later = 1"));
        // what 0.1.2 can read
        let text = toml::to_string(&Config::default()).unwrap();
        assert!(!text.contains("sandbox") && !text.contains("program"), "{text}");
        assert_eq!(Config::default().app_args(&Choice::Gpu), ["--disable-angle-features=disableMetalOnNvidia"]);
    }
}
