/// Pure-Rust streaming HTML5 parser & semantic document builder for Ferro's Lite Engine.
/// Zero external crates, tiny memory footprint, Thai/Unicode entity support, clickable links & forms.

use crate::storage::{Bookmark, HistoryEntry};
use crate::url_util::resolve_href;

#[derive(Debug, Clone)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub href: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BannerAction {
    SwitchToFull,
}

#[derive(Debug, Clone)]
pub struct ShortcutTile {
    pub badge: String,
    pub label: String,
    pub url: String,
    pub color: (u8, u8, u8),
}

#[derive(Debug, Clone)]
pub enum Block {
    ChromeHero {
        subtitle: String,
    },
    ShortcutGrid {
        tiles: Vec<ShortcutTile>,
    },
    Heading { level: u8, spans: Vec<Span> },
    Paragraph { spans: Vec<Span> },
    ListItem { bullet: String, spans: Vec<Span> },
    Quote { spans: Vec<Span> },
    CodeBlock { text: String },
    Image { src: String, alt: String, width: u32, height: u32 },
    Divider,
    SearchForm {
        action_url: String,
        param_name: String,
        placeholder: String,
        button_label: String,
    },
    ActionBanner {
        message: String,
        button_label: String,
        action: BannerAction,
    },
    /// One organic result of a search engine results page (see `search_results`).
    SearchResult {
        url: String,
        title: String,
        site: String,
        snippet: String,
    },
}

impl Block {
    /// Plain blocks for renderers without a result card: title link, snippet, site line.
    pub fn search_result_fallback(url: &str, title: &str, site: &str, snippet: &str) -> Vec<Block> {
        let span = |text: &str, href: Option<String>| Span {
            text: text.to_string(),
            bold: false,
            italic: false,
            code: false,
            href,
        };
        let mut out = vec![Block::Heading { level: 3, spans: vec![span(title, Some(url.to_string()))] }];
        if !snippet.is_empty() {
            out.push(Block::Paragraph { spans: vec![span(snippet, None)] });
        }
        out.push(Block::Paragraph { spans: vec![span(site, None)] });
        out
    }
}

#[derive(Debug, Clone)]
pub struct Document {
    pub url: String,
    pub title: String,
    pub blocks: Vec<Block>,
    pub load_ms: u64,
    pub bytes_read: usize,
    pub status_code: u32,
}

impl Document {
    pub fn loading(url: &str) -> Self {
        Self {
            url: url.to_string(),
            title: format!("Loading {url}..."),
            blocks: vec![
                Block::Heading {
                    level: 2,
                    spans: vec![plain_span("Loading...")],
                },
                Block::Paragraph {
                    spans: vec![plain_span(url)],
                },
            ],
            load_ms: 0,
            bytes_read: 0,
            status_code: 0,
        }
    }

    pub fn error_page(url: &str, err: &str) -> Self {
        Self {
            url: url.to_string(),
            title: "Page Load Error".to_string(),
            blocks: vec![
                Block::Heading {
                    level: 1,
                    spans: vec![plain_span("Unable to load page in Lite Mode")],
                },
                Block::Paragraph {
                    spans: vec![plain_span(&format!("URL: {url}"))],
                },
                Block::CodeBlock {
                    text: err.to_string(),
                },
                Block::ActionBanner {
                    message: "Try opening this page in Full WebView2 Engine (supports JS, TLS edge cases, and complex apps).".to_string(),
                    button_label: "Open in Full Mode".to_string(),
                    action: BannerAction::SwitchToFull,
                },
            ],
            load_ms: 0,
            bytes_read: 0,
            status_code: 0,
        }
    }

