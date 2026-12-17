//! Token-lean text view of a Lite `Document` for AI agents (`ferro-browser --dump`).
//! Links use Markdown reference style `[text][n]` with one `[n]: url` list per page,
//! so each URL is paid for once and `[n]` means the same link on every page.

use std::collections::HashMap;

use crate::html::{Block, Document, Span};

/// Smallest page budget accepted, so a tiny `--budget` cannot degenerate into one-char pages.
const MIN_PAGE_CHARS: usize = 200;

/// Room kept free in a line for a prefix (`###### `) and link markers (`[`, `][123]`).
const LINE_OVERHEAD: usize = 24;

struct Line {
    text: String,
    links: Vec<usize>,
}

#[derive(Default)]
struct Links {
    urls: Vec<String>,
    ids: HashMap<String, usize>,
}

impl Links {
    fn id(&mut self, url: &str) -> usize {
        if let Some(&n) = self.ids.get(url) {
            return n;
        }
        self.urls.push(url.to_string());
        self.ids.insert(url.to_string(), self.urls.len());
        self.urls.len()
    }

    fn entry(&self, n: usize) -> String {
        format!("[{n}]: {}", self.urls[n - 1])
    }
}

impl Document {
    /// Compact Markdown for LLM agents, one `String` per page (always at least one).
    /// `max_chars` bounds each page's body plus its link list; only a single line whose own
    /// link URLs do not fit can push its page past it. Bold/italic are dropped: they cost tokens
    /// and carry almost no meaning for an agent.
    /// shortcut: the budget counts chars (~4 per token in English, ~1-2 in Thai); switch to a
    /// real tokenizer if exact token limits ever matter.
    pub fn to_agent_text(&self, max_chars: usize) -> Vec<String> {
        let max = max_chars.max(MIN_PAGE_CHARS);
        let mut links = Links::default();
        let mut lines = Vec::new();
        for block in &self.blocks {
            block_lines(block, max, &mut links, &mut lines);
        }

        // Greedy packing: a line costs its text plus the link entries it adds to the page.
        let mut pages: Vec<(String, Vec<usize>)> = Vec::new();
        let (mut body, mut ids, mut used) = (String::new(), Vec::<usize>::new(), 0);
        for line in &lines {
            let cost = |ids: &[usize]| {
                line.text.chars().count()
                    + 1
                    + line
                        .links
                        .iter()
                        .filter(|n| !ids.contains(n))
                        .map(|&n| links.entry(n).chars().count() + 1)
                        .sum::<usize>()
            };
            // `max - 1` leaves room for the blank line before the link list.
            if used > 0 && used + cost(&ids) > max - 1 {
                pages.push((std::mem::take(&mut body), std::mem::take(&mut ids)));
                used = 0;
            }
            used += cost(&ids);
            body.push_str(&line.text);
            body.push('\n');
            for &n in &line.links {
                if !ids.contains(&n) {
                    ids.push(n);
                }
            }
        }
        pages.push((body, ids));

        let total = pages.len();
        pages
            .into_iter()
            .enumerate()
            .map(|(i, (body, mut ids))| {
                let mut out = format!(
                    "# {}\n{} | HTTP {} | {} ms | {} KB | page {}/{}\n\n{body}",
                    self.title,
                    self.url,
                    self.status_code,
                    self.load_ms,
                    self.bytes_read / 1024,
                    i + 1,
                    total
                );
                if !ids.is_empty() {
                    ids.sort_unstable();
                    out.push('\n');
                    for n in ids {
                        out.push_str(&links.entry(n));
                        out.push('\n');
                    }
                }
                out
            })
            .collect()
    }
}

