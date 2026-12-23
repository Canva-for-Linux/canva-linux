//! Runs the real program against test disk images. Darling itself is replaced by tests/fixtures/darling.
mod common;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Env {
    dir: tempfile::TempDir,
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

fn out(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

fn have_7z() -> bool {
    ["7z", "7zz", "7za"].iter().any(|n| canva_linux::host::find_program(n).is_some())
}

impl Env {
    fn new() -> Self {
        assert!(have_7z(), "these tests need 7-Zip");
        let e = Self { dir: tempfile::tempdir().unwrap() };
        for d in ["home", "fake", "bin"] {
            fs::create_dir(e.path(d)).unwrap();
        }
        symlink(fixture("darling"), e.path("bin/darling")).unwrap();
        e
    }
    fn path(&self, p: &str) -> PathBuf {
        self.dir.path().join(p)
    }
    fn data(&self, p: &str) -> PathBuf {
        self.path("home/.local/share/canva-linux").join(p)
    }
    fn app(&self) -> PathBuf {
        self.data("prefix/Applications/Canva.app")
    }
    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_canva-linux"));
        c.args(args)
            .env_clear()
            .env("HOME", self.path("home"))
            .env("FAKE_DIR", self.path("fake"))
            .env("PATH", format!("{}:{}", self.path("bin").display(), std::env::var("PATH").unwrap()));
        c
    }
    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }
    fn ok(&self, args: &[&str]) -> String {
        let o = self.run(args);
        assert!(o.status.success(), "{args:?}: {}", out(&o));
        out(&o)
    }
    fn fails(&self, args: &[&str], why: &str) {
        let o = self.run(args);
        assert!(!o.status.success(), "{args:?} succeeded");
        assert!(out(&o).contains(why), "{args:?}: {}", out(&o));
    }
    fn install(&self, name: &str) {
        self.ok(&["install", "--allow-unverified-signer", "--dmg", fixture(name).to_str().unwrap()]);
    }
    fn installed_data(&self) -> String {
        fs::read_to_string(self.app().join("Contents/Resources/data.txt")).unwrap()
    }
    fn guest_args(&self) -> Vec<String> {
        fs::read_to_string(self.path("fake/args")).unwrap().lines().map(Into::into).collect()
    }
}

fn mode(p: &Path) -> u32 {
    fs::metadata(p).unwrap().permissions().mode() & 0o777
}

#[test]
fn install_creates_a_private_prefix_and_menu_entry() {
    let e = Env::new();
    fs::create_dir(e.path("home/.darling")).unwrap();
    fs::write(e.path("home/.darling/mine"), "keep").unwrap();
    e.install("v1.dmg");
    assert_eq!(e.installed_data(), "test data of version 1.0.0");
    assert_eq!(mode(&e.app().join("Contents/MacOS/Canva")), 0o755);
    assert_eq!(mode(&e.data("prefix")), 0o700);
    assert_eq!(fs::read_link(e.app().join("Contents/Resources/link.txt")).unwrap(), Path::new("data.txt"));
    let entry = fs::read_to_string(e.path("home/.local/share/applications/io.github.canva_for_linux.Canva.desktop")).unwrap();
    assert!(entry.contains("x-scheme-handler/canva;image/png;"), "{entry}");
    assert!(!e.data("staging").exists() && !e.data("transaction.json").exists());
    // the user's own Darling prefix is not touched
    assert_eq!(fs::read_to_string(e.path("home/.darling/mine")).unwrap(), "keep");
}