    pub fn home_page(bookmarks: &[Bookmark]) -> Self {
        // Palette inspired by Google Chrome New Tab shortcut circles
        const TILE_COLORS: &[(u8, u8, u8)] = &[
            (66, 133, 244),  // Google Blue
            (234, 67, 53),   // Google Red
            (52, 168, 83),   // Google Green
            (251, 188, 5),   // Google Yellow
            (138, 180, 248), // Soft Blue
            (174, 129, 255), // Violet
            (255, 112, 67),  // Orange
            (38, 166, 154),  // Teal
        ];

        let tiles = vec![
            ShortcutTile {
                badge: "G".into(),
                label: "Google".into(),
                url: "https://www.google.com/".into(),
                color: (66, 133, 244),
            },
            ShortcutTile {
                badge: "▶".into(),
                label: "YouTube".into(),
                url: "https://www.youtube.com/".into(),
                color: (234, 67, 53),
            },
            ShortcutTile {
                badge: "W".into(),
                label: "Wikipedia".into(),
                url: "https://th.wikipedia.org/".into(),
                color: (95, 99, 104),
            },
            ShortcutTile {
                badge: "D".into(),
                label: "DuckDuckGo".into(),
                url: "https://lite.duckduckgo.com/lite/".into(),
                color: (222, 88, 51),
            },
            ShortcutTile {
                badge: "GH".into(),
                label: "GitHub".into(),
                url: "https://github.com/".into(),
                color: (48, 54, 61),
            },
            ShortcutTile {
                badge: "R".into(),
                label: "Rust Lang".into(),
                url: "https://www.rust-lang.org/".into(),
                color: (247, 76, 0),
            },
            ShortcutTile {
                badge: "★".into(),
                label: "Bookmarks".into(),
                url: "ferro://bookmarks".into(),
                color: (251, 188, 5),
            },
            ShortcutTile {
                badge: "🕘".into(),
                label: "History".into(),
                url: "ferro://history".into(),
                color: (52, 168, 83),
            },
        ];

        // Keep a symmetric 4x2 Chrome New Tab grid (up to 8 tiles, no scrollbar needed)
        let _ = (bookmarks, TILE_COLORS);

        let blocks = vec![
            Block::ChromeHero {
                subtitle: "Ultra-Light Rust Browser  •  Lite Engine (~5–22 MB RAM) + Full WebView2".into(),
            },
            Block::SearchForm {
                action_url: "https://lite.duckduckgo.com/lite/".to_string(),
                param_name: "q".to_string(),
                placeholder: "Search DuckDuckGo Lite or type a URL (Ctrl+L)".to_string(),
                button_label: "Search".to_string(),
            },
            Block::ShortcutGrid { tiles },
        ];

        Self {
            url: "ferro://home".to_string(),
            title: "New Tab".to_string(),
            blocks,
            load_ms: 0,
            bytes_read: 0,
            status_code: 200,
        }
    }

    pub fn bookmarks_page(bookmarks: &[Bookmark]) -> Self {
        let mut blocks = vec![
            Block::Heading {
                level: 1,
                spans: vec![plain_span("Bookmarks")],
            },
            Block::Paragraph {
                spans: vec![link_span("← Back to Ferro Home", "ferro://home")],
            },
            Block::Divider,
        ];
        if bookmarks.is_empty() {
            blocks.push(Block::Paragraph {
                spans: vec![plain_span("No bookmarks yet. Press Ctrl+D or click ★ on any page.")],
            });
        } else {
            for bm in bookmarks {
                blocks.push(Block::ListItem {
                    bullet: "★".into(),
                    spans: vec![
                        link_span(&bm.title, &bm.url),
                        plain_span(&format!("  ({})", bm.url)),
                    ],
                });
            }
        }
        Self {
            url: "ferro://bookmarks".into(),
            title: "Bookmarks".into(),
            blocks,
            load_ms: 0,
            bytes_read: 0,
            status_code: 200,
        }
    }

    pub fn history_page(history: &[HistoryEntry]) -> Self {
        let mut blocks = vec![
            Block::Heading {
                level: 1,
                spans: vec![plain_span("Browsing History")],
            },
            Block::Paragraph {
                spans: vec![link_span("← Back to Ferro Home", "ferro://home")],
            },
            Block::Divider,
        ];
        if history.is_empty() {
            blocks.push(Block::Paragraph {
                spans: vec![plain_span("No browsing history recorded yet.")],
            });
        } else {
            for item in history.iter().take(100) {
                blocks.push(Block::ListItem {
                    bullet: "•".into(),
                    spans: vec![
                        link_span(&item.title, &item.url),
                        plain_span(&format!("  —  {}", item.url)),
                    ],
                });
            }
        }
        Self {
            url: "ferro://history".into(),
            title: "History".into(),
            blocks,
            load_ms: 0,
            bytes_read: 0,
            status_code: 200,
        }
    }

    pub fn about_page() -> Self {
        Self {
            url: "ferro://about".into(),
            title: "About Ferro Browser".into(),
            blocks: vec![
                Block::Heading {
                    level: 1,
                    spans: vec![plain_span("About Ferro Browser v0.1")],
                },
                Block::Paragraph {
                    spans: vec![link_span("← Back to Ferro Home", "ferro://home")],
                },
                Block::Divider,
                Block::ListItem {
                    bullet: "⚡".into(),
                    spans: vec![plain_span("Lite Engine: 100% Native Rust + WinHTTP + Win32 GDI. Uses ~12-35 MB total RAM with zero background browser processes.")],
                },
                Block::ListItem {
                    bullet: "🌐".into(),
                    spans: vec![plain_span("Full Engine: Lazy shared WebView2 with low-end-device mode, V8 heap cap, native Rust Ad/Tracker Blocker, instant TrySuspend, and auto-hibernating tabs.")],
                },
                Block::ListItem {
                    bullet: "💾".into(),
                    spans: vec![plain_span("Disk Budget: Release binary < 5 MB + capped 16 MB disk cache / 8 MB media cache + auto-pruning at 55 MB to stay strictly under 100 MB.")],
                },
            ],
            load_ms: 0,
            bytes_read: 0,
            status_code: 200,
        }
    }
}

fn plain_span(text: &str) -> Span {
    Span {
        text: text.to_string(),
        bold: false,
        italic: false,
        code: false,
        href: None,
    }
}

fn link_span(text: &str, href: &str) -> Span {
    Span {
        text: text.to_string(),
        bold: false,
        italic: false,
        code: false,
        href: Some(href.to_string()),
    }
}

