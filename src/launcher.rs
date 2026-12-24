//! Starts the application and hands links and files to it.
use crate::config::Config;
use crate::diagnostics::{classify, Finding};
use crate::paths::{private_dir, remove_if_exists, write_atomic, Paths};
use crate::redact::redact;
use crate::runtime::Runtime;
use crate::{deeplink, graphics, installer, prefix, sandbox, CANVA_BUNDLE_ID, CANVA_SCHEME};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const GUEST_EXECUTABLE: &str = "/Applications/Canva.app/Contents/MacOS/Canva";
const GUEST_HOST_ROOT: &str = "/Volumes/SystemRoot";
/// launcher/menus.c, in the runtime
const MENUS: &str = "/usr/lib/darling/libcanva-menus.dylib";
const MAX_LOG: u64 = 8 << 20;
const MAX_LINE: u64 = 64 << 10;
const KEEP_LOGS: usize = 10;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Launch {
    pub started_at: u64,
    pub seconds: Option<u64>,
    /// None while it runs, or when it was killed by a signal.
    pub exit_code: Option<i32>,
    pub running: bool,
    /// The user ended it with `stop` or the button. The exit code is that of a program that was killed.
    #[serde(default)]
    pub stopped: bool,
    pub runtime: String,
    pub log: PathBuf,
    /// The first known reason for a failure found in the log.
    pub finding: Option<Finding>,
}

/// Ends Canva and Darling because the user wants it.
pub fn stop(paths: &Paths, config: &Config) -> Result<()> {
    let runtime = Runtime::find(paths, config)?;
    if last(paths).is_some_and(|l| l.running) {
        write_atomic(&paths.stop_wanted(), b"")?;
    }
    runtime.shutdown()
}

pub fn last(paths: &Paths) -> Option<Launch> {
    serde_json::from_slice(&fs::read(paths.last_launch()).ok()?).ok()
}

/// A bounded log. Every line is redacted before it reaches the disk.
struct Log {
    file: fs::File,
    written: u64,
    finding: Option<Finding>,
    graphics: graphics::Watch,
}

impl Log {
    fn line(&mut self, raw: &[u8]) {
        let line = redact(String::from_utf8_lossy(raw).trim_end());
        self.graphics.line(&line);
        if self.finding.is_none() {
            self.finding = classify(&line);
        }
        if self.written < MAX_LOG {
            self.written += line.len() as u64 + 1;
            let _ = writeln!(self.file, "{line}");
            if self.written >= MAX_LOG {
                let _ = writeln!(self.file, "(log limit reached)");
            }
        }
    }
}

fn copy(stream: impl Read, log: &Mutex<Log>) {
    let mut r = BufReader::new(stream);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match r.by_ref().take(MAX_LINE).read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        // The rest of an overlong line is dropped: cut in two, a credential in it might not be recognised.
        let cut = buf.len() as u64 == MAX_LINE && !buf.ends_with(b"\n");
        if cut {
            loop {
                let (used, end) = match r.fill_buf() {
                    Ok([]) | Err(_) => break,
                    Ok(b) => b.iter().position(|c| *c == b'\n').map_or((b.len(), false), |i| (i + 1, true)),
                };
                r.consume(used);
                if end {
                    break;
                }
            }
            // For the same reason the last word before the cut goes too.
            let keep = buf.iter().rposition(|c| c.is_ascii_whitespace()).unwrap_or(0);
            buf.truncate(keep);
            buf.extend(b" (cut)");
        }
        log.lock().unwrap().line(&buf);
    }
}

fn prune_logs(paths: &Paths) {
    let mut logs: Vec<_> = fs::read_dir(paths.logs()).into_iter().flatten().flatten().map(|e| e.path()).collect();
    logs.sort();
    for old in logs.iter().rev().skip(KEEP_LOGS - 1) {
        let _ = fs::remove_file(old);
    }
}

