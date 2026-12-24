//! What this Linux machine is. Read from /proc and /sys; nothing needs privileges.
use serde::Serialize;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize)]
pub struct Host {
    pub distribution: String,
    pub kernel: String,
    pub cpu: String,
    pub memory_mib: u64,
    pub gpus: Vec<String>,
    pub nvidia_driver: Option<String>,
    /// Vulkan driver manifests found on the host. Their presence does not prove that they work.
    pub vulkan_drivers: Vec<String>,
    pub session: String,
    pub desktop: String,
}

pub fn find_program(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .filter(|d| d.is_absolute())
        .map(|d| d.join(name))
        .find(|p| fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
}

fn field(text: &str, key: &str, sep: char) -> Option<String> {
    text.lines().find_map(|l| {
        let (k, v) = l.split_once(sep)?;
        (k.trim() == key).then(|| v.trim().trim_matches('"').to_owned())
    })
}

fn gpus() -> Vec<String> {
    let mut out = Vec::new();
    for e in fs::read_dir("/sys/class/drm").into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.starts_with("card") || name.contains('-') {
            continue;
        }
        out.extend(card(&e.path()));
    }
    out.sort();
    out
}

/// What the graphics card of an entry in /sys/class/drm is.
pub(crate) fn card(entry: &Path) -> Option<String> {
    let uevent = fs::read_to_string(entry.join("device/uevent")).ok()?;
    let vendor = match field(&uevent, "PCI_ID", '=').as_deref().and_then(|i| i.split(':').next()) {
        Some("10DE") => "NVIDIA",
        Some("8086") => "Intel",
        Some("1002") => "AMD",
        _ => "GPU",
    };
    Some(format!(
        "{vendor} {} (driver {})",
        field(&uevent, "PCI_ID", '=').unwrap_or_default(),
        field(&uevent, "DRIVER", '=').unwrap_or_default()
    ))
}

fn vulkan_manifests() -> Vec<PathBuf> {
    let dirs = ["/usr/share/vulkan/icd.d", "/etc/vulkan/icd.d"].iter().flat_map(|d| fs::read_dir(d).into_iter().flatten().flatten());
    let mut files: Vec<_> = dirs.map(|e| e.path()).collect();
    files.sort();
    files
}

impl Host {
    pub(crate) fn vulkan_manifests(&self) -> Vec<PathBuf> {
        vulkan_manifests()
    }

    pub fn detect() -> Self {
        let read = |p: &str| fs::read_to_string(p).unwrap_or_default();
        let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let mut vulkan: Vec<_> = vulkan_manifests().iter().filter_map(|f| Some(f.file_stem()?.to_string_lossy().into_owned())).collect();
        vulkan.sort();
        let nvidia = read("/proc/driver/nvidia/version");
        Self {
            distribution: field(&read("/etc/os-release"), "PRETTY_NAME", '=').unwrap_or_else(|| "Linux".into()),
            kernel: read("/proc/sys/kernel/osrelease").trim().into(),
            cpu: field(&read("/proc/cpuinfo"), "model name", ':').unwrap_or_default(),
            memory_mib: field(&read("/proc/meminfo"), "MemTotal", ':').and_then(|v| v.split(' ').next()?.parse::<u64>().ok()).unwrap_or(0)
                / 1024,
            gpus: gpus(),
            nvidia_driver: nvidia
                .split_whitespace()
                .find(|w| w.contains('.') && w.chars().all(|c| c.is_ascii_digit() || c == '.'))
                .map(Into::into),
            vulkan_drivers: vulkan,
            session: match (env("WAYLAND_DISPLAY"), env("DISPLAY")) {
                (Some(_), Some(_)) => "Wayland with X11".into(),
                (Some(_), None) => "Wayland".into(),
                (None, Some(_)) => "X11".into(),
                _ => "none".into(),
            },
            desktop: env("XDG_CURRENT_DESKTOP").unwrap_or_default(),
        }
    }
}
