//! Whether Canva draws with the graphics card: chosen before a start, and measured on the running process.
//!
//! Chromium restarts a graphics process that crashes and goes on in software after the third time, so Canva survives
//! a driver that does not work. What it does not do is remember that: `record` does, and the next start goes straight to
//! software until the driver, Canva, Darling or this program has changed.
use crate::config::{Config, Gpu};
use crate::host::Host;
use crate::paths::{remove_if_exists, write_atomic, Paths};
use crate::runtime::Runtime;
use crate::{installer, launcher, prefix};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// Darling's Metal needs this library to read Chromium's own shaders. Only builds with it, and with the shader fixes in
/// patches/, can use a graphics card.
const COMPILER: &str = "libLLVM.so.18.1";
/// After this many crashes Chromium gives the graphics card up.
const CRASHES: u32 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    Gpu,
    /// With the reason.
    Software(String),
}

/// What a failure was seen with. Any difference is a reason to try again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Setup {
    gpus: Vec<String>,
    driver: Option<String>,
    /// The Vulkan driver manifests and when they were installed, which changes with every driver package.
    vulkan: Vec<(String, i64)>,
    /// The Darling build: its launcher and when that was made.
    darling: (String, i64),
    program: String,
    canva: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Failure {
    at: u64,
    setup: Setup,
}

impl Setup {
    fn now(paths: &Paths, runtime: &Runtime) -> Self {
        let host = Host::detect();
        let vulkan = host.vulkan_manifests().into_iter().filter_map(|f| {
            let changed = fs::metadata(&f).ok()?.mtime();
            Some((f.display().to_string(), changed))
        });
        let launcher = runtime.launcher.canonicalize().unwrap_or_default();
        Self {
            vulkan: vulkan.collect(),
            gpus: host.gpus,
            driver: host.nvidia_driver,
            darling: (launcher.display().to_string(), fs::metadata(&launcher).map_or(0, |m| m.mtime())),
            program: env!("CARGO_PKG_VERSION").into(),
            canva: installer::receipt(paths).map(|r| r.version),
        }
    }
}

/// Whether the kernel offers a graphics card to this user.
fn has_device() -> bool {
    devices("/dev").chain(devices("/dev/dri")).any(|d| is_card(&d) && rustix::fs::access(&d, rustix::fs::Access::READ_OK).is_ok())
}

fn devices(dir: &str) -> impl Iterator<Item = String> {
    fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path().display().to_string())
}

/// The device files through which work reaches a graphics card.
fn is_card(path: &str) -> bool {
    let numbered = |p: &str| path.strip_prefix(p).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    numbered("/dev/nvidia") || numbered("/dev/dri/renderD")
}

/// Whether one of the cards has its Vulkan driver installed. `gpus` ends in "(driver NAME)", the kernel's side of it.
/// Without this check Canva would draw through Vulkan drivers that calculate everything with the processor.
fn has_driver(gpus: &[String], manifests: &[String]) -> bool {
    gpus.iter().filter_map(|g| g.rsplit_once("(driver ")?.1.strip_suffix(')')).any(|kernel| {
        let names: &[&str] = match kernel {
            "nvidia" => &["nvidia"],
            "amdgpu" | "radeon" => &["radeon", "amd"],
            "i915" | "xe" => &["intel"],
            "nouveau" => &["nouveau"],
            // simpledrm, vmwgfx and the like
            _ => return false,
        };
        manifests.iter().any(|m| names.iter().any(|n| m.starts_with(n)))
    })
}

pub fn choose(paths: &Paths, runtime: &Runtime, config: &Config) -> Choice {
    let software = |why: String| Choice::Software(why);
    if config.gpu == Gpu::Software {
        return software("chosen in the settings".into());
    }
    if runtime.host_library(COMPILER).is_none() {
        return software("this Darling build cannot use a graphics card".into());
    }
    if !has_device() {
        return software("there is no graphics card that this user may use".into());
    }
    let host = Host::detect();
    if !has_driver(&host.gpus, &host.vulkan_drivers) {
        return software("the graphics card has no Vulkan driver here".into());
    }
    let failure = fs::read(paths.graphics_failure()).ok().and_then(|f| serde_json::from_slice::<Failure>(&f).ok());
    if failure.is_some_and(|f| f.setup == Setup::now(paths, runtime)) {
        return software(
            "the graphics card failed with this driver. Tried again after an update of the driver or Canva, or with: canva-linux config --gpu auto"
                .into(),
        );
    }
    Choice::Gpu
}