#[test]
fn unsuitable_images_are_refused_and_leave_nothing() {
    let e = Env::new();
    let dir = e.path("images");
    fs::create_dir(&dir).unwrap();
    let good = fs::read(fixture("v1.dmg")).unwrap();
    let make = |n: &str, d: &[u8]| {
        let p = dir.join(n);
        fs::write(&p, d).unwrap();
        p
    };
    let mut flipped = good.clone();
    flipped[2000] ^= 1;
    let foreign = if cfg!(target_arch = "x86_64") { Some((fixture("arm-only.dmg"), "it has no x86_64 code")) } else { None };
    for (dmg, why) in [
        (make("text.dmg", b"not an image"), "not a macOS disk image"),
        (make("empty.dmg", b""), "not a macOS disk image"),
        (make("truncated.dmg", &good[..good.len() - 100]), "not a macOS disk image"),
        (make("flipped.dmg", &flipped), "its checksum is wrong"),
        (dir.join("absent.dmg"), "No such file"),
        (fixture("tampered.dmg"), "does not match its hash"),
        (fixture("other-app.dmg"), "not Canva"),
        (fixture("escaping-link.dmg"), "unpacking the disk image failed"),
    ]
    .into_iter()
    .chain(foreign)
    {
        e.fails(&["install", "--allow-unverified-signer", "--dmg", dmg.to_str().unwrap()], why);
        assert!(!e.app().exists() && !e.data("install.json").exists() && !e.data("staging").exists(), "{}", dmg.display());
    }
}

#[test]
fn a_bad_update_keeps_the_installed_version() {
    let e = Env::new();
    e.install("v1.dmg");
    e.fails(&["install", "--allow-unverified-signer", "--dmg", fixture("tampered.dmg").to_str().unwrap()], "does not match its hash");
    assert_eq!(e.installed_data(), "test data of version 1.0.0");
    e.ok(&["repair"]);
}

#[test]
fn update_and_rollback() {
    let e = Env::new();
    e.install("v1.dmg");
    fs::write(e.data("prefix/Users/me/session"), "signed in").unwrap();
    e.install("v2.dmg");
    assert_eq!(e.installed_data(), "test data of version 2.0.0");
    e.ok(&["rollback"]);
    assert_eq!(e.installed_data(), "test data of version 1.0.0");
    e.ok(&["rollback"]);
    assert_eq!(e.installed_data(), "test data of version 2.0.0");
    assert_eq!(fs::read_to_string(e.data("prefix/Users/me/session")).unwrap(), "signed in");
    e.install("v2.dmg");
    assert_eq!(fs::read_dir(e.data("versions")).unwrap().count(), 1, "only one earlier version is kept");
}

#[test]
fn an_interrupted_installation_is_undone() {
    let e = Env::new();
    e.install("v1.dmg");
    // The state after the old version was moved away and before the new one arrived.
    let receipt: serde_json::Value = serde_json::from_slice(&fs::read(e.data("install.json")).unwrap()).unwrap();
    let kept = e.data("versions/1.0.0-interrupted");
    fs::rename(e.app(), &kept).unwrap();
    let mut new = receipt.clone();
    new["version"] = "2.0.0".into();
    fs::write(e.data("transaction.json"), serde_json::json!({"kept": kept, "receipt": new}).to_string()).unwrap();
    fs::create_dir(e.data("staging")).unwrap();
    e.ok(&["repair"]);
    assert_eq!(e.installed_data(), "test data of version 1.0.0");
    assert!(!e.data("transaction.json").exists() && !e.data("staging").exists());
}

#[test]
fn repair_notices_changed_files() {
    let e = Env::new();
    e.install("v1.dmg");
    fs::write(e.app().join("Contents/Resources/data.txt"), "changed").unwrap();
    e.fails(&["repair"], "Install Canva again");
    e.install("v1.dmg");
    fs::write(e.app().join("Contents/Resources/extra"), "x").unwrap();
    e.fails(&["repair"], "unknown files");
    e.install("v1.dmg");
    let exe = e.app().join("Contents/MacOS/Canva");
    let mut d = fs::read(&exe).unwrap();
    d[4096 + 5000] ^= 1;
    fs::write(&exe, d).unwrap();
    e.fails(&["repair"], "does not match its hash");
}

#[test]
fn nothing_changes_while_the_container_runs() {
    let e = Env::new();
    e.install("v1.dmg");
    fs::write(e.path("fake/running"), "").unwrap();
    let v2 = fixture("v2.dmg");
    for args in [
        vec!["install", "--allow-unverified-signer", "--dmg", v2.to_str().unwrap()],
        vec!["rollback"],
        vec!["uninstall"],
        vec!["prefix", "backup"],
    ] {
        e.fails(&args, "is running");
    }
    e.ok(&["stop"]);
    e.ok(&["install", "--allow-unverified-signer", "--dmg", v2.to_str().unwrap()]);
}

