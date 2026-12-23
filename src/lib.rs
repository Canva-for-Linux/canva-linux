//! Installs and runs the official macOS Canva application through Darling.
//!
//! Nothing in this crate contains, downloads or redistributes Canva software: the user supplies the DMG.

pub mod bundle;
pub mod codesign;
pub mod config;
pub mod deeplink;
pub mod desktop;
pub mod diagnostics;
pub mod dmg;
pub mod host;
pub mod icns;
pub mod installer;
pub mod launcher;
pub mod paths;
pub mod prefix;
pub mod redact;
pub mod runtime;

/// The bundle identifier the installer accepts.
pub const CANVA_BUNDLE_ID: &str = "com.canva.CanvaDesktop";
/// The URL scheme the application registers for its browser sign-in.
pub const CANVA_SCHEME: &str = "canva";
/// Desktop file identifier of the manager.
pub const APP_ID: &str = "io.github.canva_for_linux.Manager";
/// Desktop file identifier of the installed application.
pub const LAUNCHER_ID: &str = "io.github.canva_for_linux.Canva";
