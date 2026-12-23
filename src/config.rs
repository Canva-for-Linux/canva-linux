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
    /// Let Chromium decide. On the one real graphics card tried so far its GPU process crashed.
    Auto,
    /// Start with `--disable-gpu`.
    #[default]
    Software,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub display: Display,
    pub gpu: Gpu,
    /// Device scale factor for Chromium; none keeps what the display reports.
    pub scale: Option<f64>,
    /// A Darling launcher to use instead of the managed or system one.
    pub darling: Option<PathBuf>,
    /// Have dyld list every missing symbol of a launch. Slower; for diagnosis.
    pub collect_missing_symbols: bool,
    /// Look for a new Canva once a day, when the manager opens or Canva closes, and install it.
    pub auto_update: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self { display: Display::Auto, gpu: Gpu::default(), scale: None, darling: None, collect_missing_symbols: false, auto_update: true }
    }
}

impl Config {
    pub fn load(paths: &Paths) -> Result<Self> {
        let file = paths.config_file();
        match std::fs::read_to_string(&file) {
            Ok(s) => {
                let c: Self = toml::from_str(&s).with_context(|| format!("reading {}", file.display()))?;
                c.check()?;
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
        Ok(())
    }

    /// Switches for the application itself. All of them are Chromium's own.
    pub fn app_args(&self) -> Vec<String> {
        let mut args = Vec::new();
        if self.gpu == Gpu::Software {
            args.push("--disable-gpu".into());
        } else {
            // Darling's Metal compiler does not take the shaders of Chromium's newer renderer ("pointer to array<T, N>"
            // as a member). With it the GPU process fails three times and Chromium goes on without the GPU. The older
            // renderer works with the GPU.
            args.push("--disable-features=SkiaGraphite".into());
        }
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
        assert_eq!(c.app_args(), ["--disable-gpu", "--force-device-scale-factor=1.5"]);
        assert!(Config { scale: Some(9.0), ..Default::default() }.check().is_err());
        assert!(toml::from_str::<Config>("typo = 1").is_err());
        assert_eq!(Config::default().app_args(), ["--disable-gpu"]);
        assert_eq!(Config { gpu: Gpu::Auto, ..Default::default() }.app_args(), ["--disable-features=SkiaGraphite"]);
    }
}
