use crate::config::Config;
use crate::host::{find_program, Host};
use crate::paths::Paths;
use crate::redact::redact;
use crate::runtime::Runtime;
use crate::{desktop, graphics, installer, launcher, sandbox, LAUNCHER_ID};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::Path;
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
        ("Darling cannot start", r"(Cannot mount overlay.*|Cannot open mnt namespace file.*|darlingserver (?:exited|was killed).*|darlingserver \d+ is still running.*)"),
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
    check("Web page sandbox", sandbox::describe(paths, runtime.as_ref().ok().map(|(r, _)| r), config));
    check("Graphics", graphics::describe(paths, runtime.as_ref().ok().map(|(r, _)| r), config));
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
        // Two of Darling's warnings are expected: there is no prefix before the installation, and the packaged runtime is
        // root's, for which the launcher sets DARLING_NONROOT.
        let nonroot = std::env::var_os("DARLING_NONROOT").is_some();
        let expected =
            |w: &str| (w.contains("prefix is not writable") && !paths.prefix().exists()) || (w.contains("DARLING_NONROOT=1") && nonroot);
        for w in s.warnings.iter().filter(|w| !expected(w)) {
            check("Darling warning", Err(w.clone()));
        }
    }
    check(
        "7-Zip",
        ["7z", "7zz", "7za"].iter().find_map(|n| find_program(n)).map(|p| p.display().to_string()).ok_or("not found; install 7zip".into()),
    );
    check(
        "xdg-utils",
        match ["xdg-mime", "xdg-open"].iter().find(|n| find_program(n).is_none()) {
            None => Ok("installed".into()),
            Some(n) => Err(format!("{n} not found; sign-in links cannot be set up without it")),
        },
    );
    check("User namespaces", namespaces(|p| std::fs::read_to_string(p).ok(), Path::new(APPARMOR_PROFILE).exists()));
    let portals = std::fs::read_dir("/usr/share/xdg-desktop-portal/portals").map_or(0, |d| d.count());
    check(
        "Desktop portal",
        if portals > 0 { Ok("installed".into()) } else { Err("no portal backend; Canva cannot open the browser to sign in".into()) },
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

const APPARMOR_PROFILE: &str = "/etc/apparmor.d/canva-linux";

/// Whether an ordinary user may make the namespaces that Darling needs when it is not setuid root.
fn namespaces(read: impl Fn(&str) -> Option<String>, profile: bool) -> Result<String, String> {
    let is = |file: &str, value: &str| read(&format!("/proc/sys/{file}")).is_some_and(|v| v.trim() == value);
    if is("kernel/unprivileged_userns_clone", "0") {
        Err("turned off (sysctl kernel.unprivileged_userns_clone=0)".into())
    } else if is("user/max_user_namespaces", "0") {
        Err("turned off (sysctl user.max_user_namespaces=0)".into())
    } else if is("kernel/apparmor_restrict_unprivileged_userns", "1") && !profile {
        Err(format!("AppArmor restricts them and {APPARMOR_PROFILE} is missing"))
    } else {
        Ok("allowed".into())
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
    fn namespace_restrictions_are_named() {
        let with = |file: &'static str, value: &'static str| move |p: &str| p.ends_with(file).then(|| format!("{value}\n"));
        assert!(namespaces(|_| None, false).is_ok());
        assert!(namespaces(with("unprivileged_userns_clone", "0"), true).is_err());
        assert!(namespaces(with("max_user_namespaces", "0"), true).is_err());
        assert!(namespaces(with("apparmor_restrict_unprivileged_userns", "1"), false).is_err());
        assert!(namespaces(with("apparmor_restrict_unprivileged_userns", "1"), true).is_ok());
    }

    #[test]
    fn known_failures() {
        for (line, kind) in [
            ("dyld[12]: Library not loaded: /System/Library/Frameworks/X.framework/X", "missing library"),
            ("dyld: Symbol not found: _TickCount", "missing symbol"),
            ("darlingserver 52 is still running for ~/prefix but its .init.pid is missing", "Darling cannot start"),
            ("*** -[NSWindow foo:]: unrecognized selector sent to instance 0x1", "missing method"),
            ("[1:2:ERROR:gpu_process_host.cc(1)] GPU process exited unexpectedly: exit_code=5", "graphics process failed"),
        ] {
            assert_eq!(classify(line).unwrap().kind, kind);
        }
        assert_eq!(classify("app ready"), None);
    }
}
