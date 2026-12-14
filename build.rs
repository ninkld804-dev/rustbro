use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn find_webview2_loader(build_dir: &Path, arch: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(build_dir).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let path = entry.path();
        if name.starts_with("webview2-com-sys-") {
            let candidate = path.join("out").join(arch).join("WebView2Loader.dll");
            if candidate.exists() {
                return Some(candidate);
            }
        }
        if name == "webview2-com-sys" && path.is_dir() {
            if let Ok(sub_entries) = fs::read_dir(&path) {
                for sub in sub_entries.flatten() {
                    let candidate = sub.path().join("out").join(arch).join("WebView2Loader.dll");
                    if candidate.exists() {
                        return Some(candidate);
                    }
                }
            }
        }
    }
    None
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    let arch = match env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default().as_str() {
        "x86_64" => "x64",
        "x86" => "x86",
        "aarch64" => "arm64",
        _ => "x64",
    };

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR missing"));
    let build_dir = out_dir
        .ancestors()
        .find(|p| p.file_name().and_then(|n| n.to_str()) == Some("build"))
        .expect("Cargo build dir not found");

    let dll_src = find_webview2_loader(build_dir, arch)
        .expect("WebView2Loader.dll not found in webview2-com-sys build output");

    // Stage into OUT_DIR so ferro-browser.exe embeds it directly for 100% standalone single-file execution.
    fs::copy(&dll_src, out_dir.join("WebView2Loader.dll"))
        .expect("Failed to copy WebView2Loader.dll into OUT_DIR");
}
