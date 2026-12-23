//! Writes the bundles that tests/fixtures/make.sh packs into disk images.
#[path = "../tests/common/mod.rs"]
mod common;
use common::*;

fn main() {
    let out = std::path::PathBuf::from(std::env::args().nth(1).expect("output directory"));
    let id = canva_linux::CANVA_BUNDLE_ID;
    bundle(&out.join("v1"), id, "1.0.0", &[X86_64, ARM64]);
    bundle(&out.join("v2"), id, "2.0.0", &[X86_64, ARM64]);
    bundle(&out.join("arm-only"), id, "1.0.0", &[ARM64]);
    bundle(&out.join("other-app"), "org.example.Other", "1.0.0", &[X86_64]);
    let bad = bundle(&out.join("tampered"), id, "1.0.0", &[X86_64]);
    std::fs::write(bad.join("Contents/Resources/data.txt"), "changed after signing").unwrap();
    let link = bundle(&out.join("escaping-link"), id, "1.0.0", &[X86_64]);
    std::os::unix::fs::symlink("../../../../../../etc/passwd", link.join("Contents/Resources/evil")).unwrap();
}