/// Forgets a failure, so that the next start tries the graphics card again.
pub fn forget(paths: &Paths) -> Result<()> {
    remove_if_exists(&paths.graphics_failure())
}

/// Chromium's own switches for the choice.
pub fn switches(choice: &Choice) -> &'static str {
    match choice {
        // ANGLE leaves Metal alone on NVIDIA cards, because the last Macs with one had bad drivers. Here Metal ends in
        // Linux's Vulkan driver. The switch takes back that one workaround and does nothing with other cards.
        Choice::Gpu => "--disable-angle-features=disableMetalOnNvidia",
        Choice::Software(_) => "--disable-gpu",
    }
}

/// Reads in Canva's messages whether the graphics card works.
#[derive(Debug, Default)]
pub struct Watch {
    /// Darling cannot hand pictures from one process to another, because a part of the card's driver is missing. Nothing
    /// crashes then, but the window stays white, so Chromium does not notice it.
    pub white: bool,
    crashes: u32,
    given_up: bool,
}

impl Watch {
    pub fn line(&mut self, line: &str) {
        self.crashes += u32::from(line.contains("GPU process exited unexpectedly") || line.contains("GPU process launch failed"));
        self.white |= line.contains("IOSurface: no DMA-BUF for a GPU API");
        self.given_up |= line.contains("GPU process isn't usable");
    }

    pub fn failed(&self) -> bool {
        self.white || self.given_up || self.crashes >= CRASHES
    }
}

pub(crate) fn record(paths: &Paths, runtime: &Runtime) -> Result<()> {
    let failure = Failure { at: prefix::now(), setup: Setup::now(paths, runtime) };
    write_atomic(&paths.graphics_failure(), &serde_json::to_vec_pretty(&failure)?)
}

/// What the running Canva draws with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum Active {
    NotRunning,
    Software,
    /// The card, or its device file.
    Gpu(String),
}

/// Asks the kernel, not Canva: the graphics process draws with a card only if it was not told to do without, has the
/// card's Vulkan driver loaded and the card's device file open.
pub fn active(paths: &Paths) -> Active {
    let mut state = Active::NotRunning;
    for (pid, args) in launcher::processes(paths) {
        let has = |arg: &[u8]| args.iter().any(|a| a == arg);
        if !has(b"--type=gpu-process") {
            // Without a graphics process nothing uses the card.
            if state == Active::NotRunning && has(b"--type=renderer") {
                state = Active::Software;
            }
            continue;
        }
        let maps = fs::read_to_string(format!("/proc/{pid}/maps")).unwrap_or_default();
        let open: Vec<_> = devices_open(pid).collect();
        return match card_in_use(has(b"--use-gl=disabled"), &maps, &open) {
            Some(device) => Active::Gpu(name(device)),
            None => Active::Software,
        };
    }
    state
}

fn devices_open(pid: u32) -> impl Iterator<Item = String> {
    let links = fs::read_dir(format!("/proc/{pid}/fd")).into_iter().flatten().flatten();
    links.filter_map(|l| Some(fs::read_link(l.path()).ok()?.display().to_string())).filter(|d| is_card(d))
}

fn card_in_use<'a>(disabled: bool, maps: &str, open: &'a [String]) -> Option<&'a str> {
    if disabled {
        return None;
    }
    // libvulkan_lvp and libvulkan_gfxstream are drivers without a card
    let mesa = ["radeon", "intel", "intel_hasvk", "nouveau", "asahi", "freedreno", "panfrost", "powervr_mesa", "virtio"];
    let loaded = |file: &str| maps.lines().any(|l| l.rsplit('/').next().is_some_and(|f| f.starts_with(file)));
    let nvidia = open.iter().find(|d| d.starts_with("/dev/nvidia")).filter(|_| loaded("libnvidia-glvkspirv.so"));
    let other = || open.iter().find(|d| d.starts_with("/dev/dri/")).filter(|_| mesa.iter().any(|m| loaded(&format!("libvulkan_{m}.so"))));
    nvidia.or_else(other).map(String::as_str)
}

fn name(device: &str) -> String {
    if device.starts_with("/dev/nvidia") {
        let cards = fs::read_dir("/proc/driver/nvidia/gpus").into_iter().flatten().flatten();
        let model = cards.filter_map(|c| fs::read_to_string(c.path().join("information")).ok()).find_map(|t| {
            let field = |key: &str| t.lines().find_map(|l| l.strip_prefix(key)).map(|v| v.trim().to_owned());
            (field("Device Minor:")? == device.trim_start_matches("/dev/nvidia")).then(|| field("Model:"))?
        });
        return model.unwrap_or_else(|| format!("NVIDIA ({device})"));
    }
    let node = Path::new("/sys/class/drm").join(device.trim_start_matches("/dev/dri/"));
    crate::host::card(&node).unwrap_or_else(|| device.to_owned())
}