#[test]
fn a_prefix_whose_applications_directory_is_a_link_is_refused() {
    let e = Env::new();
    e.install("v1.dmg");
    e.ok(&["uninstall"]);
    let victim = e.path("victim");
    fs::create_dir(&victim).unwrap();
    fs::remove_dir(e.data("prefix/Applications")).unwrap();
    symlink(&victim, e.data("prefix/Applications")).unwrap();
    e.fails(&["install", "--allow-unverified-signer", "--dmg", fixture("v1.dmg").to_str().unwrap()], "is not a directory");
    assert_eq!(fs::read_dir(&victim).unwrap().count(), 0);
}

#[test]
fn uninstall_keeps_the_session_unless_asked() {
    let e = Env::new();
    e.install("v1.dmg");
    fs::write(e.data("prefix/Users/me/session"), "x").unwrap();
    e.ok(&["uninstall"]);
    assert!(!e.app().exists() && e.data("prefix/Users/me/session").exists());
    assert!(!e.path("home/.local/share/applications/io.github.canva_for_linux.Canva.desktop").exists());
    e.install("v1.dmg");
    e.ok(&["uninstall", "--user-data"]);
    assert!(!e.data("prefix").exists());
}

#[test]
fn backup_and_restore() {
    let e = Env::new();
    e.install("v1.dmg");
    let session = e.data("prefix/Users/me/session");
    fs::write(&session, "first").unwrap();
    let archive = e.ok(&["prefix", "backup"]).trim().to_owned();
    assert_eq!(mode(Path::new(&archive)), 0o600);
    fs::write(&session, "second").unwrap();
    // more often than once a second
    for _ in 0..3 {
        e.ok(&["prefix", "restore", &archive]);
    }
    assert_eq!(fs::read_to_string(&session).unwrap(), "first");
    assert_eq!(mode(&e.data("prefix")), 0o700);
    e.ok(&["repair"]);
    // Wherever it is damaged, also in its checksum at the end, it is refused and changes nothing.
    let good = fs::read(&archive).unwrap();
    for at in (0..good.len()).step_by(good.len() / 40).chain([good.len() - 1]) {
        let mut d = good.clone();
        d[at] ^= 0xff;
        fs::write(&archive, d).unwrap();
        e.fails(&["prefix", "restore", &archive], "");
        assert_eq!(fs::read_to_string(&session).unwrap(), "first", "{at}");
    }
    fs::write(&archive, &good[..good.len() - 4]).unwrap();
    e.fails(&["prefix", "restore", &archive], "damaged");
}

fn runtime_archive(e: &Env, commit: &str) -> PathBuf {
    let p = e.path(&format!("{commit}.tar.gz"));
    let mut t = tar::Builder::new(flate2::write::GzEncoder::new(fs::File::create(&p).unwrap(), Default::default()));
    let script = format!("#!/bin/sh\nFAKE_COMMIT={commit} exec {} \"$@\"\n", fixture("darling").display());
    let mut h = tar::Header::new_gnu();
    h.set_size(script.len() as u64);
    h.set_mode(0o755);
    t.append_data(&mut h, "darling-build/bin/darling", script.as_bytes()).unwrap();
    t.into_inner().unwrap().finish().unwrap();
    p
}

#[test]
fn runtimes_can_be_added_switched_and_rolled_back() {
    let e = Env::new();
    let commit = || e.ok(&["diagnose"]).lines().find(|l| l.contains("Darling:")).unwrap().to_owned();
    e.ok(&["runtime", "add", runtime_archive(&e, "aaa").to_str().unwrap(), "--name", "a"]);
    e.ok(&["runtime", "add", runtime_archive(&e, "bbb").to_str().unwrap(), "--name", "b"]);
    assert!(commit().contains("fake @ bbb"));
    e.ok(&["runtime", "rollback"]);
    assert!(commit().contains("fake @ aaa"));
    e.fails(&["runtime", "remove", "a"], "is in use");
    e.ok(&["runtime", "remove", "b"]);
    e.fails(&["runtime", "add", fixture("v1.dmg").to_str().unwrap(), "--name", "c"], "");
    e.fails(&["runtime", "use", "../../x"], "no such runtime");
    assert_eq!(e.ok(&["runtime", "list"]).trim(), "* a");
}

