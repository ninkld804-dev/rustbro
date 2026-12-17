//! JNI bridge for the Android shell (`dev.ferro.browser.Native`).
//! Java fetches with the OS network stack (system TLS, certificates and proxy, no second TLS
//! stack in RAM); Rust decodes, parses and flattens the page into one string per crossing.
//!
//! Page format: records split by U+001E, fields by U+001F. The first record is
//! `T title url status load_ms bytes`; then one record per block:
//! `H level spans…`, `P spans…`, `L spans…`, `Q spans…`, `C text`, `D`,
//! `S action param placeholder`, `B message`. A span is three fields: flags (`b`, `i`, `c`),
//! href (empty if none) and text. Separator chars inside page text become spaces.

use ferro_core::html::{self, Block, Document, Span};
use ferro_core::{adblock, charset, url_util};
use jni::JNIEnv;
use jni::objects::{JByteArray, JClass, JString};
use jni::sys::{JNI_FALSE, JNI_TRUE, jboolean, jint, jlong, jstring};

const RS: char = '\u{1e}';
const US: char = '\u{1f}';

#[derive(Default)]
struct Enc(String);

impl Enc {
    fn rec(&mut self, kind: &str) {
        if !self.0.is_empty() {
            self.0.push(RS);
        }
        self.0.push_str(kind);
    }

    fn field(&mut self, value: &str) {
        self.0.push(US);
        self.0.extend(
            value
                .chars()
                .map(|c| if c == RS || c == US { ' ' } else { c }),
        );
    }

    fn spans(&mut self, spans: &[Span]) {
        for s in spans {
            let flags: String = [(s.bold, 'b'), (s.italic, 'i'), (s.code, 'c')]
                .iter()
                .filter_map(|&(on, f)| on.then_some(f))
                .collect();
            self.field(&flags);
            self.field(s.href.as_deref().unwrap_or(""));
            self.field(&s.text);
        }
    }
}

fn encode(doc: &Document) -> String {
    let mut e = Enc::default();
    e.rec("T");
    e.field(&doc.title);
    e.field(&doc.url);
    e.field(&doc.status_code.to_string());
    e.field(&doc.load_ms.to_string());
    e.field(&doc.bytes_read.to_string());
    for block in &doc.blocks {
        match block {
            Block::Heading { level, spans } => {
                e.rec("H");
                e.field(&level.to_string());
                e.spans(spans);
            }
            Block::Paragraph { spans } => {
                e.rec("P");
                e.spans(spans);
            }
            Block::ListItem { spans, .. } => {
                e.rec("L");
                e.spans(spans);
            }
            Block::Quote { spans } => {
                e.rec("Q");
                e.spans(spans);
            }
            Block::CodeBlock { text } => {
                e.rec("C");
                e.field(text);
            }
            Block::SearchResult { url, title, site, snippet } => {
                e.rec("R");
                e.field(url);
                e.field(title);
                e.field(site);
                e.field(snippet);
            }
            Block::Image {
                src,
                alt,
                width,
                height,
            } => {
                e.rec("I");
                e.field(src);
                e.field(alt);
                e.field(&width.to_string());
                e.field(&height.to_string());
            }
            Block::Divider => e.rec("D"),
            Block::SearchForm {
                action_url,
                param_name,
                placeholder,
                ..
            } => {
                e.rec("S");
                e.field(action_url);
                e.field(param_name);
                e.field(placeholder);
            }
            Block::ActionBanner { message, .. } => {
                e.rec("B");
                e.field(message);
            }
            // Home-page blocks reuse the plain record kinds so Java only renders five shapes.
            Block::ChromeHero { subtitle } => {
                e.rec("H");
                e.field("1");
                e.spans(&[plain("Ferro")]);
                e.rec("P");
                e.spans(&[plain(subtitle)]);
            }
            Block::ShortcutGrid { tiles } => {
                for t in tiles {
                    e.rec("L");
                    e.spans(&[Span {
                        href: Some(t.url.clone()),
                        ..plain(&t.label)
                    }]);
                }
            }
        }
    }
    e.0
}

fn plain(text: &str) -> Span {
    Span {
        text: text.to_string(),
        bold: false,
        italic: false,
        code: false,
        href: None,
    }
}

fn arg(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(Into::into).unwrap_or_default()
}

