use crate::config::Config;
use crate::host::{find_program, Host};
use crate::paths::Paths;
use crate::redact::redact;
use crate::runtime::Runtime;
use crate::{desktop, installer, launcher, LAUNCHER_ID};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub kind: String,
    /// The message from the log, already redacted.
    pub detail: String,
}

static RULES: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| {
    [
        ("missing library", r"(Library not loaded: \S.*)"),
        ("missing symbol", r"(Symbol not found: \S+.*)"),
        ("missing method", r"([-+]\[.*unrecognized selector.*)"),
        ("uncaught exception", r"(Terminating app due to uncaught exception.*)"),
        ("no window server", r"(Failed to connect to a window server.*)"),
        ("graphics process failed", r"((?:GPU process (?:exited unexpectedly|isn't usable|launch failed)).*)"),
        ("Darling cannot start", r"(Cannot mount overlay.*|Cannot open mnt namespace file.*|darlingserver (?:exited|was killed).*)"),
        ("crash", r"((?:Segmentation fault|Illegal instruction|Abort trap|Bus error|Trace/BPT trap).*)"),
    ]
    .into_iter()
    .map(|(k, r)| (k, Regex::new(r).unwrap()))
    .collect()
});

pub fn classify(line: &str) -> Option<Finding> {
    RULES
        .iter()
        .find_map(|(kind, re)| re.captures(line).map(|c| Finding { kind: (*kind).into(), detail: c[1].chars().take(400).collect() }))
}

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub name: &'static str,
    pub ok: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub manager: &'static str,
    pub host: Host,
    pub runtime: Option<crate::runtime::Status>,
    pub installed: Option<installer::Receipt>,
    pub last_launch: Option<launcher::Launch>,
    pub checks: Vec<Check>,
}

pub fn report(paths: &Paths, config: &Config) -> Report {
    let host = Host::detect();
    let mut checks = Vec::new();
    let mut check = |name, r: std::result::Result<String, String>| {
        let (ok, detail) = match r {
            Ok(d) => (true, d),
            Err(d) => (false, d),
        };
        checks.push(Check { name, ok, detail: redact(&detail) });
    };
    let runtime = Runtime::find(paths, config).and_then(|r| r.status().map(|s| (r, s)));
    check(
        "Darling",
        match &runtime {
            Ok((r, s)) => Ok(format!("{} ({})", s.version(), r.launcher.display())),
            Err(e) => Err(format!("{e:#}")),
        },
    );
    if let Ok((_, s)) = &runtime {
        check(
            "Container mode",
            match s.mode.selected.as_deref() {
                Some("none") | None => {
                    Err("Darling cannot start a container: it is not setuid and no unprivileged mode is selected".into())
                }
                Some(m) => Ok(m.into()),
            },
        );
        let arch = crate::bundle::host_arch();
        check(
            "System image",
            if s.image.slices.is_empty() {
                // Darling lists the parts of universal builds only.
                Ok("one architecture".into())
            } else if s.image.slices.iter().any(|a| a == arch) {
                Ok(s.image.slices.join(", "))
            } else {
                Err(format!("no {arch} libraries"))
            },
        );
        for w in &s.warnings {
            check("Darling warning", Err(w.clone()));
        }
    }
    check(
        "7-Zip",
        ["7z", "7zz", "7za"].iter().find_map(|n| find_program(n)).map(|p| p.display().to_string()).ok_or("not found; install 7zip".into()),
    );
    check("Display", if host.session == "none" { Err("no Wayland or X11 session".into()) } else { Ok(host.session.clone()) });
    check(
        "Vulkan drivers",
        if host.vulkan_drivers.is_empty() { Err("none installed; Metal needs one".into()) } else { Ok(host.vulkan_drivers.join(", ")) },
    );
    let installed = installer::receipt(paths);
    if installed.is_some() {
        let want = format!("{LAUNCHER_ID}.desktop");
        check(
            "Sign-in links",
            match desktop::link_handler() {
                Some(h) if h == want => Ok("canva:// opens this installation".into()),
                Some(h) => Err(format!("canva:// opens {h}")),
                None => Err("nothing opens canva:// links; run canva-linux repair".into()),
            },
        );
    }
    Report {
        manager: env!("CARGO_PKG_VERSION"),
        host,
        runtime: runtime.ok().map(|(_, s)| s),
        installed,
        last_launch: launcher::last(paths),
        checks,
    }
}

/// The report as JSON, without credentials and with the home directory shortened.
pub fn report_json(paths: &Paths, config: &Config) -> String {
    redact(&serde_json::to_string_pretty(&report(paths, config)).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_failures() {
        for (line, kind) in [
            ("dyld[12]: Library not loaded: /System/Library/Frameworks/X.framework/X", "missing library"),
            ("dyld: Symbol not found: _TickCount", "missing symbol"),
            ("*** -[NSWindow foo:]: unrecognized selector sent to instance 0x1", "missing method"),
            ("[1:2:ERROR:gpu_process_host.cc(1)] GPU process exited unexpectedly: exit_code=5", "graphics process failed"),
        ] {
            assert_eq!(classify(line).unwrap().kind, kind);
        }
        assert_eq!(classify("app ready"), None);
    }
}