fn block_lines(block: &Block, max: usize, links: &mut Links, out: &mut Vec<Line>) {
    let plain = |text: String| Line {
        text,
        links: Vec::new(),
    };
    match block {
        Block::Heading { level, spans } => {
            let prefix = format!("{} ", "#".repeat(*level as usize));
            span_lines(&prefix, spans, max, links, out);
        }
        Block::Paragraph { spans } => span_lines("", spans, max, links, out),
        Block::ListItem { spans, .. } => span_lines("- ", spans, max, links, out),
        Block::Quote { spans } => span_lines("> ", spans, max, links, out),
        Block::CodeBlock { text } => {
            for chunk in split_chars(text.trim_end(), max - LINE_OVERHEAD) {
                out.push(plain(format!("```\n{chunk}\n```")));
            }
        }
        Block::Image { alt, .. } => {
            let alt = alt.trim();
            if !alt.is_empty() {
                for chunk in split_chars(alt, (max - LINE_OVERHEAD).saturating_sub(7).max(8)) {
                    out.push(plain(format!("[img: {chunk}]")));
                }
            }
        }
        Block::Divider => out.push(plain("---".into())),
        Block::SearchResult { url, title, site, snippet } => {
            for b in Block::search_result_fallback(url, title, site, snippet) {
                block_lines(&b, max, links, out);
            }
        }
        Block::SearchForm {
            action_url,
            param_name,
            placeholder,
            ..
        } => {
            let sep = if action_url.contains('?') { '&' } else { '?' };
            out.push(plain(format!(
                "[search: {placeholder}] {action_url}{sep}{param_name}=<query>"
            )));
        }
        Block::ActionBanner { .. } => out.push(plain(
            "note: this page needs JavaScript; the text below may be incomplete".into(),
        )),
        Block::ShortcutGrid { tiles } => {
            for tile in tiles {
                let n = links.id(&tile.url);
                out.push(Line {
                    text: format!("- [{}][{n}]", tile.label),
                    links: vec![n],
                });
            }
        }
        Block::ChromeHero { .. } => {}
    }
}

/// Renders spans after `prefix`, starting a new line (same prefix) whenever `max` would be passed.
fn span_lines(prefix: &str, spans: &[Span], max: usize, links: &mut Links, out: &mut Vec<Line>) {
    let room = max - LINE_OVERHEAD;
    let (mut body, mut ids, mut len) = (String::new(), Vec::new(), 0);
    for span in spans {
        for chunk in split_chars(&span.text, room) {
            let word = chunk.trim();
            let piece = match &span.href {
                Some(url) if !word.is_empty() => {
                    let n = links.id(url);
                    if !ids.contains(&n) {
                        ids.push(n);
                    }
                    // Keep the spaces around the link text outside the brackets.
                    let lead = if chunk.starts_with(char::is_whitespace) {
                        " "
                    } else {
                        ""
                    };
                    let tail = if chunk.ends_with(char::is_whitespace) {
                        " "
                    } else {
                        ""
                    };
                    format!("{lead}[{word}][{n}]{tail}")
                }
                _ if span.code && !word.is_empty() => format!("`{chunk}`"),
                _ => chunk.to_string(),
            };
            let piece_len = piece.chars().count();
            if len > 0 && len + piece_len > room {
                push_line(prefix, &mut body, &mut ids, out);
                len = 0;
            }
            body.push_str(&piece);
            len += piece_len;
        }
    }
    push_line(prefix, &mut body, &mut ids, out);
}

fn push_line(prefix: &str, body: &mut String, ids: &mut Vec<usize>, out: &mut Vec<Line>) {
    let text = body.trim();
    if !text.is_empty() {
        out.push(Line {
            text: format!("{prefix}{text}"),
            links: std::mem::take(ids),
        });
    }
    body.clear();
    ids.clear();
}