/// Returns null only if the JVM cannot allocate the string; Java then sees an OutOfMemoryError.
fn ret(env: &mut JNIEnv, s: &str) -> jstring {
    env.new_string(s)
        .map(|j| j.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

fn flag(b: bool) -> jboolean {
    if b { JNI_TRUE } else { JNI_FALSE }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_ferro_browser_Native_parse<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    url: JString<'l>,
    body: JByteArray<'l>,
    content_type: JString<'l>,
    status: jint,
    elapsed_ms: jlong,
) -> jstring {
    let url = arg(&mut env, &url);
    let content_type = arg(&mut env, &content_type);
    let bytes = env.convert_byte_array(&body).unwrap_or_default();
    let text = charset::decode_body(&bytes, &content_type);
    let doc = html::parse_html(
        &url,
        &text,
        &content_type,
        status as u32,
        elapsed_ms.max(0) as u64,
        bytes.len(),
    );
    ret(&mut env, &encode(&doc))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_ferro_browser_Native_home<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
) -> jstring {
    ret(&mut env, &encode(&android_home()))
}

/// The shared home page, minus what the Android shell lacks: keyboard hints, WebView2 wording
/// and the `ferro://bookmarks` / `ferro://history` tiles (no bookmarks or history on Android yet).
fn android_home() -> Document {
    let mut doc = Document::home_page(&[]);
    for block in &mut doc.blocks {
        match block {
            Block::ChromeHero { subtitle } => {
                *subtitle = "Ultra-light Rust browser  •  Lite engine + Full WebView".into()
            }
            Block::ShortcutGrid { tiles } => tiles.retain(|t| !t.url.starts_with("ferro://")),
            Block::SearchForm { placeholder, .. } => {
                *placeholder = placeholder.replace(" (Ctrl+L)", "")
            }
            _ => {}
        }
    }
    doc
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_ferro_browser_Native_errorPage<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    url: JString<'l>,
    error: JString<'l>,
) -> jstring {
    let (url, error) = (arg(&mut env, &url), arg(&mut env, &error));
    ret(&mut env, &encode(&Document::error_page(&url, &error)))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_ferro_browser_Native_normalize<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    input: JString<'l>,
) -> jstring {
    let input = arg(&mut env, &input);
    ret(&mut env, &url_util::normalize_omnibox_input(&input, true))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_ferro_browser_Native_normalizeFull<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    input: JString<'l>,
) -> jstring {
    let input = arg(&mut env, &input);
    ret(&mut env, &url_util::normalize_omnibox_input(&input, false))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_ferro_browser_Native_shouldBlock<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    url: JString<'l>,
) -> jboolean {
    flag(adblock::should_block_url(&arg(&mut env, &url)))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_ferro_browser_Native_recommendsFull<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    url: JString<'l>,
) -> jboolean {
    flag(url_util::recommends_full_engine(&arg(&mut env, &url)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_encode_records_and_sanitizes_separators() {
        let html = "<title>T\u{1e}x</title><h2>Hi</h2><p>a <b>bold</b> <a href='/l'>link</a></p>\
                    <form action='/s'><input name='q' placeholder='Find'></form><pre>code</pre>";
        let doc = html::parse_html("https://e.com/", html, "text/html", 200, 5, html.len());
        let out = encode(&doc);
        let recs: Vec<Vec<&str>> = out.split(RS).map(|r| r.split(US).collect()).collect();
        assert_eq!(recs[0][..3], ["T", "T x", "https://e.com/"]);
        assert!(recs.contains(&vec!["H", "2", "", "", "Hi"]));
        let p = recs.iter().find(|r| r[0] == "P").unwrap();
        assert_eq!(p.len() % 3, 1, "span fields come in triples: {p:?}");
        assert!(p.windows(3).any(|w| w == ["b", "", "bold"]));
        assert!(p.windows(3).any(|w| w == ["", "https://e.com/l", "link"]));
        assert!(recs.contains(&vec!["S", "https://e.com/s", "q", "Find"]));
        assert!(recs.contains(&vec!["C", "code"]));
    }

    #[test]
    fn test_home_page_uses_plain_kinds_and_drops_desktop_bits() {
        let out = encode(&android_home());
        for r in out.split(RS) {
            let kind = r.split(US).next().unwrap();
            assert!(
                ["T", "H", "P", "L", "S", "D", "B"].contains(&kind),
                "unexpected {kind}"
            );
        }
        assert!(
            !out.contains("ferro://bookmarks")
                && !out.contains("Ctrl+L")
                && !out.contains("WebView2")
        );
        assert!(out.contains("https://th.wikipedia.org/"));
    }

    #[test]
    fn test_encode_image_record() {
        let html = "<img src='/a.png' alt='Pic' width=640 height=480>";
        let doc = html::parse_html("https://e.com/", html, "text/html", 200, 1, html.len());
        let out = encode(&doc);
        let recs: Vec<Vec<&str>> = out.split(RS).map(|r| r.split(US).collect()).collect();
        let i = recs.iter().find(|r| r[0] == "I").unwrap();
        assert_eq!(i[1..], ["https://e.com/a.png", "Pic", "640", "480"]);
    }
}
