//! Makes small application bundles with a valid ad-hoc signature. They hold no code and none of Canva's files.
#![allow(dead_code)]
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

pub const X86_64: u32 = 0x0100_0007;
pub const ARM64: u32 = 0x0100_000c;
const PAGE: usize = 4096;

fn le(v: &mut Vec<u8>, xs: &[u32]) {
    xs.iter().for_each(|x| v.extend(x.to_le_bytes()));
}
fn be(v: &mut Vec<u8>, xs: &[u32]) {
    xs.iter().for_each(|x| v.extend(x.to_be_bytes()));
}

/// A thin Mach-O executable, signed over `info` and `resources`.
fn thin(cpu: u32, id: &str, info: &[u8], resources: &[u8]) -> Vec<u8> {
    let lib = b"/usr/lib/libSystem.B.dylib\0\0\0\0\0\0";
    let code_len = 2 * PAGE + 100;
    let mut m = Vec::new();
    let sizes = 24 + 24 + lib.len() as u32 + 16;
    le(&mut m, &[0xfeed_facf, cpu, 3, 2, 3, sizes, 0x20_0085, 0]);
    le(&mut m, &[0x32, 24, 1, 13 << 16, 15 << 16, 0]); // LC_BUILD_VERSION: macOS 13
    le(&mut m, &[0xc, 24 + lib.len() as u32, 24, 0, 0x10000, 0x10000]); // LC_LOAD_DYLIB
    m.extend(lib);
    let cd_len = 88 + id.len() + 1 + 3 * 32 + 3 * 32;
    le(&mut m, &[0x1d, 16, code_len as u32, (20 + cd_len) as u32]); // LC_CODE_SIGNATURE
    m.resize(code_len, 0x90);
    let hashes = 88 + id.len() + 1 + 3 * 32;
    let mut cd = Vec::new();
    be(&mut cd, &[0xfade_0c02, cd_len as u32, 0x20400, 2, hashes as u32, 88, 3, 3, code_len as u32]);
    cd.extend([32, 2, 0, 12]);
    cd.resize(88, 0);
    cd.extend(id.as_bytes());
    cd.push(0);
    cd.extend(Sha256::digest(resources));
    cd.extend([0; 32]);
    cd.extend(Sha256::digest(info));
    m.chunks(PAGE).for_each(|p| cd.extend(Sha256::digest(p)));
    assert_eq!(cd.len(), cd_len);
    be(&mut m, &[0xfade_0cc0, (20 + cd_len) as u32, 1, 0, 20]);
    m.extend(cd);
    m
}

fn executable(cpus: &[u32], id: &str, info: &[u8], resources: &[u8]) -> Vec<u8> {
    let parts: Vec<_> = cpus.iter().map(|c| thin(*c, id, info, resources)).collect();
    if parts.len() == 1 {
        return parts.into_iter().next().unwrap();
    }
    let mut fat = Vec::new();
    be(&mut fat, &[0xcafe_babe, parts.len() as u32]);
    let mut at = PAGE;
    for (c, p) in cpus.iter().zip(&parts) {
        be(&mut fat, &[*c, 3, at as u32, p.len() as u32, 12]);
        at = (at + p.len()).next_multiple_of(PAGE);
    }
    for p in parts {
        fat.resize(fat.len().next_multiple_of(PAGE), 0);
        fat.extend(p);
    }
    fat
}

pub fn bundle(dir: &Path, id: &str, version: &str, cpus: &[u32]) -> PathBuf {
    let app = dir.join("Canva.app");
    let c = app.join("Contents");
    for d in ["MacOS", "Resources/en.lproj", "_CodeSignature"] {
        fs::create_dir_all(c.join(d)).unwrap();
    }
    let info = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>{id}</string><key>CFBundleExecutable</key><string>Canva</string>
<key>CFBundleShortVersionString</key><string>{version}</string><key>CFBundleVersion</key><string>1</string>
<key>CFBundleURLTypes</key><array><dict><key>CFBundleURLSchemes</key><array><string>canva</string></array></dict></array>
<key>CFBundleDocumentTypes</key><array><dict><key>CFBundleTypeExtensions</key><array><string>png</string></array></dict></array>
</dict></plist>"#
    );
    let data = format!("test data of version {version}");
    fs::write(c.join("Resources/data.txt"), &data).unwrap();
    std::os::unix::fs::symlink("data.txt", c.join("Resources/link.txt")).unwrap();
    let mut files = plist::Dictionary::new();
    let entry = |k: &str, v: plist::Value| plist::Value::Dictionary([(k.to_owned(), v)].into_iter().collect());
    files.insert("Resources/data.txt".into(), entry("hash2", plist::Value::Data(Sha256::digest(&data).to_vec())));
    files.insert("Resources/link.txt".into(), entry("symlink", "data.txt".into()));
    let mut resources = Vec::new();
    entry("files2", files.into()).to_writer_xml(&mut resources).unwrap();
    fs::write(c.join("_CodeSignature/CodeResources"), &resources).unwrap();
    fs::write(c.join("Info.plist"), &info).unwrap();
    let exe = c.join("MacOS/Canva");
    fs::write(&exe, executable(cpus, id, info.as_bytes(), &resources)).unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
    app
}