/// Splits `s` into pieces of at most `max` chars (never inside a UTF-8 char), breaking after
/// whitespace when there is some in the second half of the window. Thai has no spaces between
/// words, so long Thai runs are cut at the char limit.
fn split_chars(s: &str, max: usize) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some((cut, _)) = rest.char_indices().nth(max) {
        let window = &rest[..cut];
        let at = window
            .char_indices()
            .rev()
            .find(|(_, c)| c.is_whitespace())
            .map(|(i, c)| i + c.len_utf8())
            .filter(|&i| i > cut / 2)
            .unwrap_or(cut);
        out.push(&rest[..at]);
        rest = &rest[at..];
    }
    if !rest.is_empty() {
        out.push(rest);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::html::parse_html;

    fn doc(body: &str) -> Document {
        parse_html(
            "https://example.com/a/",
            body,
            "text/html",
            200,
            12,
            body.len(),
        )
    }

    #[test]
    fn test_links_are_numbered_once_and_listed() {
        let d = doc(
            "<title>T</title><h2>Intro</h2><p>See <a href='/x'>X page</a> and \
                     <a href='https://o.org/'>other</a>, then <a href='/x'>X again</a>.</p>\
                     <p>Skip <a href='#top'>anchor</a>.</p>",
        );
        let pages = d.to_agent_text(4000);
        assert_eq!(pages.len(), 1);
        let p = &pages[0];
        assert!(
            p.starts_with("# T\nhttps://example.com/a/ | HTTP 200 | 12 ms | 0 KB | page 1/1\n")
        );
        assert!(p.contains("## Intro\n"));
        assert!(
            p.contains("See [X page][1] and [other][2], then [X again][1]."),
            "{p}"
        );
        assert!(
            p.contains("Skip anchor."),
            "same-page anchors get no number: {p}"
        );
        assert!(
            p.ends_with("\n[1]: https://example.com/x\n[2]: https://o.org/\n"),
            "{p}"
        );
    }

    #[test]
    fn test_search_form_code_and_lists() {
        let d = doc(
            "<form action='/s?lang=en'><input name='q' placeholder='Find'></form>\
                     <ul><li>one</li></ul><pre>let x = 1;</pre><p>use <code>cargo</code></p>",
        );
        let p = &d.to_agent_text(4000)[0];
        assert!(
            p.contains("[search: Find] https://example.com/s?lang=en&q=<query>\n"),
            "{p}"
        );
        assert!(p.contains("- one\n"), "{p}");
        assert!(p.contains("use `cargo`"), "{p}");
    }

    #[test]
    fn test_pages_respect_budget_and_keep_link_numbers() {
        let mut html = String::new();
        for i in 0..60 {
            html.push_str(&format!(
                "<p>Paragraph {i} with some filler text <a href='/p{i}'>link {i}</a></p>"
            ));
        }
        let pages = doc(&html).to_agent_text(500);
        assert!(pages.len() > 3);
        let last = pages.last().unwrap();
        assert!(last.contains(&format!("page {}/{}", pages.len(), pages.len())));
        assert!(last.contains("[link 59][60]") && last.contains("[60]: https://example.com/p59"));
        for p in &pages {
            let body = p.split_once("\n\n").unwrap().1;
            assert!(
                body.chars().count() <= 500,
                "page body over budget: {}",
                body.chars().count()
            );
        }
    }

    #[test]
    fn test_long_thai_text_splits_on_char_boundaries() {
        let thai = "ประเทศไทยมีประวัติศาสตร์ยาวนาน".repeat(200);
        let pages = doc(&format!("<p>{thai}</p>")).to_agent_text(300);
        assert!(pages.len() > 5);
        let joined: String = pages
            .iter()
            .map(|p| p.split_once("\n\n").unwrap().1.replace('\n', ""))
            .collect();
        assert_eq!(joined, thai, "no text lost or duplicated");
    }

    #[test]
    fn test_empty_doc_and_tiny_budget() {
        assert_eq!(doc("").to_agent_text(0).len(), 1);
        assert_eq!(split_chars("a b c", 2), vec!["a ", "b ", "c"]);
        assert!(split_chars("", 5).is_empty());
    }
}
