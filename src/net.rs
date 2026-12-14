/// Native Windows WinHTTP client for Ferro's Pure-Rust Lite Engine.
/// Zero OpenSSL/ring/C dependencies — uses Windows native TLS 1.3, HTTP/2, system certs, and gzip.

use std::ffi::c_void;
use std::sync::OnceLock;
use std::time::Instant;

use windows::core::{PCWSTR, w};
use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_ADDREQ_FLAG_REPLACE,
    WINHTTP_DECOMPRESSION_FLAG_DEFLATE, WINHTTP_DECOMPRESSION_FLAG_GZIP,
    WINHTTP_DISABLE_REDIRECTS, WINHTTP_FLAG_SECURE, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2,
    WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3, WINHTTP_OPTION_DECOMPRESSION,
    WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_OPTION_ENABLE_HTTP_PROTOCOL,
    WINHTTP_OPTION_SECURE_PROTOCOLS, WINHTTP_PROTOCOL_FLAG_HTTP2, WINHTTP_QUERY_CONTENT_TYPE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE,
    WinHttpAddRequestHeaders, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetOption, WinHttpSetTimeouts,
};

use crate::url_util::{ParsedUrl, resolve_href};

/// Hard cap per Lite page fetch (2.5 MB) to guarantee <= 40 MB total RAM even on huge pages.
const MAX_RESPONSE_BYTES: usize = 2_500_000;
const MAX_REDIRECTS: usize = 6;

#[derive(Debug, Clone)]
pub struct FetchResponse {
    pub final_url: String,
    pub status_code: u32,
    pub content_type: String,
    pub body: String,
    pub elapsed_ms: u64,
    pub bytes_read: usize,
}

struct HandleGuard(*mut c_void);
impl Drop for HandleGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn fetch_url(url: &str) -> Result<FetchResponse, String> {
    let start = Instant::now();
    let mut current_url = url.to_string();

    for _ in 0..=MAX_REDIRECTS {
        let parsed = ParsedUrl::parse(&current_url)
            .ok_or_else(|| format!("Invalid URL: {current_url}"))?;

        let (status, content_type, location, raw_bytes) = fetch_single(&parsed)?;

        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            if let Some(loc) = location {
                if let Some(next_url) = resolve_href(&current_url, &loc) {
                    current_url = next_url;
                    continue;
                }
            }
        }

        let bytes_read = raw_bytes.len();
        let body = decode_body(&raw_bytes, &content_type);
        return Ok(FetchResponse {
            final_url: current_url,
            status_code: status,
            content_type,
            body,
            elapsed_ms: start.elapsed().as_millis() as u64,
            bytes_read,
        });
    }

    Err("Too many redirects".to_string())
}

static SHARED_SESSION: OnceLock<Result<usize, String>> = OnceLock::new();

/// Reuse a single persistent WinHTTP session with HTTP/2 + TLS 1.3 + connection/TLS pooling.
fn get_shared_session() -> Result<*mut c_void, String> {
    let raw = SHARED_SESSION
        .get_or_init(|| unsafe {
            let session = WinHttpOpen(
                w!("Mozilla/5.0 (Windows NT 10.0; Win64; x64) FerroBrowser/0.1 Lite"),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            );
            if session.is_null() {
                return Err(format!("WinHttpOpen failed: {}", std::io::Error::last_os_error()));
            }
            let _ = WinHttpSetTimeouts(session, 5000, 6000, 6000, 10000);

            let tls_flags: u32 =
                WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3;
            let _ = WinHttpSetOption(
                Some(session),
                WINHTTP_OPTION_SECURE_PROTOCOLS,
                Some(&tls_flags.to_ne_bytes()),
            );
            let h2_flag: u32 = WINHTTP_PROTOCOL_FLAG_HTTP2;
            let _ = WinHttpSetOption(
                Some(session),
                WINHTTP_OPTION_ENABLE_HTTP_PROTOCOL,
                Some(&h2_flag.to_ne_bytes()),
            );
            Ok(session as usize)
        })
        .clone()?;
    Ok(raw as *mut c_void)
}

