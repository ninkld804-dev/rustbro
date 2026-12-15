/// Pure-Rust URL parsing, normalization, relative resolution, and omnibox routing.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedUrl {
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub path_and_query: String,
    pub raw: String,
}

impl ParsedUrl {
    pub fn parse(input: &str) -> Option<Self> {
        let trimmed = input.trim();
        let (scheme, rest) = trimmed.split_once("://")?;
        let scheme = scheme.to_ascii_lowercase();
        if scheme != "http" && scheme != "https" {
            return None;
        }
        let default_port = if scheme == "https" { 443 } else { 80 };

        // Strip fragment
        let without_frag = rest.split('#').next().unwrap_or(rest);
        let (authority, path_and_query) = match without_frag.find(['/', '?']) {
            Some(idx) => {
                let auth = &without_frag[..idx];
                let pq = &without_frag[idx..];
                let pq = if pq.starts_with('?') {
                    format!("/{pq}")
                } else {
                    pq.to_string()
                };
                (auth, pq)
            }
            None => (without_frag, "/".to_string()),
        };

        if authority.is_empty() {
            return None;
        }

        // Strip optional userinfo@
        let hostport = authority.rsplit('@').next().unwrap_or(authority);

        let (host, port) = if hostport.starts_with('[') {
            // IPv6 literal
            if let Some(end) = hostport.find(']') {
                let h = &hostport[..=end];
                let p = hostport[end + 1..]
                    .strip_prefix(':')
                    .and_then(|s| s.parse::<u16>().ok())
                    .unwrap_or(default_port);
                (h.to_ascii_lowercase(), p)
            } else {
                return None;
            }
        } else if let Some((h, p_str)) = hostport.rsplit_once(':') {
            if let Ok(p) = p_str.parse::<u16>() {
                (h.to_ascii_lowercase(), p)
            } else {
                (hostport.to_ascii_lowercase(), default_port)
            }
        } else {
            (hostport.to_ascii_lowercase(), default_port)
        };

        if host.is_empty() {
            return None;
        }

        Some(Self {
            scheme,
            host,
            port,
            path_and_query,
            raw: trimmed.to_string(),
        })
    }

    pub fn is_https(&self) -> bool {
        self.scheme == "https"
    }

    pub fn origin(&self) -> String {
        let default_port = if self.scheme == "https" { 443 } else { 80 };
        if self.port == default_port {
            format!("{}://{}", self.scheme, self.host)
        } else {
            format!("{}://{}:{}", self.scheme, self.host, self.port)
        }
    }
}

/// Normalize user omnibox input into a navigable URL.
/// If `prefer_lite_search` is true, plain search queries go to DuckDuckGo HTML (fast, zero-JS).
pub fn normalize_omnibox_input(input: &str, prefer_lite_search: bool) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return "ferro://home".to_string();
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("ferro://")
        || lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("about:")
    {
        return trimmed.to_string();
    }

    // Check if it looks like a hostname / URL (no spaces, has dot or localhost or port)
    let has_space = trimmed.chars().any(|c| c.is_whitespace());
    if !has_space {
        let host_part = trimmed.split('/').next().unwrap_or(trimmed);
        let is_localhost = host_part.eq_ignore_ascii_case("localhost")
            || host_part.to_ascii_lowercase().starts_with("localhost:")
            || host_part.starts_with("127.")
            || host_part.starts_with("[::1]");
        if is_localhost {
            return format!("http://{trimmed}");
        }
        if host_part.contains('.') && !host_part.starts_with('.') && !host_part.ends_with('.') {
            return format!("https://{trimmed}");
        }
    }

    let encoded = percent_encode_query(trimmed);
    if prefer_lite_search {
        format!("https://lite.duckduckgo.com/lite/?q={encoded}")
    } else {
        format!("https://duckduckgo.com/?q={encoded}")
    }
}

pub fn percent_encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            b' ' => out.push('+'),
            other => {
                out.push('%');
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                out.push(HEX[(other >> 4) as usize] as char);
                out.push(HEX[(other & 0x0F) as usize] as char);
            }
        }
    }
    out
}

/// Resolve a relative href against a base URL.
pub fn resolve_href(base: &str, href: &str) -> Option<String> {
    let href = href.trim();
    if href.is_empty()
        || href.starts_with('#')
        || href.to_ascii_lowercase().starts_with("javascript:")
        || href.to_ascii_lowercase().starts_with("mailto:")
        || href.to_ascii_lowercase().starts_with("tel:")
        || href.to_ascii_lowercase().starts_with("data:")
    {
        return None;
    }
    let lower = href.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("ferro://") {
        return Some(href.to_string());
    }
    let parsed = ParsedUrl::parse(base)?;
    if let Some(rest) = href.strip_prefix("//") {
        let full = format!("{}:/{}", parsed.scheme, format!("/{rest}"));
        return Some(unwrap_ddg_redirect(&full).unwrap_or(full));
    }
    if href.starts_with('/') {
        let full = format!("{}{}", parsed.origin(), href);
        return Some(unwrap_ddg_redirect(&full).unwrap_or(full));
    }
    if href.starts_with('?') {
        let base_path = parsed.path_and_query.split('?').next().unwrap_or("/");
        return Some(format!("{}{}{}", parsed.origin(), base_path, href));
    }

    // Relative path
    let base_path = parsed.path_and_query.split('?').next().unwrap_or("/");
    let dir = match base_path.rfind('/') {
        Some(idx) => &base_path[..=idx],
        None => "/",
    };
    let combined = format!("{dir}{href}");
    let normalized = normalize_dot_segments(&combined);
    Some(format!("{}{}", parsed.origin(), normalized))
}