#[test]
fn launch_redacts_the_log_and_reports_the_first_failure() {
    let e = Env::new();
    e.install("v1.dmg");
    fs::write(
        e.path("fake/output"),
        "Cookie: CAZ=S3CRET\nnavigated to https://www.canva.com/login?token=S3CRET\ndyld: Symbol not found: _Example\n",
    )
    .unwrap();
    fs::write(e.path("fake/exit"), "7").unwrap();
    e.ok(&["config", "--display", "x11", "--gpu", "software"]);
    let o = e.run(&["run"]);
    assert!(!o.status.success());
    assert!(out(&o).contains("missing symbol: Symbol not found: _Example"), "{}", out(&o));
    assert_eq!(e.guest_args(), ["/Applications/Canva.app/Contents/MacOS/Canva", "--disable-gpu"]);
    assert!(fs::read_to_string(e.path("fake/env")).unwrap().contains("DARLING_APPKIT_BACKEND=x11\n"));
    // the stand-in is not setuid
    assert!(fs::read_to_string(e.path("fake/env")).unwrap().contains("DARLING_ROOTLESS=1\n"));
    let logs = e.path("home/.local/state/canva-linux/logs");
    let log = fs::read_dir(&logs).unwrap().next().unwrap().unwrap().path();
    let text = fs::read_to_string(&log).unwrap();
    assert!(text.contains("Symbol not found") && !text.contains("S3CRET"), "{text}");
    assert_eq!((mode(&log), mode(&logs)), (0o600, 0o700));
    let report = e.ok(&["diagnose", "--json"]);
    assert!(report.contains("missing symbol") && !report.contains("S3CRET") && !report.contains(e.path("home").to_str().unwrap()));
}