/// Parse HTML or plain text into a clean semantic Document.
pub fn parse_html(url: &str, html: &str, content_type: &str, status_code: u32, load_ms: u64, bytes_read: usize) -> Document {
    if content_type.to_ascii_lowercase().starts_with("text/plain")
        || content_type.to_ascii_lowercase().contains("json")
    {
        return Document {
            url: url.to_string(),
            title: url.to_string(),
            blocks: vec![Block::CodeBlock {
                text: html.chars().take(120_000).collect(),
            }],
            load_ms,
            bytes_read,
            status_code,
        };
    }

    let mut parser = HtmlParser::new(url, true);
    parser.parse(html);
    // Safety net: unbalanced boilerplate tags must never blank a page.
    if parser.skipped_boilerplate && !parser.has_content() {
        parser = HtmlParser::new(url, false);
        parser.parse(html);
    }
    let mut doc = parser.finish(status_code, load_ms, bytes_read);
    let results = search_results(url, html);
    if !results.is_empty() {
        // A results page: keep its search box, replace the rest (filters, region lists, ads)
        // with one card per result.
        let mut blocks: Vec<Block> = doc
            .blocks
            .drain(..)
            .filter(|b| matches!(b, Block::SearchForm { .. }))
            .take(1)
            .collect();
        blocks.extend(results);
        doc.blocks = blocks;
    }
    doc
}

/// Organic results of DuckDuckGo Lite (`lite.duckduckgo.com/lite`), ads skipped. Each result
/// is an `<a class='result-link'>` followed by a `result-snippet` cell and a `link-text` span.
/// Returns nothing for any other page.
pub fn search_results(page_url: &str, html: &str) -> Vec<Block> {
    let host = crate::url_util::extract_host(page_url).unwrap_or_default();
    if !(host == "lite.duckduckgo.com" || (host.ends_with("duckduckgo.com") && page_url.contains("/lite"))) {
        return Vec::new();
    }
    let lower = html.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(rel) = lower[pos..].find("result-link") {
        let class_at = pos + rel;
        pos = class_at + "result-link".len();
        // The enclosing <a ...> tag.
        let Some(tag_start) = lower[..class_at].rfind("<a") else { continue };
        let Some(tag_end_rel) = lower[class_at..].find('>') else { break };
        let tag_end = class_at + tag_end_rel;
        if lower[tag_start..tag_end].contains("result-sponsored") {
            continue;
        }
        // Ads sit in rows marked result-sponsored just before the link.
        let row_from = lower[..tag_start].rfind("<tr").unwrap_or(tag_start);
        if lower[row_from..tag_start].contains("result-sponsored") {
            continue;
        }
        let Some(href) = extract_attr(&html[tag_start + 2..tag_end], "href") else { continue };
        let Some(url) = resolve_href(page_url, &decode_entities(&href)).map(|u| unwrap_ddg_redirect(&u)) else {
            continue;
        };
        if crate::url_util::extract_host(&url).is_some_and(|h| h.ends_with("duckduckgo.com")) {
            continue; // ad redirects (y.js) and internal links
        }
        let Some(close_rel) = lower[tag_end..].find("</a>") else { break };
        let title = text_of(&html[tag_end + 1..tag_end + close_rel]);
        pos = tag_end + close_rel;
        // Snippet: the next result-snippet cell before the next result.
        let next = lower[pos..].find("result-link").map_or(lower.len(), |r| pos + r);
        let snippet = lower[pos..next]
            .find("result-snippet")
            .and_then(|r| {
                let at = pos + r;
                let open = at + lower[at..].find('>')? + 1;
                let close = open + lower[open..].find("</td>")?;
                Some(text_of(&html[open..close]))
            })
            .unwrap_or_default();
        if title.is_empty() {
            continue;
        }
        let site = crate::url_util::extract_host(&url)
            .map(|h| h.trim_start_matches("www.").to_string())
            .unwrap_or_default();
        out.push(Block::SearchResult { url, title, site, snippet });
        if out.len() >= 50 {
            break;
        }
    }
    out
}

/// `//duckduckgo.com/l/?uddg=<encoded target>&rut=...` -> the target.
fn unwrap_ddg_redirect(url: &str) -> String {
    if !url.contains("duckduckgo.com/l/") {
        return url.to_string();
    }
    url.split(['?', '&'])
        .find_map(|kv| kv.strip_prefix("uddg="))
        .map(percent_decode)
        .unwrap_or_else(|| url.to_string())
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() && s.is_char_boundary(i + 1) && s.is_char_boundary(i + 3) {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Visible text of an HTML fragment: tags dropped, entities decoded, whitespace collapsed.
fn text_of(fragment: &str) -> String {
    let mut raw = String::with_capacity(fragment.len());
    let mut in_tag = false;
    for c in fragment.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => raw.push(c),
            _ => {}
        }
    }
    decode_entities(&raw).split_whitespace().collect::<Vec<_>>().join(" ")
}

const MAX_IMAGES: usize = 60;