/// Starts Canva and waits until it ends.
pub fn launch(paths: &Paths, config: &Config, extra: &[String]) -> Result<Launch> {
    ensure!(installer::receipt(paths).is_some() && paths.installed_app().exists(), "Canva is not installed");
    let runtime = Runtime::find(paths, config)?;
    sandbox::require(&runtime, config)?;
    let status = runtime.status()?;
    remove_if_exists(&paths.stop_wanted())?;
    private_dir(&paths.logs())?;
    prune_logs(paths);
    let started_at = prefix::now();
    let log_path = paths.logs().join(format!("canva-{started_at}-{}.log", std::process::id()));
    let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&log_path)?;
    writeln!(file, "Darling {} from {}", status.version(), redact(&runtime.launcher.display().to_string()))?;
    let choice = graphics::choose(paths, &runtime, config);
    if let graphics::Choice::Software(why) = &choice {
        writeln!(file, "Graphics in software: {why}")?;
    }
    let log = Arc::new(Mutex::new(Log { file, written: 0, finding: None, graphics: Default::default() }));

    let mut c = runtime.command();
    runtime.apply_display(&mut c, config.display);
    sandbox::apply(&mut c, config);
    c.arg("shell");
    let mut env = Vec::new();
    if config.collect_missing_symbols {
        env.push("DARLING_DYLD_COLLECT_MISSING=/private/tmp/canva-missing-symbols.tsv".to_owned());
    }
    if runtime.guest_file(MENUS).is_some() {
        env.push(format!("DYLD_INSERT_LIBRARIES={MENUS}"));
    }
    if !env.is_empty() {
        c.arg("/usr/bin/env").args(env);
    }
    c.arg(GUEST_EXECUTABLE).args(config.app_args(&choice)).args(extra);
    let begin = Instant::now();
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().context("starting Darling")?;
    let mut state = Launch {
        started_at,
        seconds: None,
        exit_code: None,
        running: true,
        stopped: false,
        runtime: status.version(),
        log: log_path,
        finding: None,
    };
    write_atomic(&paths.last_launch(), &serde_json::to_vec_pretty(&state)?)?;

    let (out, err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let ended = Arc::new(AtomicBool::new(false));
    let stopper = (choice == graphics::Choice::Gpu).then(|| {
        let (l, r, e) = (log.clone(), runtime.clone(), ended.clone());
        std::thread::spawn(move || stop_if_white(&l, &r, &e))
    });
    let l = log.clone();
    let reader = std::thread::spawn(move || copy(err, &l));
    copy(out, &log);
    let _ = reader.join();
    let exit = child.wait()?;
    ended.store(true, Ordering::Relaxed);
    if stopper.is_some_and(|s| s.join().unwrap_or(false)) {
        graphics::record(paths, &runtime)?;
        // Now in software, because of the record.
        return launch(paths, config, extra);
    }
    state.running = false;
    state.stopped = paths.stop_wanted().exists();
    remove_if_exists(&paths.stop_wanted())?;
    state.exit_code = exit.code();
    state.seconds = Some(begin.elapsed().as_secs());
    let mut log = log.lock().unwrap();
    // What the processes write while they are killed is no reason for anything.
    state.finding = log.finding.take().or_else(|| crash(exit.code())).filter(|_| !state.stopped);
    if choice == graphics::Choice::Gpu && log.graphics.failed() {
        graphics::record(paths, &runtime)?;
        state.finding = Some(Finding {
            kind: "graphics card failed".into(),
            detail: "Canva went on in software, and starts that way until the driver, Canva or this program is updated".into(),
        });
    }
    write_atomic(&paths.last_launch(), &serde_json::to_vec_pretty(&state)?)?;
    Ok(state)
}

