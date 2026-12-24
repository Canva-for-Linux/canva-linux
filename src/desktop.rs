//! Menu entry, icons, link handler and file types for the installed application.
use crate::bundle::Bundle;
use crate::paths::{remove_if_exists, Paths};
use crate::PACKAGED;
use crate::{icns, CANVA_SCHEME, LAUNCHER_ID};
use anyhow::{Context, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Types the application declares, as MIME types. Only offered, never made the default.
const TYPES: [(&str, &str); 17] = [
    ("avi", "video/x-msvideo"),
    ("gif", "image/gif"),
    ("heic", "image/heic"),
    ("jpeg", "image/jpeg"),
    ("jpg", "image/jpeg"),
    ("mkv", "video/x-matroska"),
    ("mov", "video/quicktime"),
    ("mp4", "video/mp4"),
    ("mpeg", "video/mpeg"),
    ("png", "image/png"),
    ("svg", "image/svg+xml"),
    ("webm", "video/webm"),
    ("webp", "image/webp"),
    ("pdf", "application/pdf"),
    ("docx", "application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
    ("pptx", "application/vnd.openxmlformats-officedocument.presentationml.presentation"),
    ("xlsx", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
];

fn entry_path(paths: &Paths) -> PathBuf {
    paths.xdg_data.join("applications").join(format!("{LAUNCHER_ID}.desktop"))
}

/// Quotes a program path for the Exec key, as the Desktop Entry Specification requires.
fn exec_quote(path: &str) -> String {
    // Some versions of xdg-open do not take the quotes off, so there are none without need.
    if path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b)) {
        return path.into();
    }
    let mut s = String::from("\"");
    for c in path.chars() {
        match c {
            // a backslash is read twice: once as a string value, once inside the quotes
            '\\' => s.push_str("\\\\\\\\"),
            '"' | '`' | '$' => {
                s.push_str("\\\\");
                s.push(c);
            }
            '%' => s.push_str("%%"),
            c => s.push(c),
        }
    }
    s + "\""
}

fn entry(program: &str, extensions: &[String]) -> String {
    let mut types = vec![format!("x-scheme-handler/{CANVA_SCHEME}")];
    for (_, mime) in TYPES.iter().filter(|(e, _)| extensions.iter().any(|x| x == e)) {
        if !types.iter().any(|t| t == mime) {
            types.push(mime.to_string());
        }
    }
    format!(
        "[Desktop Entry]\nType=Application\nVersion=1.5\nName=Canva\nComment=macOS application running through Darling (unofficial setup)\n\
         Exec={} run %U\nIcon={LAUNCHER_ID}\nTerminal=false\nCategories=Graphics;\nStartupNotify=false\nStartupWMClass=Canva\nMimeType={};\n",
        exec_quote(program),
        types.join(";")
    )
}

fn quiet(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(crate::host::find_program(program)?).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// Tells a user who started Canva from the menu, and so sees no terminal, that it failed.
pub fn notify_failure(text: &str) {
    notify(LAUNCHER_ID, "Canva did not start or ended", text);
}

/// Does not wait: without a notification service in the session notify-send never returns.
pub fn notify(icon: &str, title: &str, text: &str) {
    let Some(program) = crate::host::find_program("notify-send") else { return };
    let _ = Command::new(program)
        .args(["--app-name=Canva for Linux", &format!("--icon={icon}"), "--", title, text])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// The program to name in the menu entry: the packaged one when this is it, so that it survives an update.
fn program() -> Result<PathBuf> {
    let launcher = std::env::var_os("CANVA_LINUX_LAUNCHER").map(PathBuf::from).filter(|p| p.is_absolute() && p.is_file());
    let me = launcher.map_or_else(std::env::current_exe, Ok)?;
    // In a package the launcher is called canva-linux, and starts this program. Without it Canva would close at once on
    // some compositors.
    Ok(if PACKAGED.iter().any(|p| me == Path::new(p)) { "canva-linux".into() } else { me })
}

pub fn install(paths: &Paths) -> Result<()> {
    let app = paths.installed_app();
    let bundle = Bundle::read(&app)?;
    // The icon is taken from the user's own copy; this program ships none of Canva's artwork.
    let icon = plist::Value::from_file(app.join("Contents/Info.plist"))
        .ok()
        .and_then(|v| v.as_dictionary()?.get("CFBundleIconFile")?.as_string().map(str::to_owned))
        .filter(|n| !n.contains('/'));
    if let Some(data) = icon.and_then(|n| fs::read(app.join("Contents/Resources").join(n)).ok()) {
        for (size, png) in icns::pngs(&data) {
            let dir = paths.xdg_data.join(format!("icons/hicolor/{size}x{size}/apps"));
            fs::create_dir_all(&dir)?;
            fs::write(dir.join(format!("{LAUNCHER_ID}.png")), png)?;
        }
    }
    let file = entry_path(paths);
    fs::create_dir_all(file.parent().unwrap())?;
    fs::write(&file, entry(program()?.to_str().context("program path is not UTF-8")?, &bundle.document_extensions))?;
    refresh(paths);
    // Sign-in links have to reach this installation. Another handler, such as a second Canva setup, is left alone.
    let scheme = format!("x-scheme-handler/{CANVA_SCHEME}");
    let current = quiet("xdg-mime", &["query", "default", &scheme]).unwrap_or_default();
    if current.is_empty() {
        quiet("xdg-mime", &["default", &format!("{LAUNCHER_ID}.desktop"), &scheme]);
    }
    Ok(())
}

/// The icon that `install` took from the installed application.
pub fn icon(paths: &Paths) -> Option<PathBuf> {
    [512, 256, 1024, 128].iter().map(|s| paths.xdg_data.join(format!("icons/hicolor/{s}x{s}/apps/{LAUNCHER_ID}.png"))).find(|p| p.is_file())
}

/// Desktop file that receives canva:// links now, if one does.
pub fn link_handler() -> Option<String> {
    quiet("xdg-mime", &["query", "default", &format!("x-scheme-handler/{CANVA_SCHEME}")]).filter(|s| !s.is_empty())
}

fn refresh(paths: &Paths) {
    if let Some(d) = paths.xdg_data.join("applications").to_str() {
        quiet("update-desktop-database", &["-q", d]);
    }
}

pub fn remove(paths: &Paths) -> Result<()> {
    remove_if_exists(&entry_path(paths))?;
    for size in [32, 64, 128, 256, 512, 1024] {
        remove_if_exists(&paths.xdg_data.join(format!("icons/hicolor/{size}x{size}/apps/{LAUNCHER_ID}.png")))?;
    }
    refresh(paths);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_is_quoted() {
        assert_eq!(exec_quote("/usr/bin/canva-linux"), "/usr/bin/canva-linux");
        assert_eq!(exec_quote("/a b/c"), "\"/a b/c\"");
        assert_eq!(exec_quote("/a%$x"), "\"/a%%\\\\$x\"");
        let e = entry("canva-linux", &["jpg".into(), "jpeg".into(), "zzz".into()]);
        assert_eq!(e.matches("image/jpeg").count(), 1);
        assert!(e.contains("MimeType=x-scheme-handler/canva;image/jpeg;\n"));
    }
}