fn is_boiler_role(attrs: &str) -> bool {
    extract_attr(attrs, "role").is_some_and(|r| {
        r.split_ascii_whitespace().any(|t| {
            matches!(t.to_ascii_lowercase().as_str(), "navigation" | "complementary" | "contentinfo")
        })
    })
}

fn first_srcset_url(srcset: &str) -> Option<String> {
    srcset
        .split(',')
        .filter_map(|c| c.split_whitespace().next())
        .find(|u| !u.is_empty())
        .map(str::to_string)
}

struct HtmlParser {
    base_url: String,
    title: String,
    blocks: Vec<Block>,
    cur_spans: Vec<Span>,
    cur_heading: Option<u8>,
    in_title: bool,
    in_pre: bool,
    pre_buf: String,
    in_quote: bool,
    in_li: bool,
    bold_depth: usize,
    italic_depth: usize,
    code_depth: usize,
    href_stack: Vec<String>,
    skip_tag: Option<String>,
    skip_boilerplate: bool,
    boiler_tag: Option<String>,
    boiler_depth: usize,
    skipped_boilerplate: bool,
    image_count: usize,
    saw_js_required_hint: bool,
    total_text_chars: usize,
    // Simple form capture for search boxes (e.g., DuckDuckGo Lite, Wikipedia)
    cur_form_action: Option<String>,
    captured_form: bool,
}

impl HtmlParser {
    fn new(base_url: &str, skip_boilerplate: bool) -> Self {
        Self {
            base_url: base_url.to_string(),
            title: String::new(),
            blocks: Vec::new(),
            cur_spans: Vec::new(),
            cur_heading: None,
            in_title: false,
            in_pre: false,
            pre_buf: String::new(),
            in_quote: false,
            in_li: false,
            bold_depth: 0,
            italic_depth: 0,
            code_depth: 0,
            href_stack: Vec::new(),
            skip_tag: None,
            skip_boilerplate,
            boiler_tag: None,
            boiler_depth: 0,
            skipped_boilerplate: false,
            image_count: 0,
            saw_js_required_hint: false,
            total_text_chars: 0,
            cur_form_action: None,
            captured_form: false,
        }
    }

    fn parse(&mut self, input: &str) {
        let bytes = input.as_bytes();
        let mut i = 0;
        let len = bytes.len();

        while i < len {
            if bytes[i] == b'<' {
                // Comment
                if input[i..].starts_with("<!--") {
                    if let Some(end) = input[i + 4..].find("-->") {
                        i += 4 + end + 3;
                    } else {
                        break;
                    }
                    continue;
                }
                // DOCTYPE or processing instruction
                if input[i..].starts_with("<!") || input[i..].starts_with("<?") {
                    if let Some(end) = input[i..].find('>') {
                        i += end + 1;
                    } else {
                        break;
                    }
                    continue;
                }

                // Find closing '>' respecting quotes
                let tag_end = find_tag_end(input, i + 1);
                let Some(end_idx) = tag_end else {
                    break;
                };
                let raw_tag = &input[i + 1..end_idx];
                i = end_idx + 1;
                self.handle_tag(raw_tag);
            } else {
                let next_lt = input[i..].find('<').map(|p| i + p).unwrap_or(len);
                let raw_text = &input[i..next_lt];
                i = next_lt;
                self.handle_text(raw_text);
            }
        }

        self.flush_block();
    }

    fn has_content(&self) -> bool {
        self.blocks.iter().any(|b| {
            matches!(
                b,
                Block::Heading { .. }
                    | Block::Paragraph { .. }
                    | Block::ListItem { .. }
                    | Block::Quote { .. }
                    | Block::CodeBlock { .. }
                    | Block::Image { .. }
            )
        })
    }

