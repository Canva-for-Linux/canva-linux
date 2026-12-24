//! Installs and runs the official macOS Canva application through Darling.
//!
//! Nothing in this crate contains or redistributes Canva software. The user's copy comes from Canva's own release server.

pub mod bundle;
pub mod codesign;
pub mod config;
pub mod deeplink;
pub mod desktop;
pub mod diagnostics;
pub mod dmg;
pub mod download;
pub mod feed;
pub mod graphics;
pub mod host;
pub mod icns;
pub mod installer;
pub mod launcher;
pub mod origin;
pub mod paths;
pub mod prefix;
pub mod redact;
pub mod runtime;
pub mod sandbox;
pub mod update;

/// The bundle identifier the installer accepts.
pub const CANVA_BUNDLE_ID: &str = "com.canva.CanvaDesktop";
/// The Apple developer team that signs it: "Developer ID Application: Canva Pty Ltd (5HD2ARTBFS)", seen on version 1.130.1.
pub const CANVA_TEAM_ID: &str = "5HD2ARTBFS";
/// The URL scheme the application registers for its browser sign-in.
pub const CANVA_SCHEME: &str = "canva";
/// Desktop file identifier of the manager.
pub const APP_ID: &str = "io.github.canva_for_linux.Manager";
/// Desktop file identifier of the installed application.
pub const LAUNCHER_ID: &str = "io.github.canva_for_linux.Canva";
/// Where packages put this program. The second place is behind the launcher (launcher/canva-launcher.c).
pub const PACKAGED: [&str; 2] = ["/usr/bin/canva-linux", "/usr/lib/canva-linux/canva-linux"];
