#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod lite_view;
mod metrics;
mod net;
mod ui;
mod webview;

// Shared Lite engine; imported at the root so existing `crate::html::...` paths keep working.
use ferro_core::{adblock, html, storage, url_util};

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};

use std::io::Write;

use ui::{EngineMode, LaunchConfig};

const DUMP_USAGE: &str =
    "usage: ferro-browser --dump <url | search words> [--page N] [--budget CHARS]";

/// `--dump`: fetch one page with the Lite engine and print it as agent text, no window.
/// Exit codes: 0 ok, 1 fetch failed, 2 bad arguments or page out of range.
fn run_dump(args: &[String]) -> i32 {
    attach_parent_console();
    let (mut page, mut budget, mut words) = (1usize, 8000usize, Vec::new());
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--page" | "--budget" => match it.next().and_then(|v| v.parse::<usize>().ok()) {
                Some(n) if arg == "--page" && n >= 1 => page = n,
                Some(n) if arg == "--budget" => budget = n,
                _ => {
                    eprintln!("{DUMP_USAGE}");
                    return 2;
                }
            },
            word => words.push(word),
        }
    }
    if words.is_empty() {
        eprintln!("{DUMP_USAGE}");
        return 2;
    }

    let url = url_util::normalize_omnibox_input(&words.join(" "), true);
    let lower = url.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        eprintln!("ferro --dump: only http(s) pages can be dumped, got {url}");
        return 2;
    }
    let resp = match net::fetch_url(&url) {
        Ok(resp) => resp,
        Err(err) => {
            eprintln!("ferro --dump: {err}");
            return 1;
        }
    };
    // Binary bodies (PDF, images, zip) would decode to megabytes of noise tokens.
    let ct = resp.content_type.to_ascii_lowercase();
    if !ct.is_empty()
        && !["html", "text", "json", "xml"]
            .iter()
            .any(|t| ct.contains(t))
    {
        eprintln!("ferro --dump: not a text page ({ct})");
        return 1;
    }
    let doc = html::parse_html(
        &resp.final_url,
        &resp.body,
        &resp.content_type,
        resp.status_code,
        resp.elapsed_ms,
        resp.bytes_read,
    );
    let pages = doc.to_agent_text(budget);
    let Some(text) = pages.get(page - 1) else {
        eprintln!(
            "ferro --dump: page {page} out of range, last page is {}",
            pages.len()
        );
        return 2;
    };

    // Errors (e.g. a closed pipe) are ignored: with panic = "abort" a failed print! would crash.
    let mut out = std::io::stdout().lock();
    if resp.bytes_read >= net::MAX_RESPONSE_BYTES {
        let _ = writeln!(
            out,
            "note: response cut at {} bytes, page is incomplete",
            net::MAX_RESPONSE_BYTES
        );
    }
    let _ = out.write_all(text.as_bytes());
    let _ = out.flush();
    0
}

/// Release builds use the GUI subsystem and start with no stdout; borrow the caller's console
/// so `--dump` prints in a terminal. Pipes and redirects already have a handle and are left alone.
fn attach_parent_console() {
    use windows::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE,
    };
    unsafe {
        if GetStdHandle(STD_OUTPUT_HANDLE).map_or(true, |h| h.is_invalid()) {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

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
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--dump") {
        std::process::exit(run_dump(&args[1..]));
    }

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