    fn handle_tag(&mut self, raw_tag: &str) {
        let trimmed = raw_tag.trim();
        if trimmed.is_empty() {
            return;
        }
        let is_closing = trimmed.starts_with('/');
        let body = if is_closing {
            trimmed[1..].trim()
        } else {
            trimmed.trim_end_matches('/').trim()
        };

        let mut parts = body.splitn(2, |c: char| c.is_ascii_whitespace() || c == '/');
        let tag_name = parts.next().unwrap_or("").to_ascii_lowercase();
        let attrs_str = parts.next().unwrap_or("");

        // Inside skipped raw-text container (<script>, <style>, <svg>, <template>, <noscript>)
        if let Some(ref skipping) = self.skip_tag {
            if is_closing && &tag_name == skipping {
                self.skip_tag = None;
            }
            return;
        }

        // Boilerplate regions (nav/aside/footer/role=...): nesting-aware skip.
        if self.skip_boilerplate {
            let self_closing = trimmed.ends_with('/');
            if let Some(ref btag) = self.boiler_tag {
                if &tag_name == btag {
                    if is_closing {
                        self.boiler_depth -= 1;
                        if self.boiler_depth == 0 {
                            self.boiler_tag = None;
                        }
                    } else if !self_closing {
                        self.boiler_depth += 1;
                    }
                } else if !is_closing && matches!(tag_name.as_str(), "script" | "style" | "svg" | "template" | "iframe" | "canvas" | "noscript" | "select" | "datalist") {
                    self.skip_tag = Some(tag_name);
                }
                return;
            }
            if !is_closing
                && !self_closing
                && (matches!(tag_name.as_str(), "nav" | "aside" | "footer") || is_boiler_role(attrs_str))
            {
                self.flush_block();
                self.skipped_boilerplate = true;
                self.boiler_tag = Some(tag_name);
                self.boiler_depth = 1;
                return;
            }
        }

        if is_closing {
            match tag_name.as_str() {
                "title" => self.in_title = false,
                "pre" => {
                    if self.in_pre {
                        self.in_pre = false;
                        let code = self.pre_buf.trim().to_string();
                        self.pre_buf.clear();
                        if !code.is_empty() {
                            self.blocks.push(Block::CodeBlock { text: code });
                        }
                    }
                }
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                    self.flush_block();
                    self.cur_heading = None;
                }
                "p" | "div" | "section" | "article" | "main" | "header" | "footer" | "tr" | "table" => {
                    self.flush_block();
                }
                "blockquote" => {
                    self.flush_block();
                    self.in_quote = false;
                }
                "li" => {
                    self.flush_block();
                    self.in_li = false;
                }
                "b" | "strong" => self.bold_depth = self.bold_depth.saturating_sub(1),
                "i" | "em" => self.italic_depth = self.italic_depth.saturating_sub(1),
                "code" | "kbd" | "samp" => self.code_depth = self.code_depth.saturating_sub(1),
                "a" => {
                    self.href_stack.pop();
                }
                "form" => {
                    self.cur_form_action = None;
                }
                _ => {}
            }
            return;
        }

