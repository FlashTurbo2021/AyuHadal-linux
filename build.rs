//! Embed native icons and a DPI manifest with only the bundled Rust toolchain.
//! The small COFF writer is for AMD64, the target of this prototype.
use std::{env, fs, path::PathBuf};
#[cfg(windows)]
#[path = "tools/app_identity.rs"]
mod app_identity;

const BUILD: u16 = 6;
const VERSION: &str = env!("CARGO_PKG_VERSION");
const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity name="Hadal" version="@VERSION@" processorArchitecture="amd64" type="win32"/>
  <dependency><dependentAssembly>
    <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0"
      processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
  </dependentAssembly></dependency>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges>
    <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
  </requestedPrivileges></security></trustInfo>
  <application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings>
    <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
    <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
  </windowsSettings></application>
</assembly>"#;

fn put(data: &mut [u8], offset: usize, value: usize) {
    data[offset..offset + 4].copy_from_slice(&(value as u32).to_le_bytes());
}

// Hadal's monogram uses a wave as the crossbar of the H. Sample in a
// 64-unit square so the two uprights stay pixel-aligned even at 16 px.
fn monogram(x: f32, y: f32) -> Option<u32> {
    let u = (x - 32.0).abs();
    let v = (y - 32.0).abs();
    let distance = |dx: f32, dy: f32| dx.max(0.0).hypot(dy.max(0.0));
    let corner = distance(u - 16.0, v - 16.0);
    if corner > 15.0 {
        return None;
    }

    let stem = distance((u - 12.0).abs() - 2.5, v - 16.5) <= 1.5;
    let wave = 32.0 + 3.25 * ((x - 32.0) * std::f32::consts::PI / 12.0).sin();
    if stem || (u <= 9.0 && (y - wave).abs() <= 3.8) {
        return Some(250);
    }

    // Fine edge highlight separates the tile from a dark taskbar.
    let rim = (corner - 14.0).max(0.0);
    Some((45.0 - 0.35 * y + 34.0 * rim) as u32)
}

// RT_ICON is a bottom-up BGRA bitmap followed by a 1-bit AND mask.
pub(crate) fn tile(n: usize) -> Vec<u8> {
    let mask = 40 + 4 * n * n;
    let stride = n.div_ceil(32) * 4;
    let mut dib = vec![0; mask + stride * n];
    put(&mut dib, 0, 40);
    put(&mut dib, 4, n);
    put(&mut dib, 8, 2 * n);
    put(&mut dib, 12, 1 | (32 << 16));
    put(&mut dib, 20, 4 * n * n);
    for row in 0..n {
        for col in 0..n {
            let (mut a, mut sum) = (0u32, 0u32);
            let sample = |p, i| ((p * 8 + i) as f32 + 0.5) * 8.0 / n as f32;
            for j in 0..8 {
                for i in 0..8 {
                    if let Some(tone) = monogram(sample(col, i), sample(n - 1 - row, j)) {
                        sum += tone;
                        a += 1;
                    }
                }
            }
            if a == 0 {
                dib[mask + row * stride + col / 8] |= 0x80 >> (col % 8);
            } else {
                let gray = ((sum + a / 2) / a) as u8;
                let p = 40 + (row * n + col) * 4;
                dib[p..p + 4].copy_from_slice(&[gray, gray, gray, ((a * 255 + 32) / 64) as u8]);
            }
        }
    }
    dib
}

// Return the location of the first child's offset in an IMAGE_RESOURCE_DIRECTORY.
fn directory(buf: &mut Vec<u8>, parent: Option<usize>, ids: &[usize]) -> usize {
    let start = buf.len();
    if let Some(slot) = parent {
        put(buf, slot, 0x8000_0000 | start);
    }
    buf.resize(start + 16 + 8 * ids.len(), 0);
    put(buf, start + 12, ids.len() << 16);
    for (i, &id) in ids.iter().enumerate() {
        put(buf, start + 16 + 8 * i, id);
    }
    start + 20
}

