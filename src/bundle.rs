use crate::codesign::{self, Seal};
use anyhow::{ensure, Context, Result};
use goblin::mach::cputype::{CPU_TYPE_ARM64, CPU_TYPE_X86, CPU_TYPE_X86_64};
use goblin::mach::load_command::CommandVariant;
use serde::Serialize;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Default, Serialize)]
pub struct Bundle {
    pub identifier: String,
    pub version: String,
    pub build: String,
    pub executable: String,
    pub minimum_macos: Option<String>,
    pub architectures: Vec<String>,
    pub url_schemes: Vec<String>,
    pub document_extensions: Vec<String>,
    /// Version of the bundled Electron, when there is one.
    pub electron: Option<String>,
    /// System libraries and frameworks that the program and its embedded frameworks link.
    pub system_libraries: BTreeSet<String>,
    pub claimed_identifier: String,
    pub claimed_team: Option<String>,
    pub adhoc_signed: bool,
    /// The team that Apple's certificates prove to be the signer.
    pub verified_team: Option<String>,
    /// Why there is none.
    pub signer_problem: Option<String>,
    pub verified_files: usize,
    pub unsealed_files: Vec<String>,
}

fn text(d: &plist::Dictionary, key: &str) -> Option<String> {
    d.get(key).and_then(|v| v.as_string()).map(str::to_owned)
}

fn strings<'a>(d: &'a plist::Dictionary, list: &str, key: &'a str) -> impl Iterator<Item = String> + 'a {
    d.get(list)
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(move |t| t.as_dictionary()?.get(key)?.as_array())
        .flatten()
        .filter_map(|v| v.as_string().map(str::to_owned))
}

pub fn arch_name(cputype: u32) -> String {
    match cputype {
        CPU_TYPE_X86_64 => "x86_64".into(),
        CPU_TYPE_ARM64 => "arm64".into(),
        CPU_TYPE_X86 => "i386".into(),
        other => format!("cpu{other}"),
    }
}

/// Name a slice needs on this machine.
pub fn host_arch() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x86_64"
    }
}

impl Bundle {
    /// Reads a bundle's metadata. Nothing in the bundle is executed.
    pub fn read(app: &Path) -> Result<Self> {
        let contents = app.join("Contents");
        let info = plist::Value::from_file(contents.join("Info.plist")).context("the application has no readable Info.plist")?;
        let info = info.as_dictionary().context("Info.plist is not a dictionary")?;
        let executable = text(info, "CFBundleExecutable").context("Info.plist names no executable")?;
        ensure!(!executable.contains('/'), "unsafe executable name");
        let mut b = Self {
            identifier: text(info, "CFBundleIdentifier").context("Info.plist has no bundle identifier")?,
            version: text(info, "CFBundleShortVersionString").unwrap_or_default(),
            build: text(info, "CFBundleVersion").unwrap_or_default(),
            minimum_macos: text(info, "LSMinimumSystemVersion"),
            url_schemes: strings(info, "CFBundleURLTypes", "CFBundleURLSchemes").collect(),
            document_extensions: strings(info, "CFBundleDocumentTypes", "CFBundleTypeExtensions").collect(),
            executable,
            ..Default::default()
        };
        ensure!(safe_version(&b.version), "unexpected version string");
        b.read_binary(&contents.join("MacOS").join(b.executable.clone()), true)?;
        if let Ok(dir) = fs::read_dir(contents.join("Frameworks")) {
            for f in dir.flatten() {
                let path = f.path();
                if path.extension().is_some_and(|e| e == "framework") {
                    let name = path.file_stem().unwrap_or_default().to_owned();
                    let _ = b.read_binary(&path.join("Versions/Current").join(&name), false);
                    if name == "Electron Framework" {
                        b.electron = plist::Value::from_file(path.join("Versions/Current/Resources/Info.plist"))
                            .ok()
                            .and_then(|v| text(v.as_dictionary()?, "CFBundleVersion"));
                    }
                }
            }
        }
        Ok(b)
    }

    fn read_binary(&mut self, path: &Path, main: bool) -> Result<()> {
        let data = fs::read(path).context("reading the executable")?;
        for (_, macho) in codesign::slices(&data).context("the executable is not a Mach-O file")? {
            if main {
                self.architectures.push(arch_name(macho.header.cputype()));
            }
            if self.minimum_macos.is_none() {
                self.minimum_macos = macho.load_commands.iter().find_map(|c| match &c.command {
                    CommandVariant::BuildVersion(v) => Some(format!("{}.{}", v.minos >> 16, (v.minos >> 8) & 255)),
                    _ => None,
                });
            }
            self.system_libraries
                .extend(macho.libs.iter().filter(|l| l.starts_with("/System/") || l.starts_with("/usr/lib/")).map(|l| l.to_string()));
        }
        Ok(())
    }

    pub fn with_seal(mut self, seal: Seal, app: &Path) -> Self {
        self.claimed_identifier = seal.identifier;
        self.claimed_team = seal.team_id;
        self.adhoc_signed = seal.adhoc;
        match seal.signer {
            Some(Ok(t)) => self.verified_team = Some(t),
            Some(Err(e)) => self.signer_problem = Some(e),
            None => {}
        }
        self.verified_files = seal.checked_files;
        self.unsealed_files = seal.unsealed.iter().map(|p| p.strip_prefix(app).unwrap_or(p).display().to_string()).collect();
        self
    }

    pub fn runs_on(&self, arch: &str) -> bool {
        self.architectures.iter().any(|a| a == arch)
    }
}

/// The version becomes part of a directory name.
fn safe_version(v: &str) -> bool {
    !v.is_empty() && v.len() < 64 && !v.starts_with('.') && v.chars().all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c))
}

#[cfg(test)]
mod tests {
    #[test]
    fn versions() {
        for (v, ok) in [("1.130.1", true), ("..", false), ("a/b", false), ("", false), (".x", false)] {
            assert_eq!(super::safe_version(v), ok, "{v}");
        }
    }
}