        // Opening tag
        match tag_name.as_str() {
            // select/datalist: option lists (regions, sort orders) are form widgets, not content.
            "script" | "style" | "svg" | "template" | "iframe" | "canvas" | "select" | "datalist" => {
                self.skip_tag = Some(tag_name);
            }
            "noscript" => {
                self.saw_js_required_hint = true;
                self.skip_tag = Some(tag_name);
            }
            "title" => {
                self.in_title = true;
                self.title.clear();
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush_block();
                self.cur_heading = tag_name.as_bytes()[1].checked_sub(b'0');
            }
            "p" | "div" | "section" | "article" | "main" | "header" | "footer" | "tr" => {
                self.flush_block();
            }
            "blockquote" => {
                self.flush_block();
                self.in_quote = true;
            }
            "li" => {
                self.flush_block();
                self.in_li = true;
            }
            "pre" => {
                self.flush_block();
                self.in_pre = true;
                self.pre_buf.clear();
            }
            "hr" => {
                self.flush_block();
                self.blocks.push(Block::Divider);
            }
            "br" => {
                if self.in_pre {
                    self.pre_buf.push('\n');
                } else {
                    self.flush_block();
                }
            }
            "b" | "strong" => self.bold_depth += 1,
            "i" | "em" => self.italic_depth += 1,
            "code" | "kbd" | "samp" => self.code_depth += 1,
            "a" => {
                if let Some(href) = extract_attr(attrs_str, "href") {
                    if let Some(resolved) = resolve_href(&self.base_url, &decode_entities(&href)) {
                        self.href_stack.push(resolved);
                    } else {
                        self.href_stack.push(String::new());
                    }
                } else {
                    self.href_stack.push(String::new());
                }
            }
            "img" => {
                let alt = extract_attr(attrs_str, "alt")
                    .map(|a| decode_entities(&a).trim().to_string())
                    .unwrap_or_default();
                let raw_src = extract_attr(attrs_str, "src")
                    .filter(|v| !v.trim().is_empty())
                    .or_else(|| extract_attr(attrs_str, "data-src").filter(|v| !v.trim().is_empty()))
                    .or_else(|| extract_attr(attrs_str, "srcset").and_then(|v| first_srcset_url(&v)))
                    .or_else(|| extract_attr(attrs_str, "data-srcset").and_then(|v| first_srcset_url(&v)));
                let dim = |n: &str| extract_attr(attrs_str, n).and_then(|v| v.trim().trim_end_matches("px").trim().parse::<u32>().ok());
                let (w, h) = (dim("width"), dim("height"));
                let tiny = matches!((w, h), (Some(w), Some(h)) if w < 48 && h < 48);
                let src = raw_src
                    .map(|v| decode_entities(&v))
                    .filter(|v| !v.trim().to_ascii_lowercase().starts_with("data:"))
                    .and_then(|v| resolve_href(&self.base_url, &v))
                    .filter(|v| {
                        let path = v.split(['?', '#']).next().unwrap_or("");
                        !path.to_ascii_lowercase().ends_with(".svg")
                    });
                match src {
                    Some(src) => {
                        if !tiny && self.image_count < MAX_IMAGES && self.blocks.len() <= 1500 {
                            self.flush_block();
                            self.image_count += 1;
                            self.blocks.push(Block::Image {
                                src,
                                alt: alt.chars().take(300).collect(),
                                width: w.unwrap_or(0),
                                height: h.unwrap_or(0),
                            });
                        }
                    }
                    None => {
                        if !alt.is_empty() && alt.len() <= 80 {
                            self.push_span(&format!("[img: {alt}] "));
                        }
                    }
                }
            }
            "form" => {
                let action = extract_attr(attrs_str, "action")
                    .map(|a| decode_entities(&a))
                    .and_then(|a| resolve_href(&self.base_url, &a))
                    .unwrap_or_else(|| self.base_url.clone());
                self.cur_form_action = Some(action);
            }
            "input" => {
                if !self.captured_form {
                    let itype = extract_attr(attrs_str, "type")
                        .unwrap_or_else(|| "text".into())
                        .to_ascii_lowercase();
                    if matches!(itype.as_str(), "text" | "search" | "") {
                        if let Some(name) = extract_attr(attrs_str, "name") {
                            let action_url = self
                                .cur_form_action
                                .clone()
                                .unwrap_or_else(|| self.base_url.clone());
                            let placeholder = extract_attr(attrs_str, "placeholder")
                                .map(|p| decode_entities(&p))
                                .filter(|p| !p.is_empty())
                                .unwrap_or_else(|| format!("Search ({name})..."));
                            self.flush_block();
                            self.blocks.push(Block::SearchForm {
                                action_url,
                                param_name: name,
                                placeholder,
                                button_label: "Go".into(),
                            });
                            self.captured_form = true;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn handle_text(&mut self, raw: &str) {
        if self.skip_tag.is_some() || self.boiler_tag.is_some() {
            return;
        }
        let decoded = decode_entities(raw);
        if self.in_title {
            self.title.push_str(&decoded);
            return;
        }
        if self.in_pre {
            if self.pre_buf.len() < 16_000 {
                self.pre_buf.push_str(&decoded);
            }
            return;
        }
        let collapsed = collapse_ws(&decoded);
        if collapsed.is_empty() {
            return;
        }
        if collapsed == " " && self.cur_spans.is_empty() {
            return;
        }
        self.total_text_chars += collapsed.len();
        self.push_span(&collapsed);
    }

    fn push_span(&mut self, text: &str) {
        if self.blocks.len() > 1500 {
            return; // Protect RAM on pathological pages
        }
        let href = self
            .href_stack
            .last()
            .filter(|h| !h.is_empty())
            .cloned();
        let bold = self.bold_depth > 0;
        let italic = self.italic_depth > 0;
        let code = self.code_depth > 0;

        if let Some(last) = self.cur_spans.last_mut() {
            if last.bold == bold && last.italic == italic && last.code == code && last.href == href {
                if !(last.text.ends_with(' ') && text.starts_with(' ')) {
                    last.text.push_str(text);
                } else {
                    last.text.push_str(&text[1..]);
                }
                return;
            }
        }
        self.cur_spans.push(Span {
            text: text.to_string(),
            bold,
            italic,
            code,
            href,
        });
    }

    fn flush_block(&mut self) {
        if self.cur_spans.is_empty() {
            return;
        }
        // Trim leading/trailing whitespace on block boundaries
        if let Some(first) = self.cur_spans.first_mut() {
            let trimmed = first.text.trim_start().to_string();
            first.text = trimmed;
        }
        if let Some(last) = self.cur_spans.last_mut() {
            let trimmed = last.text.trim_end().to_string();
            last.text = trimmed;
        }
        self.cur_spans.retain(|s| !s.text.is_empty());
        if self.cur_spans.is_empty() {
            return;
        }

        let spans = std::mem::take(&mut self.cur_spans);
        if let Some(level) = self.cur_heading {
            self.blocks.push(Block::Heading { level, spans });
        } else if self.in_quote {
            self.blocks.push(Block::Quote { spans });
        } else if self.in_li {
            self.blocks.push(Block::ListItem {
                bullet: "•".into(),
                spans,
            });
        } else {
            self.blocks.push(Block::Paragraph { spans });
        }
    }

    fn finish(mut self, status_code: u32, load_ms: u64, bytes_read: usize) -> Document {
        let title = collapse_ws(&self.title).trim().to_string();
        let title = if title.is_empty() {
            self.base_url.clone()
        } else {
            title
        };

        // If page looks like a JS SPA shell (very little rendered text + noscript hint), add top banner
        if self.total_text_chars < 180 && (self.saw_js_required_hint || self.blocks.len() < 3) {
            self.blocks.insert(
                0,
                Block::ActionBanner {
                    message: "This site relies on JavaScript for full content. Click to switch this tab to Full WebView2 Engine.".into(),
                    button_label: "Open in Full Mode".into(),
                    action: BannerAction::SwitchToFull,
                },
            );
        }

        Document {
            url: self.base_url,
            title,
            blocks: self.blocks,
            load_ms,
            bytes_read,
            status_code,
        }
    }
}

fn find_tag_end(s: &str, start: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = start;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn extract_attr(attrs: &str, name: &str) -> Option<String> {
    let bytes = attrs.as_bytes();
    let mut i = 0;
    let len = bytes.len();
    while i < len {
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let key_start = i;
        while i < len && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' && bytes[i] != b'/' {
            i += 1;
        }
        let key = &attrs[key_start..i];
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < len && bytes[i] == b'=' {
            i += 1;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            let val = if i < len && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let q = bytes[i];
                i += 1;
                let v_start = i;
                while i < len && bytes[i] != q {
                    i += 1;
                }
                let v = &attrs[v_start..i];
                if i < len {
                    i += 1;
                }
                v
            } else {
                let v_start = i;
                while i < len && !bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                &attrs[v_start..i]
            };
            if key.eq_ignore_ascii_case(name) {
                return Some(val.to_string());
            }
        } else if i < len {
            i += 1;
        }
    }
    None
}

fn collapse_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = false;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out
}

pub fn decode_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut chars = input.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if ch != '&' {
            out.push(ch);
            continue;
        }
        let rest = &input[idx + 1..];
        if let Some(semi) = rest.find(';') {
            if semi > 0 && semi <= 12 {
                let ent = &rest[..semi];
                if let Some(decoded) = decode_single_entity(ent) {
                    out.push(decoded);
                    let target = idx + 1 + semi + 1;
                    while let Some(&(next_i, _)) = chars.peek() {
                        if next_i < target {
                            chars.next();
                        } else {
                            break;
                        }
                    }
                    continue;
                }
            }
        }
        out.push('&');
    }
    out
}

fn decode_single_entity(ent: &str) -> Option<char> {
    if let Some(hex) = ent.strip_prefix("#x").or_else(|| ent.strip_prefix("#X")) {
        return u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
    }
    if let Some(dec) = ent.strip_prefix('#') {
        return dec.parse::<u32>().ok().and_then(char::from_u32);
    }
    match ent {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        "mdash" => Some('—'),
        "ndash" => Some('–'),
        "hellip" => Some('…'),
        "copy" => Some('©'),
        "reg" => Some('®'),
        "trade" => Some('™'),
        "bull" => Some('•'),
        "middot" => Some('·'),
        "laquo" => Some('«'),
        "raquo" => Some('»'),
        "lsquo" => Some('‘'),
        "rsquo" => Some('’'),
        "ldquo" => Some('“'),
        "rdquo" => Some('”'),
        "rarr" => Some('→'),
        "larr" => Some('←'),
        "times" => Some('×'),
        "divide" => Some('÷'),
        "euro" => Some('€'),
        "pound" => Some('£'),
        "yen" => Some('¥'),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_entities_and_thai() {
        assert_eq!(decode_entities("Rust &amp; &#x0E44;&#3607;&#3618; &mdash; fast"), "Rust & ไทย — fast");
    }

    #[test]
    fn test_parse_html_blocks_and_links() {
        let html = r#"<html><head><title>Test &amp; Page</title><script>var x=1;</script></head>
        <body><h1>Hello World</h1><p>Visit <a href="/docs">Docs</a> now.</p>
        <form action="/search"><input type="text" name="q" placeholder="Find"></form></body></html>"#;
        let doc = parse_html("https://example.com/", html, "text/html", 200, 12, html.len());
        assert_eq!(doc.title, "Test & Page");
        assert!(doc.blocks.iter().any(|b| matches!(b, Block::Heading { level: 1, .. })));
        assert!(doc.blocks.iter().any(|b| matches!(b, Block::SearchForm { param_name, .. } if param_name == "q")));
        let has_resolved_link = doc.blocks.iter().any(|b| {
            if let Block::Paragraph { spans } = b {
                spans.iter().any(|s| s.href.as_deref() == Some("https://example.com/docs"))
            } else {
                false
            }
        });
        assert!(has_resolved_link);
    }

    fn parse(html: &str) -> Document {
        parse_html("https://e.com/dir/page", html, "text/html", 200, 1, html.len())
    }
    fn images(doc: &Document) -> Vec<(String, String, u32, u32)> {
        doc.blocks
            .iter()
            .filter_map(|b| match b {
                Block::Image { src, alt, width, height } => Some((src.clone(), alt.clone(), *width, *height)),
                _ => None,
            })
            .collect()
    }
    fn texts(doc: &Document) -> String {
        let mut out = String::new();
        for b in &doc.blocks {
            if let Block::Paragraph { spans } | Block::Heading { spans, .. } | Block::ListItem { spans, .. } = b {
                for s in spans {
                    out.push_str(&s.text);
                }
                out.push('|');
            }
        }
        out
    }

    #[test]
    fn test_image_src_choice_and_resolution() {
        let doc = parse(
            "<p>a<img src='/x.png' alt='A' width=300 height=200>b</p>\
             <img data-src='rel.jpg'><img srcset='/s1.webp 1x, /s2.webp 2x'>\
             <img data-srcset='//cdn.e.com/d.png 2x'>\
             <img src='/p.png?x=1&amp;y=2' width='x'>",
        );
        let imgs = images(&doc);
        assert_eq!(imgs[0], ("https://e.com/x.png".into(), "A".into(), 300, 200));
        assert_eq!(imgs[1].0, "https://e.com/dir/rel.jpg");
        assert_eq!(imgs[2].0, "https://e.com/s1.webp");
        assert_eq!(imgs[3].0, "https://cdn.e.com/d.png");
        assert_eq!(imgs[4], ("https://e.com/p.png?x=1&y=2".into(), "".into(), 0, 0));
        // image splits the paragraph
        assert!(texts(&doc).starts_with("a|b|"));
    }

    #[test]
    fn test_image_skips() {
        let doc = parse(
            "<img src='data:image/png;base64,AAA'><img src='/a.SVG?v=1'><img src='/t.png' width=10 height=10>\
             <img src='/ok.png' width=10><img src='/big.png' width=10 height=100>\
             <p>x</p><img src='data:,x' alt='Logo'>",
        );
        let imgs = images(&doc);
        assert_eq!(imgs.len(), 2);
        assert_eq!(imgs[0].0, "https://e.com/ok.png");
        assert!(texts(&doc).contains("[img: Logo]"));
    }

    #[test]
    fn test_image_cap() {
        let html: String = (0..100).map(|i| format!("<img src='/{i}.png'>")).collect();
        assert_eq!(images(&parse(&html)).len(), 60);
    }

    #[test]
    fn test_boilerplate_skipped_with_nesting() {
        let doc = parse(
            "<nav><nav>inner</nav>still nav<img src='/n.png'></nav><p>Main one</p>\
             <div role='navigation'><div>a</div><div><div>b</div></div>menu</div>\
             <aside>side<aside>x</aside>side2</aside><footer><script>var a='</footer>';</script>foot</footer>\
             <div role=contentinfo>ci</div><div role='complementary extra'>co</div><nav/><p>Main two</p>",
        );
        assert_eq!(texts(&doc), "Main one|Main two|");
        assert!(images(&doc).is_empty());
    }

    #[test]
    fn test_boilerplate_fallback_on_unbalanced_nav() {
        let doc = parse("<nav><p>All the content</p><p>more</p>");
        assert!(texts(&doc).contains("All the content"));
    }

    #[test]
    fn test_select_options_are_not_content() {
        let html = r#"<html><body><form><select name="kl"><option>All Regions</option><option>Thailand (en)</option></select></form><p>Result text</p></body></html>"#;
        let doc = parse_html("https://lite.duckduckgo.com/lite/", html, "text/html", 200, 0, 0);
        let text = format!("{:?}", doc.blocks);
        assert!(!text.contains("All Regions"), "{text}");
        assert!(text.contains("Result text"), "{text}");
    }


    #[test]
    fn test_ddg_lite_results() {
        let html = r#"<html><body><form action="/lite/"><input name="q" value="22"><select name="kl"><option>All Regions</option></select></form>
<table>
<tr class="result-sponsored"><td>1.</td><td><a rel="nofollow" href="https://duckduckgo.com/y.js?ad=1" class='result-link'>Buy stuff</a></td></tr>
<tr><td valign="top">1.&nbsp;</td><td><a rel="nofollow" href="https://www.youtube.com/watch?v=AgFeZr5ptV8" class='result-link'>Taylor Swift - 22 - <b>YouTube</b></a></td></tr>
<tr><td>&nbsp;</td><td class='result-snippet'>Music video by Taylor Swift performing <b>22</b>. &amp; more</td></tr>
<tr><td>&nbsp;</td><td><span class='link-text'>m.youtube.com/watch?v=AgFeZr5ptV8</span></td></tr>
<tr><td valign="top">2.&nbsp;</td><td><a rel="nofollow" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fth.wiktionary.org%2Fwiki%2F%E0%B8%B2&amp;rut=x" class='result-link'>า - วิกิพจนานุกรม</a></td></tr>
<tr><td>&nbsp;</td><td class='result-snippet'>ลากข้าง; สระที่ออกเสียง อา</td></tr>
</table></body></html>"#;
        let doc = parse_html("https://lite.duckduckgo.com/lite/?q=22", html, "text/html", 200, 0, 0);
        let results: Vec<_> = doc
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::SearchResult { url, title, site, snippet } => Some((url.clone(), title.clone(), site.clone(), snippet.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(results.len(), 2, "{:?}", doc.blocks);
        assert_eq!(results[0].0, "https://www.youtube.com/watch?v=AgFeZr5ptV8");
        assert_eq!(results[0].1, "Taylor Swift - 22 - YouTube");
        assert_eq!(results[0].2, "youtube.com");
        assert_eq!(results[0].3, "Music video by Taylor Swift performing 22. & more");
        assert_eq!(results[1].0, "https://th.wiktionary.org/wiki/า");
        assert_eq!(results[1].2, "th.wiktionary.org");
        assert!(matches!(doc.blocks[0], Block::SearchForm { .. }), "search box first");
        assert!(!format!("{:?}", doc.blocks).contains("All Regions"));
        // Other sites are untouched.
        assert!(search_results("https://example.com/", html).is_empty());
    }

}