/// Ends a Canva whose window can only be white. That shows in the first seconds, before there is any work to lose; later
/// it is left alone.
fn stop_if_white(log: &Mutex<Log>, runtime: &Runtime, ended: &AtomicBool) -> bool {
    let begin = Instant::now();
    while begin.elapsed() < Duration::from_secs(20) && !ended.load(Ordering::Relaxed) {
        if log.lock().unwrap().graphics.white {
            return runtime.shutdown().is_ok();
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

/// `darling shell` reports a program that a signal ended as 128 plus the signal's number.
fn crash(code: Option<i32>) -> Option<Finding> {
    let signal = match code? - 128 {
        4 => "illegal instruction",
        5 => "trap",
        6 => "abort",
        7 | 10 => "bus error",
        11 => "invalid memory access",
        _ => return None,
    };
    Some(Finding { kind: "crash".into(), detail: format!("Canva was ended by a crash ({signal})") })
}

/// Whether the application process exists in the dedicated prefix.
pub fn is_running(paths: &Paths) -> bool {
    processes(paths)
        .any(|(_, args)| args.iter().any(|a| a.strip_suffix(GUEST_EXECUTABLE.as_bytes()).is_some_and(|p| !p.ends_with(b"darling"))))
}

/// The processes of the dedicated prefix with their arguments. Darling runs a guest program as a host process whose
/// command line holds the guest path.
pub(crate) fn processes(paths: &Paths) -> impl Iterator<Item = (u32, Vec<Vec<u8>>)> {
    let prefix = paths.prefix();
    fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(move |e| {
        let pid = e.file_name().to_str()?.parse().ok()?;
        let command = fs::read(e.path().join("cmdline")).ok().filter(|c| c.windows(5).any(|w| w == b"Canva"))?;
        let ours = fs::read(e.path().join("environ")).is_ok_and(|v| {
            v.split(|b| *b == 0).any(|kv| kv.strip_prefix(b"DARLING_PREFIX=").is_some_and(|p| p == prefix.as_os_str().as_bytes()))
        });
        ours.then(|| (pid, command.split(|b| *b == 0).map(<[u8]>::to_vec).collect()))
    })
}

/// The name a host file has inside Darling.
fn guest_path(path: &Path) -> Result<String> {
    let real = path.canonicalize().with_context(|| format!("opening {}", path.display()))?;
    Ok(format!("{GUEST_HOST_ROOT}{}", real.to_str().context("the file name is not UTF-8")?))
}

/// What a desktop environment passes for `%U`: links, file URLs or paths.
pub fn guest_argument(arg: &str) -> Result<String> {
    if let Some(rest) = arg.strip_prefix("file://") {
        let path = rest.strip_prefix("localhost").unwrap_or(rest);
        ensure!(path.starts_with('/'), "only local files can be opened");
        return guest_path(Path::new(std::ffi::OsStr::from_bytes(&percent_decode(path)?)));
    }
    // Anything that looks like one of our links is treated as one, so that no error message repeats it.
    let ours = arg.split_once(':').is_some_and(|(s, _)| s.eq_ignore_ascii_case(CANVA_SCHEME));
    if ours || arg.contains("://") {
        return Ok(deeplink::check(arg)?.to_owned());
    }
    guest_path(Path::new(arg))
}

fn percent_decode(s: &str) -> Result<Vec<u8>> {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        if b[i] == b'%' {
            let h = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()).context("malformed file URL")?;
            ensure!(h != 0, "malformed file URL");
            out.push(h);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    Ok(out)
}

/// Opens links or files in Canva, through the guest's own open(1), so that the application gets the same event as on
/// macOS. The bundle identifier is named so that no other program can receive a sign-in link.
pub fn open(paths: &Paths, config: &Config, args: &[String]) -> Result<()> {
    ensure!(installer::receipt(paths).is_some(), "Canva is not installed");
    let targets = args.iter().map(|a| guest_argument(a)).collect::<Result<Vec<_>>>()?;
    let runtime = Runtime::find(paths, config)?;
    if !is_running(paths) {
        sandbox::require(&runtime, config)?;
    }
    let mut c = runtime.command();
    runtime.apply_display(&mut c, config.display);
    sandbox::apply(&mut c, config);
    // `darling shell` and not `darling open`: builds without our launcher fix take a link for a missing file.
    c.args(["shell", "/usr/bin/open", "-b", CANVA_BUNDLE_ID]).args(&targets);
    if !is_running(paths) {
        c.arg("--args").args(config.app_args(&graphics::choose(paths, &runtime, config)));
    }
    let out = c.output()?;
    ensure!(out.status.success(), "Canva did not accept it: {}", redact(String::from_utf8_lossy(&out.stderr).trim()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_overlong_line_does_not_split_a_credential() {
        let d = tempfile::tempdir().unwrap();
        let file = fs::File::create(d.path().join("log")).unwrap();
        let log = Mutex::new(Log { file, written: 0, finding: None, graphics: Default::default() });
        let limit = MAX_LINE as usize;
        for start in [limit - 9, limit - 6, limit - 3, limit, limit + 5] {
            copy(format!("{} token=S3CRETS3CRET x\nnext\n", "a".repeat(start - 1)).as_bytes(), &log);
        }
        let text = fs::read_to_string(d.path().join("log")).unwrap();
        assert!(!text.contains("S3C") && !text.contains("CRET"));
        assert_eq!(text.lines().filter(|l| *l == "next").count(), 5);
    }

    #[test]
    fn crashes_are_named() {
        assert!(crash(Some(139)).unwrap().detail.contains("memory"));
        assert!([None, Some(0), Some(1), Some(130), Some(143)].into_iter().all(|c| crash(c).is_none()));
    }

    #[test]
    fn arguments() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("a b%é.png");
        fs::write(&f, "").unwrap();
        let real = f.canonicalize().unwrap();
        let want = format!("/Volumes/SystemRoot{}", real.display());
        assert_eq!(guest_argument(f.to_str().unwrap()).unwrap(), want);
        let url = format!("file://{}", real.display()).replace('%', "%25").replace(' ', "%20").replace('é', "%C3%A9");
        assert_eq!(guest_argument(&url).unwrap(), want);
        assert_eq!(guest_argument("canva://sso-request?a=b").unwrap(), "canva://sso-request?a=b");
        for bad in ["https://example.com", "file://server/x", "/does/not/exist", "file:///a%00"] {
            assert!(guest_argument(bad).is_err(), "{bad}");
        }
    }
}