fn fetch_single(parsed: &ParsedUrl) -> Result<(u32, String, Option<String>, Vec<u8>), String> {
    let session = get_shared_session()?;
    unsafe {
        let host_w = to_wide(&parsed.host);
        let connect = WinHttpConnect(session, PCWSTR(host_w.as_ptr()), parsed.port, 0);
        if connect.is_null() {
            return Err(format!(
                "Cannot connect to {}: {}",
                parsed.host,
                std::io::Error::last_os_error()
            ));
        }
        let _connect_guard = HandleGuard(connect);

        let path_w = to_wide(&parsed.path_and_query);
        let flags = if parsed.is_https() {
            WINHTTP_FLAG_SECURE
        } else {
            windows::Win32::Networking::WinHttp::WINHTTP_OPEN_REQUEST_FLAGS(0)
        };

        let request = WinHttpOpenRequest(
            connect,
            w!("GET"),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        );
        if request.is_null() {
            return Err(format!(
                "WinHttpOpenRequest failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        let _req_guard = HandleGuard(request);

        // Enable automatic gzip + deflate decompression
        let decomp: u32 = WINHTTP_DECOMPRESSION_FLAG_GZIP | WINHTTP_DECOMPRESSION_FLAG_DEFLATE;
        let _ = WinHttpSetOption(
            Some(request),
            WINHTTP_OPTION_DECOMPRESSION,
            Some(&decomp.to_ne_bytes()),
        );

        // Handle redirects manually so we know the exact final_url for resolving relative links
        let disable_redir: u32 = WINHTTP_DISABLE_REDIRECTS;
        let _ = WinHttpSetOption(
            Some(request),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&disable_redir.to_ne_bytes()),
        );

        let headers = to_wide(
            "Accept: text/html,application/xhtml+xml,text/plain;q=0.9,*/*;q=0.5\r\nAccept-Language: th,en-US;q=0.9,en;q=0.8\r\n",
        );
        let _ = WinHttpAddRequestHeaders(
            request,
            &headers[..headers.len() - 1],
            WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
        );

        if WinHttpSendRequest(request, None, None, 0, 0, 0).is_err() {
            return Err(format!(
                "Request failed for {}: {}",
                parsed.host,
                std::io::Error::last_os_error()
            ));
        }

        if WinHttpReceiveResponse(request, std::ptr::null_mut()).is_err() {
            return Err(format!(
                "No response from {}: {}",
                parsed.host,
                std::io::Error::last_os_error()
            ));
        }

        let status = query_status_code(request).unwrap_or(200);
        let content_type = query_header_string(request, WINHTTP_QUERY_CONTENT_TYPE)
            .unwrap_or_else(|| "text/html; charset=utf-8".to_string());
        let location = query_header_string(request, WINHTTP_QUERY_LOCATION);

        // If redirect, no need to download body
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            return Ok((status, content_type, location, Vec::new()));
        }

        let mut body = Vec::with_capacity(64 * 1024);
        let mut chunk = [0u8; 64 * 1024];

        loop {
            let mut bytes_read: u32 = 0;
            if WinHttpReadData(
                request,
                chunk.as_mut_ptr() as *mut c_void,
                chunk.len() as u32,
                &mut bytes_read,
            )
            .is_err()
            {
                break;
            }
            if bytes_read == 0 {
                break;
            }
            let remaining = MAX_RESPONSE_BYTES.saturating_sub(body.len());
            if remaining == 0 {
                break;
            }
            let take = (bytes_read as usize).min(remaining);
            body.extend_from_slice(&chunk[..take]);
            if take < bytes_read as usize {
                break;
            }
        }

        Ok((status, content_type, location, body))
    }
}

unsafe fn query_status_code(request: *mut c_void) -> Option<u32> {
    let mut status: u32 = 0;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let ok = unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut c_void),
            &mut size,
            std::ptr::null_mut(),
        )
    };
    if ok.is_ok() { Some(status) } else { None }
}

unsafe fn query_header_string(request: *mut c_void, info_level: u32) -> Option<String> {
    let mut buf = vec![0u16; 512];
    let mut size: u32 = (buf.len() * 2) as u32;
    let ok = unsafe {
        WinHttpQueryHeaders(
            request,
            info_level,
            PCWSTR::null(),
            Some(buf.as_mut_ptr() as *mut c_void),
            &mut size,
            std::ptr::null_mut(),
        )
    };
    if ok.is_ok() {
        let len = (size as usize) / 2;
        let slice = &buf[..len.min(buf.len())];
        let trimmed = slice.iter().take_while(|&&c| c != 0).copied().collect::<Vec<u16>>();
        Some(String::from_utf16_lossy(&trimmed))
    } else {
        None
    }
}

/// Decode HTTP body supporting UTF-8, Thai TIS-620 / Windows-874, and Latin-1 fallback.
fn decode_body(bytes: &[u8], content_type: &str) -> String {
    let ct_lower = content_type.to_ascii_lowercase();
    if ct_lower.contains("windows-874") || ct_lower.contains("tis-620") || ct_lower.contains("iso-8859-11") {
        return decode_tis620(bytes);
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    // Check meta charset inside first 2KB
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(2048)]).to_ascii_lowercase();
    if head.contains("windows-874") || head.contains("tis-620") {
        return decode_tis620(bytes);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn decode_tis620(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        match b {
            0x00..=0x7F => out.push(b as char),
            0xA1..=0xDA | 0xDF..=0xFB => {
                if let Some(ch) = char::from_u32(0x0E00 + (b as u32 - 0xA0)) {
                    out.push(ch);
                }
            }
            0x80 => out.push('€'),
            0x85 => out.push('…'),
            0x91 => out.push('‘'),
            0x92 => out.push('’'),
            0x93 => out.push('“'),
            0x94 => out.push('”'),
            0x95 => out.push('•'),
            0x96 => out.push('–'),
            0x97 => out.push('—'),
            _ => out.push(' '),
        }
    }
    out
}