/// The return leg of the browser sign-in. MOCKED: identity provider, browser and Darling. What is tested is that the
/// link a provider redirects to reaches the guest's open(1) byte for byte, and that nothing records it.
#[test]
fn mocked_browser_sign_in_returns_its_link() {
    let e = Env::new();
    e.install("v1.dmg");
    let links = [
        "canva://url/login/transfer?code=S3CRET%2Fx&state=a+b'$(id)&n=1;2",
        "canva://oauth?error=access_denied",
        "canva://external-app-config?token=S3CRET#frag",
    ];
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = server.local_addr().unwrap();
    let provider = std::thread::spawn(move || {
        for link in links {
            let (mut s, _) = server.accept().unwrap();
            let mut b = [0; 1024];
            let _ = s.read(&mut b).unwrap();
            write!(s, "HTTP/1.1 302 Found\r\nLocation: {link}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        }
    });
    for link in links {
        let mut s = std::net::TcpStream::connect(addr).unwrap();
        write!(s, "GET /authorize HTTP/1.1\r\nHost: idp.test\r\n\r\n").unwrap();
        let mut answer = String::new();
        s.read_to_string(&mut answer).unwrap();
        let location = answer.lines().find_map(|l| l.strip_prefix("Location: ")).unwrap();
        // what the desktop runs for the registered handler
        let shown = e.ok(&["run", location]);
        assert_eq!(e.guest_args()[..4], ["/usr/bin/open", "-b", "com.canva.CanvaDesktop", link]);
        assert!(!shown.contains("S3CRET"));
    }
    provider.join().unwrap();
    fs::remove_dir_all(e.path("fake")).unwrap();
    let mut stack = vec![e.path("home")];
    while let Some(d) = stack.pop() {
        for f in fs::read_dir(d).unwrap().flatten() {
            if f.file_type().unwrap().is_dir() {
                stack.push(f.path());
            } else if f.file_type().unwrap().is_file() {
                assert!(!String::from_utf8_lossy(&fs::read(f.path()).unwrap()).contains("S3CRET"), "{}", f.path().display());
            }
        }
    }
}

#[test]
fn links_for_other_programs_are_refused_without_echoing_them() {
    let e = Env::new();
    e.install("v1.dmg");
    for l in ["https://example.com/?t=S3CRET", "canva://x\nS3CRET", "javascript://S3CRET", "canva:S3CRET"] {
        let o = e.run(&["run", l]);
        assert!(!o.status.success());
        assert!(!out(&o).contains("S3CRET"), "{}", out(&o));
        assert!(!e.path("fake/args").exists());
    }
}

/// Serves `files` with byte ranges, and stops halfway through the body as often as `cuts` says.
fn serve(files: Vec<(&'static str, Vec<u8>)>, mut cuts: usize) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let mut req = Vec::new();
            let mut b = [0; 1];
            while !req.ends_with(b"\r\n\r\n") && s.read(&mut b).unwrap_or(0) == 1 {
                req.push(b[0]);
            }
            let req = String::from_utf8(req).unwrap().to_lowercase();
            log.lock().unwrap().push(req.clone());
            let path = req.split(' ').nth(1).unwrap_or("").to_owned();
            let Some((_, body)) = files.iter().find(|(n, _)| *n == path) else {
                let _ = write!(s, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                continue;
            };
            let from: usize = req.split("range: bytes=").nth(1).and_then(|r| r.split('-').next()?.parse().ok()).unwrap_or(0);
            let part = &body[from..];
            let status = if from > 0 { "206 Partial Content" } else { "200 OK" };
            let range = if from > 0 { format!("Content-Range: bytes {from}-{}/{}\r\n", body.len() - 1, body.len()) } else { String::new() };
            let _ = write!(s, "HTTP/1.1 {status}\r\n{range}Content-Length: {}\r\nConnection: close\r\n\r\n", part.len());
            let cut = cuts > 0 && path.ends_with(".dmg");
            if cut {
                cuts -= 1;
            }
            let _ = s.write_all(if cut { &part[..part.len() / 2] } else { part });
        }
    });
    (base, seen)
}

fn release(version: &str, image: &[u8], sum_of: &[u8]) -> Vec<u8> {
    use base64::Engine;
    use sha2::Digest;
    let sum = base64::engine::general_purpose::STANDARD.encode(sha2::Sha512::digest(sum_of));
    format!(
        "version: {version}\nfiles:\n  - url: x.zip\n    sha512: x\n    size: 1\n  - url: c.dmg\n    sha512: {sum}\n    size: {}\n",
        image.len()
    )
    .into_bytes()
}

/// MOCKED: a local server stands in for Canva's release server.
#[test]
fn mocked_download_resumes_verifies_and_updates() {
    use canva_linux::{config::Config, feed::Feed, installer, paths::Paths};
    let e = Env::new();
    let h = e.path("home");
    let paths = Paths { config: h.join("c"), data: h.join("d"), state: h.join("s"), xdg_data: h.join("x") };
    // The stand-in for Darling gets its directory from a wrapper, because this test runs in-process.
    let wrapper = e.path("bin/wrapped");
    fs::write(&wrapper, format!("#!/bin/sh\nFAKE_DIR={} exec {} \"$@\"\n", e.path("fake").display(), fixture("darling").display()))
        .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    let config = Config { darling: Some(wrapper), ..Default::default() };
    let quiet = |_: &str| {};
    let (v1, v2) = (fs::read(fixture("v1.dmg")).unwrap(), fs::read(fixture("v2.dmg")).unwrap());

    // a server that breaks every connection: given up, and continued by the next attempt
    let (base, _) = serve(vec![("/latest-mac.yml", release("1.0.0", &v1, &v1))], 0);
    assert!(Feed::new(&base, false).install_latest(&paths, &config, &quiet).is_err());
    assert!(installer::receipt(&paths).is_none());

    // interrupted three times, and continued with range requests by itself
    let (base, seen) = serve(vec![("/latest-mac.yml", release("1.0.0", &v1, &v1)), ("/c.dmg", v1.clone())], 3);
    let feed = Feed::new(&base, false);
    assert_eq!(feed.install_latest(&paths, &config, &quiet).unwrap().unwrap().version, "1.0.0");
    assert!(seen.lock().unwrap().iter().any(|r| r.contains(&format!("range: bytes={}-", v1.len() / 2))));
    assert!(!paths.downloads().exists());
    assert!(feed.install_latest(&paths, &config, &quiet).unwrap().is_none(), "already current");

    // a file that is not the published one is deleted and changes nothing
    let (base, _) = serve(vec![("/latest-mac.yml", release("2.0.0", &v2, b"other")), ("/c.dmg", v2.clone())], 0);
    let err = Feed::new(&base, false).install_latest(&paths, &config, &quiet).unwrap_err();
    assert!(format!("{err:#}").contains("does not match the checksum"), "{err:#}");
    assert_eq!(fs::read_dir(paths.downloads()).unwrap().count(), 0);
    assert_eq!(installer::receipt(&paths).unwrap().version, "1.0.0");

    let (base, _) = serve(vec![("/latest-mac.yml", release("2.0.0", &v2, &v2)), ("/c.dmg", v2.clone())], 0);
    assert_eq!(Feed::new(&base, false).install_latest(&paths, &config, &quiet).unwrap().unwrap().version, "2.0.0");
    // never back to an older version
    let (base, _) = serve(vec![("/latest-mac.yml", release("1.0.0", &v1, &v1)), ("/c.dmg", v1)], 0);
    assert!(Feed::new(&base, false).install_latest(&paths, &config, &quiet).unwrap().is_none());
    // and never over plain HTTP outside tests
    assert!(Feed::new(&base, true).latest().is_err());
}

#[test]
fn an_image_that_canva_did_not_sign_is_refused_unless_the_user_vouches_for_it() {
    let e = Env::new();
    let v1 = fixture("v1.dmg");
    e.fails(&["install", "--dmg", v1.to_str().unwrap()], "not proven to come from Canva");
    assert!(!e.app().exists());
    assert_eq!(e.run(&["inspect", v1.to_str().unwrap()]).status.code(), Some(2));
    e.install("v1.dmg");
    assert!(e.app().exists());
}

#[test]
fn an_interrupted_reinstallation_leaves_no_unrecorded_version() {
    let e = Env::new();
    e.install("v1.dmg");
    // The application was gone, the new one had arrived, and the receipt was not yet written.
    let mut new: serde_json::Value = serde_json::from_slice(&fs::read(e.data("install.json")).unwrap()).unwrap();
    new["version"] = "2.0.0".into();
    fs::write(e.data("transaction.json"), serde_json::json!({"kept": null, "receipt": new}).to_string()).unwrap();
    e.fails(&["repair"], "");
    assert!(!e.app().exists() && !e.data("transaction.json").exists());
    e.install("v2.dmg");
    assert_eq!(e.installed_data(), "test data of version 2.0.0");
}

#[test]
fn uninstalling_leaves_no_download_and_names_remaining_copies_of_the_session() {
    let e = Env::new();
    e.install("v1.dmg");
    let archive = e.ok(&["prefix", "backup"]).trim().to_owned();
    e.ok(&["prefix", "restore", &archive]);
    fs::create_dir(e.data("downloads")).unwrap();
    fs::write(e.data("downloads/c.dmg.part"), "x").unwrap();
    let said = e.ok(&["uninstall", "--user-data"]);
    assert!(said.contains(&archive) && said.contains("prefix-replaced-"), "{said}");
    assert!(!e.data("downloads").exists() && !e.data("prefix").exists());
}

/// Needs the real image, which is not in the repository: CANVA_DMG=... cargo test -- --ignored
#[test]
#[ignore]
fn the_real_image_is_proven_to_come_from_canva() {
    let e = Env::new();
    let o = e.ok(&["inspect", &std::env::var("CANVA_DMG").expect("CANVA_DMG")]);
    assert!(o.contains("team 5HD2ARTBFS, proven"), "{o}");
}
