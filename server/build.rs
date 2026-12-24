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

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let dist_dir = manifest_dir.join("..").join("dist");
    println!("cargo:rerun-if-changed={}", dist_dir.display());
    println!(
        "cargo:rerun-if-changed={}",
        manifest_dir.join("assets").join("sensr.ico").display()
    );

    let mut files = Vec::new();
    if dist_dir.is_dir() {
        collect_files(&dist_dir, &dist_dir, &mut files);
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let mut code = String::from("pub static EMBEDDED_FILES: &[(&str, &[u8])] = &[\n");
    for (rel, full) in &files {
        let abs = fs::canonicalize(full).unwrap_or_else(|_| full.clone());
        let abs_str = abs.to_string_lossy().replace('\\', "/");
        // Strip extended-length \\?\ prefix if present
        let clean_abs = abs_str.strip_prefix("//?/").unwrap_or(&abs_str);
        println!("cargo:rerun-if-changed={}", clean_abs);
        code.push_str(&format!(
            "    ({rel:?}, include_bytes!({clean_abs:?})),\n"
        ));
    }
    code.push_str("];\n");
    fs::write(out_dir.join("embedded_dist.rs"), code).expect("write embedded_dist.rs");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let ico = manifest_dir.join("assets").join("sensr.ico");
        if ico.exists() {
            let mut res = winresource::WindowsResource::new();
            res.set_icon(&ico.to_string_lossy());
            res.set("ProductName", "Sensr");
            res.set(
                "FileDescription",
                "Sensr — Lightweight Hardware Monitor & Desk Companion",
            );
            res.set("InternalName", "sensr");
            res.set("OriginalFilename", "sensr.exe");
            let _ = res.compile();
        }
    }
}