/// One line for people: what Canva uses now, else what the next start will try.
pub fn describe(paths: &Paths, runtime: Option<&Runtime>, config: &Config) -> std::result::Result<String, String> {
    let Some(runtime) = runtime else { return Err("no Darling to draw with".into()) };
    let choice = choose(paths, runtime, config);
    match (active(paths), choice) {
        (Active::Gpu(card), _) => Ok(format!("Canva draws with {card}")),
        (Active::Software, Choice::Gpu) => Err("Canva draws in software now, although it should use the graphics card".into()),
        (Active::Software, Choice::Software(why)) => Ok(format!("Canva draws in software: {why}")),
        (Active::NotRunning, Choice::Gpu) => Ok("the next start tries the graphics card".into()),
        (Active::NotRunning, Choice::Software(why)) => Ok(format!("the next start draws in software: {why}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_graphics_card_counts_only_when_it_is_really_used() {
        let open = |d: &[&str]| d.iter().map(|d| d.to_string()).collect::<Vec<_>>();
        let nvidia = open(&["/dev/dri/renderD128", "/dev/nvidia0"]);
        let driver = "7f r--p 0 0 0 /usr/lib/libnvidia-glvkspirv.so.620.85.02\n7f r--p 0 0 0 /usr/lib/libvulkan_lvp.so";
        assert_eq!(card_in_use(false, driver, &nvidia), Some("/dev/nvidia0"));
        assert_eq!(card_in_use(true, driver, &nvidia), None, "Chromium runs with --use-gl=disabled");
        assert_eq!(card_in_use(false, driver, &[]), None, "no device file is open");
        let render = open(&["/dev/dri/renderD129"]);
        assert_eq!(card_in_use(false, "7f 0 /usr/lib/libvulkan_radeon.so", &render), Some("/dev/dri/renderD129"));
        assert_eq!(card_in_use(false, "7f 0 /usr/lib/libvulkan_lvp.so", &render), None, "lavapipe is software");
        assert!(is_card("/dev/nvidia0") && !is_card("/dev/nvidiactl") && !is_card("/dev/nvidia-modeset") && !is_card("/dev/dri/card1"));
    }

    #[test]
    fn a_card_needs_its_own_vulkan_driver() {
        let list = |l: &[&str]| l.iter().map(|d| d.to_string()).collect::<Vec<_>>();
        let nvidia = list(&["NVIDIA 10DE:2D05 (driver nvidia)"]);
        assert!(has_driver(&nvidia, &list(&["lvp_icd", "nvidia_icd"])));
        assert!(!has_driver(&nvidia, &list(&["intel_icd.x86_64", "lvp_icd", "radeon_icd", "nouveau_icd"])));
        assert!(has_driver(&list(&["AMD 1002:744C (driver amdgpu)"]), &list(&["radeon_icd.x86_64"])));
        assert!(has_driver(&list(&["Intel 8086:46A6 (driver i915)", "NVIDIA 10DE:2D05 (driver nvidia)"]), &list(&["intel_icd"])));
        assert!(!has_driver(&list(&["GPU 1AF4:1050 (driver virtio-pci)"]), &list(&["virtio_icd", "lvp_icd"])));
        assert!(!has_driver(&[], &list(&["lvp_icd"])));
    }

    #[test]
    fn three_crashes_are_a_failure() {
        let crash = "[55:1224/1.2:ERROR:content/browser/gpu/gpu_process_host.cc:1044] GPU process exited unexpectedly: exit_code=133";
        let mut w = Watch::default();
        for _ in 0..2 {
            w.line(crash);
            w.line("GPU process has crashed 1 time(s)");
        }
        assert!(!w.failed());
        w.line(crash);
        assert!(w.failed());
        let mut w = Watch::default();
        w.line("FATAL: GPU process isn't usable. Goodbye.");
        assert!(w.failed() && !w.white);
        let mut w = Watch::default();
        w.line("Canva Helper[405:3e8] IOSurface: no DMA-BUF for a GPU API: surface plane 0 of 1 is 1276x851, format 'BGRA'");
        assert!(w.failed() && w.white);
    }
}
