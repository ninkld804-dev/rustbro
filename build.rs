use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn find_webview2_loader(build_dir: &Path, arch: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(build_dir).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let path = entry.path();
        // Cargo <= 1.8x layout: build/webview2-com-sys-<hash>/out/<arch>/WebView2Loader.dll
        if name.starts_with("webview2-com-sys-") {
            let candidate = path.join("out").join(arch).join("WebView2Loader.dll");
            if candidate.exists() {
                return Some(candidate);
            }
        }
        // Newer Cargo layout: build/webview2-com-sys/<hash>/out/<arch>/WebView2Loader.dll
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

    // On Windows GNU targets, webview2-com links dynamically against WebView2Loader.dll.
    // Automatically copy it from webview2-com-sys's build output next to our binary & test deps.
    let target = env::var("TARGET").unwrap_or_default();
    if !target.contains("windows-gnu") {
        return;
    }

    let arch = match env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default().as_str() {
        "x86_64" => "x64",
        "x86" => "x86",
        "aarch64" => "arm64",
        _ => "x64",
    };

    let Ok(out_dir) = env::var("OUT_DIR").map(PathBuf::from) else {
        return;
    };

    let Some(build_dir) = out_dir
        .ancestors()
        .find(|p| p.file_name().and_then(|n| n.to_str()) == Some("build"))
    else {
        return;
    };
    let Some(profile_dir) = build_dir.parent() else {
        return;
    };

    if let Some(dll_src) = find_webview2_loader(build_dir, arch) {
        let _ = fs::copy(&dll_src, profile_dir.join("WebView2Loader.dll"));
        let deps_dir = profile_dir.join("deps");
        if deps_dir.is_dir() {
            let _ = fs::copy(&dll_src, deps_dir.join("WebView2Loader.dll"));
        }
    }
}