// Windows VS_VERSION_INFO. The product version stays separate from the build.
fn source_commit() -> String {
    use std::process::Command;
    let run=|args:&[&str]| Command::new("git").args(args).current_dir(env!("CARGO_MANIFEST_DIR")).output().ok().filter(|o|o.status.success()).and_then(|o|String::from_utf8(o.stdout).ok());
    if !run(&["status","--porcelain","--untracked-files=all"]).is_some_and(|s|s.trim().is_empty()){return "uncommitted".into()}
    run(&["rev-parse","HEAD"]).map(|s|s.trim().to_owned()).filter(|s|s.len()==40 && s.bytes().all(|b|b.is_ascii_digit() || (b'a'..=b'f').contains(&b))).unwrap_or_else(||"uncommitted".into())
}
fn notices() {
    use std::fmt::Write as _;
    let commit=source_commit();
    let mut text=format!("Hadal {VERSION}.build.{BUILD} — third-party notices\nSource commit: {commit}\n");
    if commit!="uncommitted"{
        writeln!(text,"Exact source: https://github.com/kpaakeh/Hadal/tree/{commit}\nRelease (includes matching source archives): https://github.com/kpaakeh/Hadal/releases/tag/v{VERSION}-build.{BUILD}").unwrap();
    }else{
        text.push_str("Development snapshot — no verified public corresponding-source URL.\n");
    }
    let mut files=fs::read_dir("licenses").expect("licenses").map(|e|e.expect("license entry").path()).filter(|p|p.is_file()).collect::<Vec<_>>();
    files.extend(["README.md","LICENSE","vendor/native-codec-source/SHA256SUMS","vendor/libwebp-anim/SHA256SUMS","vendor/ntgcalls/NOTICE.md","vendor/ntgcalls/tdlib-e2e-adapter/NOTICE.md","vendor/qrcodegen/HADAL-NOTICE.md"].map(PathBuf::from));
    files.sort();
    for file in files{
        let body=fs::read_to_string(&file).expect("notice must be UTF-8");
        writeln!(text,"\n===== {} =====\n{}",file.display(),body).unwrap();
    }
    fs::write(PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("hadal-notices.txt"),text).unwrap();
}
fn version_info() -> Vec<u8> {
    fn wide(s: &str) -> Vec<u8> {
        s.encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect()
    }
    fn block(name: &str, text: bool, value: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
        let n = if text { value.len() / 2 } else { value.len() };
        let mut bytes = vec![0, 0, n as u8, (n >> 8) as u8, u8::from(text), 0];
        bytes.extend(wide(name));
        bytes.resize(bytes.len().next_multiple_of(4), 0);
        bytes.extend(value);
        for item in children {
            bytes.resize(bytes.len().next_multiple_of(4), 0);
            bytes.extend(item);
        }
        let len = bytes.len() as u16;
        bytes[..2].copy_from_slice(&len.to_le_bytes());
        bytes
    }
    let parts = VERSION
        .split('.')
        .map(|s| s.parse::<u16>().unwrap() as u32)
        .collect::<Vec<_>>();
    let high = parts[0] << 16 | parts[1];
    let low = parts[2] << 16;
    let fixed = [
        0xfeef04bd,
        0x10000,
        high,
        low | BUILD as u32,
        high,
        low,
        0x3f,
        0,
        0x40004,
        1,
        0,
        0,
        0,
    ]
    .into_iter()
    .flat_map(u32::to_le_bytes)
    .collect::<Vec<_>>();
    let build = format!("{VERSION}.build.{BUILD}");
    let commit=source_commit();
    let strings = [
        ("FileDescription", "Hadal"),
        ("ProductName", "Hadal"),
        ("OriginalFilename", "Hadal.exe"),
        ("InternalName", "Hadal"),
        ("ProductVersion", VERSION),
        ("FileVersion", &build),
        ("SourceCommit", commit.as_str()),
    ]
    .map(|(k, v)| block(k, true, &wide(v), &[]));
    let string_file = block(
        "StringFileInfo",
        true,
        &[],
        &[block("040904B0", true, &[], &strings)],
    );
    let var = block(
        "VarFileInfo",
        true,
        &[],
        &[block("Translation", false, &[9, 4, 0xb0, 4], &[])],
    );
    block("VS_VERSION_INFO", false, &fixed, &[string_file, var])
}

