#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod adblock;
mod html;
mod lite_view;
mod metrics;
mod net;
mod storage;
mod ui;
mod url_util;
mod webview;

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};

use ui::{EngineMode, LaunchConfig};

fn parse_args() -> LaunchConfig {
    let mut cfg = LaunchConfig {
        initial_url: "ferro://home".to_string(),
        force_mode: None,
        self_test_secs: None,
        self_test_report_path: None,
    };

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--url" => {
                if let Some(u) = args.next() {
                    cfg.initial_url = u;
                }
            }
            "--lite" => cfg.force_mode = Some(EngineMode::Lite),
            "--full" => cfg.force_mode = Some(EngineMode::Full),
            "--self-test" => {
                if let Some(secs) = args.next().and_then(|s| s.parse::<u64>().ok()) {
                    cfg.self_test_secs = Some(secs);
                }
            }
            "--report" => {
                if let Some(path) = args.next() {
                    cfg.self_test_report_path = Some(path);
                }
            }
            other if !other.starts_with("--") => {
                cfg.initial_url = other.to_string();
            }
            _ => {}
        }
    }
    cfg
}

fn main() {
    let cfg = parse_args();

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    let result = ui::run_browser(cfg);

    unsafe {
        CoUninitialize();
    }

    if let Err(err) = result {
        eprintln!("Ferro Browser error: {err}");
        std::process::exit(1);
    }
}