/// Unwrap DuckDuckGo Lite redirect URLs (`duckduckgo.com/l/?uddg=...`) directly to target URL.
fn unwrap_ddg_redirect(url: &str) -> Option<String> {
    if !url.contains("duckduckgo.com/l/?") {
        return None;
    }
    let query = url.split_once('?')?.1;
    for pair in query.split('&') {
        if let Some(val) = pair.strip_prefix("uddg=") {
            let decoded = percent_decode(val);
            if decoded.starts_with("http://") || decoded.starts_with("https://") {
                return Some(decoded);
            }
        }
    }
    None
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn normalize_dot_segments(path: &str) -> String {
    let (path_only, query) = match path.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (path, None),
    };
    let mut stack: Vec<&str> = Vec::new();
    for seg in path_only.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                stack.pop();
            }
            other => stack.push(other),
        }
    }
    let mut out = String::from("/");
    out.push_str(&stack.join("/"));
    if path_only.ends_with('/') && !out.ends_with('/') {
        out.push('/');
    }
    if let Some(q) = query {
        out.push('?');
        out.push_str(q);
    }
    out
}

/// Extract lowercase hostname from a URL string.
pub fn extract_host(url: &str) -> Option<String> {
    ParsedUrl::parse(url).map(|p| p.host)
}

/// Sites that strictly require a full JS/video/WebGL engine to be usable.
const FULL_ENGINE_DOMAINS: &[&str] = &[
    "google.com",
    "google.co.th",
    "youtube.com",
    "youtu.be",
    "music.youtube.com",
    "twitch.tv",
    "netflix.com",
    "spotify.com",
    "mail.google.com",
    "docs.google.com",
    "drive.google.com",
    "maps.google.com",
    "meet.google.com",
    "calendar.google.com",
    "discord.com",
    "x.com",
    "twitter.com",
    "facebook.com",
    "messenger.com",
    "instagram.com",
    "tiktok.com",
    "shopee.co.th",
    "lazada.co.th",
    "figma.com",
    "notion.so",
    "chatgpt.com",
    "chat.openai.com",
    "claude.ai",
    "gemini.google.com",
    "web.whatsapp.com",
    "web.telegram.org",
    "line.me",
    "canva.com",
    "trello.com",
    "linear.app",
    "vercel.com",
];

pub fn recommends_full_engine(url: &str) -> bool {
    let Some(host) = extract_host(url) else {
        return false;
    };
    FULL_ENGINE_DOMAINS
        .iter()
        .any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_url() {
        let p = ParsedUrl::parse("https://Example.COM:8443/a/b?x=1#frag").unwrap();
        assert_eq!(p.scheme, "https");
        assert_eq!(p.host, "example.com");
        assert_eq!(p.port, 8443);
        assert_eq!(p.path_and_query, "/a/b?x=1");
    }

    #[test]
    fn test_omnibox_normalization() {
        assert_eq!(normalize_omnibox_input("github.com", true), "https://github.com");
        assert_eq!(normalize_omnibox_input("localhost:3000", true), "http://localhost:3000");
        assert_eq!(
            normalize_omnibox_input("rust browser", true),
            "https://lite.duckduckgo.com/lite/?q=rust+browser"
        );
        assert_eq!(
            normalize_omnibox_input("rust browser", false),
            "https://duckduckgo.com/?q=rust+browser"
        );
    }

    #[test]
    fn test_resolve_href() {
        assert_eq!(
            resolve_href("https://en.wikipedia.org/wiki/Rust", "/wiki/Cargo").as_deref(),
            Some("https://en.wikipedia.org/wiki/Cargo")
        );
        assert_eq!(
            resolve_href("https://example.com/a/b/c.html", "../d.html").as_deref(),
            Some("https://example.com/a/d.html")
        );
        assert_eq!(
            resolve_href(
                "https://lite.duckduckgo.com/lite/",
                "//duckduckgo.com/l/?uddg=https%3A%2F%2Fwww.rust-lang.org%2F&rut=abc"
            )
            .as_deref(),
            Some("https://www.rust-lang.org/")
        );
        assert_eq!(resolve_href("https://example.com/", "javascript:void(0)"), None);
    }

    #[test]
    fn test_recommends_full_engine() {
        assert!(recommends_full_engine("https://www.youtube.com/watch?v=123"));
        assert!(!recommends_full_engine("https://en.wikipedia.org/wiki/Rust"));
    }
}