fn resources() -> (Vec<u8>, Vec<usize>) {
    let sizes = [16, 20, 24, 32, 40, 48];
    let mut group = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut icons = Vec::new();
    for (i, n) in sizes.into_iter().enumerate() {
        let body = tile(n);
        group.extend([n as u8, n as u8, 0, 0, 1, 0, 32, 0]);
        group.extend((body.len() as u32).to_le_bytes());
        group.extend(((i + 1) as u16).to_le_bytes());
        icons.push(body);
    }
    let (mut data, mut reloc) = (Vec::new(), Vec::new());
    let root = directory(&mut data, None, &[3, 14, 16, 24]);
    let manifest = MANIFEST
        .replace("@VERSION@", &format!("{VERSION}.{BUILD}"))
        .into_bytes();
    let types = [icons, vec![group], vec![version_info()], vec![manifest]];
    for (i, items) in types.into_iter().enumerate() {
        let ids: Vec<_> = (1..=items.len()).collect();
        let names = directory(&mut data, Some(root + 8 * i), &ids);
        for (j, body) in items.into_iter().enumerate() {
            let slot = directory(&mut data, Some(names + 8 * j), &[0]);
            let offset = data.len();
            put(&mut data, slot, offset);
            data.resize(offset + 16, 0);
            put(&mut data, offset, offset + 16);
            put(&mut data, offset + 4, body.len());
            reloc.push(offset);
            data.extend(body);
            data.resize(data.len().next_multiple_of(4), 0);
        }
    }
    (data, reloc)
}

fn main() {
    println!("cargo:rustc-check-cfg=cfg(hadal_identity)");
    println!("cargo:rerun-if-env-changed=HADAL_PACK_APPLICATION");
    if let Some(mode) = env::var_os("HADAL_PACK_APPLICATION") {
        assert!(mode == "1", "Use build.ps1 -HadalIdentity for publisher builds");
        #[cfg(not(windows))]
        panic!("Publishing a shared app identity requires Windows");
        #[cfg(windows)]
        {
            let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
            app_identity::prepare(&out).expect("Publisher identity failed");
            println!("cargo:rustc-cfg=hadal_identity");
        }
    }
    println!("cargo:rerun-if-changed=build.rs");
    for path in ["src","native","assets","licenses","tools","vendor","README.md","LICENSE","Cargo.toml","Cargo.lock",".git/HEAD",".git/index"]{if std::path::Path::new(path).exists(){println!("cargo:rerun-if-changed={path}");}}
    if let Ok(o)=std::process::Command::new("git").args(["rev-parse","--git-path","HEAD"]).output(){if o.status.success(){println!("cargo:rerun-if-changed={}",String::from_utf8_lossy(&o.stdout).trim())}}
    if let Ok(o)=std::process::Command::new("git").args(["symbolic-ref","-q","HEAD"]).output(){if o.status.success(){println!("cargo:rerun-if-changed=.git/{}",String::from_utf8_lossy(&o.stdout).trim())}}
    println!("cargo:rerun-if-env-changed=HADAL_RELEASE_PUBLIC_MODULUS");
    println!("cargo:rerun-if-env-changed=HADAL_RELEASE_RSA3072_MODULUS");
    println!("cargo:rustc-env=HADAL_BUILD={VERSION}.build.{BUILD}");
    if !env::var("TARGET")
        .unwrap()
        .starts_with("x86_64-pc-windows-")
    {
        return;
    }
    notices();
    let (data, reloc) = resources();
    // IMAGE_FILE_HEADER, a single read-only section and its ADDR32NB relocations.
    let mut obj = vec![0; 60];
    put(&mut obj, 0, 0x0001_8664);
    put(&mut obj, 8, 60 + data.len() + 10 * reloc.len());
    put(&mut obj, 12, 1);
    obj[20..25].copy_from_slice(b".rsrc");
    put(&mut obj, 36, data.len());
    put(&mut obj, 40, 60);
    put(&mut obj, 44, 60 + data.len());
    put(&mut obj, 52, reloc.len());
    put(&mut obj, 56, 0x4030_0040);
    obj.extend(data);
    for rva in reloc {
        obj.extend((rva as u32).to_le_bytes());
        obj.extend([0, 0, 0, 0, 3, 0]);
    }
    // Section symbol #0 and an empty COFF string table.
    obj.extend(b".rsrc\0\0\0");
    obj.extend([0, 0, 0, 0, 1, 0, 0, 0, 3, 0, 4, 0, 0, 0]);
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("hadal-res.obj");
    fs::write(&out, obj).unwrap();
    if env::var("CARGO_CFG_TARGET_ENV").unwrap() == "msvc" {
        println!("cargo:rustc-link-arg=/MANIFEST:NO");
    }
    println!("cargo:rustc-link-arg={}", out.display());
}
