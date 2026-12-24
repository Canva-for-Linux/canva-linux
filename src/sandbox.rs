//! Whether Canva's web pages are confined: checked before a start, and measured on the running processes.
//!
//! `launcher/canva-sandbox.c` does the confining, in the place of Darling's program loader. Nothing here is taken on
//! trust: the check runs that program and has it try to break out, and the state of a running Canva is what the kernel
//! says about its processes.
use crate::config::{Config, Sandbox};
use crate::launcher;
use crate::paths::Paths;
use crate::runtime::Runtime;
use anyhow::{bail, ensure, Context, Result};
use serde::Serialize;
use std::process::{Command, Stdio};

/// A text that only a darlingserver with our policy for confined processes contains.
const SERVER_POLICY: &[u8] = b"Unmanaged call from a confined process";

/// What the kernel reports about the renderer processes of a running Canva.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Running {
    pub renderers: usize,
    /// With a system call filter, no_new_privs and without capabilities.
    pub confined: usize,
}

/// Has the runtime's loader confine itself and try to leave. The answer names the mechanisms in force.
pub fn check(runtime: &Runtime) -> Result<String> {
    let missing = "this Darling build cannot confine web pages; use the one that comes with this version of Canva for Linux";
    runtime.host_file("mldr.real").context(missing)?;
    let loader = runtime.host_file("mldr").context(missing)?;
    let server = runtime.server_program().context(missing)?;
    let server = std::fs::read(&server).with_context(|| format!("reading {}", server.display()))?;
    ensure!(memchr(&server, SERVER_POLICY), "{missing}");
    let out =
        Command::new(loader).arg("--canva-sandbox-check").env_clear().stdin(Stdio::null()).output().context("checking the sandbox")?;
    let text = |b: &[u8]| String::from_utf8_lossy(b).trim().replace('\n', "; ");
    if !out.status.success() {
        bail!("{}", [text(&out.stdout), text(&out.stderr)].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("; "));
    }
    text(&out.stdout).strip_prefix("enforced: ").map(str::to_owned).context("the sandbox check gave no answer")
}

fn memchr(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// Fails unless web pages will be confined or the user turned that off.
pub fn require(runtime: &Runtime, config: &Config) -> Result<()> {
    if config.sandbox == Sandbox::Off {
        return Ok(());
    }
    check(runtime).map(drop).context(
        "Canva was not started, because its web pages could not be confined. If you accept that a harmful page \
         could then reach your files, turn this off with: canva-linux config --sandbox off",
    )
}

pub(crate) fn apply(c: &mut Command, config: &Config) {
    if config.sandbox == Sandbox::Off {
        c.env("CANVA_SANDBOX", "off");
    }
}

pub fn running(paths: &Paths) -> Running {
    let mut r = Running::default();
    for (pid, args) in launcher::processes(paths) {
        if !args.iter().any(|a| a == b"--type=renderer") {
            continue;
        }
        let Ok(status) = std::fs::read_to_string(format!("/proc/{pid}/status")) else { continue };
        r.renderers += 1;
        r.confined += usize::from(is_confined(&status));
    }
    r
}

fn is_confined(status: &str) -> bool {
    let field = |name: &str| status.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix(':')).map(str::trim);
    field("Seccomp") == Some("2")
        && field("NoNewPrivs") == Some("1")
        && field("CapEff").is_some_and(|c| !c.is_empty() && c.bytes().all(|b| b == b'0'))
}

/// One line for people: the setting, what the check found and what runs now.
pub fn describe(paths: &Paths, runtime: Option<&Runtime>, config: &Config) -> std::result::Result<String, String> {
    let now = running(paths);
    let mut text = match (config.sandbox, runtime.map(check)) {
        (Sandbox::Off, _) => return Err("turned off in the settings: web pages have all your rights".into()),
        (_, None) => return Err("no Darling to check".into()),
        (_, Some(Err(e))) => return Err(format!("{e:#}")),
        (_, Some(Ok(t))) => t,
    };
    if now.renderers > 0 {
        text += &format!("; {} of {} running web processes confined", now.confined, now.renderers);
        if now.confined < now.renderers {
            return Err(text + ". Restart Canva");
        }
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_process_with_every_restriction_counts() {
        let good = "Name:\tmldr\nCapEff:\t0000000000000000\nNoNewPrivs:\t1\nSeccomp:\t2\nSeccomp_filters:\t1\n";
        assert!(is_confined(good));
        for (from, to) in [("Seccomp:\t2", "Seccomp:\t0"), ("NoNewPrivs:\t1", "NoNewPrivs:\t0"), ("0000\n", "0001\n"), ("CapEff", "X")] {
            assert!(!is_confined(&good.replacen(from, to, 1)), "{from}");
        }
    }
}
