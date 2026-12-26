use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn collect_files(base: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut list: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    list.sort();
    for path in list {
        if path.is_dir() {
            collect_files(base, &path, out);
        } else if path.is_file() {
            if let Ok(rel) = path.strip_prefix(base) {
                let rel_str = rel.to_string_lossy().replace('\\', "/");
                out.push((rel_str, path));
            }
        }
    }
}

#[cfg(windows)]
fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let dist_dir = manifest_dir.join("..").join("dist");
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let is_windows_target = env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");

    println!("cargo:rerun-if-changed={}", dist_dir.display());

    // 1. Embed dist/ static assets (all platforms)
    let mut files = Vec::new();
    if dist_dir.is_dir() {
        collect_files(&dist_dir, &dist_dir, &mut files);
    }
    let mut code = String::from("pub static EMBEDDED_FILES: &[(&str, &[u8])] = &[\n");
    for (rel, full) in &files {
        let abs = fs::canonicalize(full).unwrap_or_else(|_| full.clone());
        let abs_str = abs.to_string_lossy().replace('\\', "/");
        let clean_abs = abs_str.strip_prefix("//?/").unwrap_or(&abs_str);
        println!("cargo:rerun-if-changed={}", clean_abs);
        code.push_str(&format!(
            "    ({rel:?}, include_bytes!({clean_abs:?})),\n"
        ));
    }
    code.push_str("];\n");
    fs::write(out_dir.join("embedded_dist.rs"), code).expect("write embedded_dist.rs");

    // 2. Embed headless sensr-probe.exe & Windows icon/version metadata (Windows only)
    if is_windows_target {
        embed_windows_extras(&manifest_dir, &out_dir);
    }
}

#[cfg(windows)]
fn embed_windows_extras(manifest_dir: &Path, out_dir: &Path) {
    let probe_bin = manifest_dir
        .join("..")
        .join("probe")
        .join("publish")
        .join("sensr-probe.exe");
    let ico = manifest_dir.join("assets").join("sensr.ico");

    println!("cargo:rerun-if-changed={}", probe_bin.display());
    println!("cargo:rerun-if-changed={}", ico.display());

    let probe_code = if probe_bin.is_file() {
        let bytes = fs::read(&probe_bin).expect("read sensr-probe.exe");
        let tag = format!("{:012x}", fnv1a_64(&bytes) & 0xffff_ffff_ffff);
        let abs = fs::canonicalize(&probe_bin).unwrap_or_else(|_| probe_bin.clone());
        let abs_str = abs.to_string_lossy().replace('\\', "/");
        let clean_abs = abs_str.strip_prefix("//?/").unwrap_or(&abs_str);
        format!(
            "pub const EMBEDDED_PROBE_TAG: &str = {tag:?};\npub static EMBEDDED_PROBE: &[u8] = include_bytes!({clean_abs:?});\n"
        )
    } else {
        "pub const EMBEDDED_PROBE_TAG: &str = \"none\";\npub static EMBEDDED_PROBE: &[u8] = &[];\n"
            .to_string()
    };
    fs::write(out_dir.join("embedded_probe.rs"), probe_code).expect("write embedded_probe.rs");

    if ico.exists() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon(&ico.to_string_lossy());
        res.set("ProductName", "Sensr");
        res.set(
            "FileDescription",
            "Sensr - Standalone Hardware Monitor & Desk Companion",
        );
        res.set("InternalName", "sensr");
        res.set("OriginalFilename", "sensr.exe");
        let _ = res.compile();
    }
}

#[cfg(not(windows))]
fn embed_windows_extras(_manifest_dir: &Path, _out_dir: &Path) {}
