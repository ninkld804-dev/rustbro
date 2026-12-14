/// Lightweight persistent bookmarks, history, and strict <= 100 MB disk quota manager.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Hard total disk budget (binary + DLL + profile data): 100 MB.
pub const MAX_TOTAL_DISK_MB: f64 = 100.0;
/// Auto-prune Chromium caches whenever total footprint crosses 55 MB so we NEVER hit 100 MB.
const PRUNE_THRESHOLD_BYTES: u64 = 55 * 1024 * 1024;
const MAX_HISTORY_ITEMS: usize = 300;
const MAX_BOOKMARKS: usize = 200;

#[derive(Debug, Clone)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone)]
pub struct HistoryEntry {
    pub timestamp: u64,
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone)]
pub struct Storage {
    pub app_dir: PathBuf,
    pub data_dir: PathBuf,
    pub webview_udf_dir: PathBuf,
    pub bookmarks: Vec<Bookmark>,
    pub history: Vec<HistoryEntry>,
}

impl Storage {
    /// Ultra-fast cold startup init: zero recursive disk scans or disk writes before first window paint.
    pub fn init() -> Self {
        let app_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."));
        let data_dir = app_dir.join("ferro_data");
        let webview_udf_dir = data_dir.join("wv2_profile");

        Self {
            app_dir,
            data_dir,
            webview_udf_dir,
            bookmarks: Vec::new(),
            history: Vec::new(),
        }
    }

    /// Deferred post-window initialization: loads persisted bookmarks/history and enforces <= 100 MB quota.
    pub fn load_deferred(&mut self) {
        let _ = fs::create_dir_all(&self.data_dir);
        self.load_bookmarks();
        self.load_history();
        self.enforce_disk_quota();
    }

    fn bookmarks_path(&self) -> PathBuf {
        self.data_dir.join("bookmarks.tsv")
    }

    fn history_path(&self) -> PathBuf {
        self.data_dir.join("history.tsv")
    }

    fn load_bookmarks(&mut self) {
        self.bookmarks.clear();
        if let Ok(content) = fs::read_to_string(self.bookmarks_path()) {
            for line in content.lines() {
                if let Some((title, url)) = line.split_once('\t') {
                    if !url.is_empty() {
                        self.bookmarks.push(Bookmark {
                            title: title.to_string(),
                            url: url.to_string(),
                        });
                    }
                }
            }
        }
        if self.bookmarks.is_empty() {
            self.bookmarks = vec![
                Bookmark {
                    title: "DuckDuckGo Lite".into(),
                    url: "https://lite.duckduckgo.com/lite/".into(),
                },
                Bookmark {
                    title: "Wikipedia".into(),
                    url: "https://en.wikipedia.org/wiki/Main_Page".into(),
                },
                Bookmark {
                    title: "Rust Docs".into(),
                    url: "https://www.rust-lang.org/".into(),
                },
                Bookmark {
                    title: "Hacker News".into(),
                    url: "https://news.ycombinator.com/".into(),
                },
                Bookmark {
                    title: "YouTube (Full)".into(),
                    url: "https://www.youtube.com/".into(),
                },
                Bookmark {
                    title: "GitHub".into(),
                    url: "https://github.com/".into(),
                },
            ];
            self.save_bookmarks();
        }
    }

    fn save_bookmarks(&self) {
        let mut out = String::new();
        for bm in self.bookmarks.iter().take(MAX_BOOKMARKS) {
            let t = bm.title.replace(['\t', '\r', '\n'], " ");
            let u = bm.url.replace(['\t', '\r', '\n'], "");
            out.push_str(&t);
            out.push('\t');
            out.push_str(&u);
            out.push('\n');
        }
        let _ = fs::write(self.bookmarks_path(), out);
    }

    pub fn is_bookmarked(&self, url: &str) -> bool {
        self.bookmarks.iter().any(|b| b.url == url)
    }

    pub fn toggle_bookmark(&mut self, title: &str, url: &str) -> bool {
        if url.starts_with("ferro://") || url.is_empty() {
            return false;
        }
        if let Some(pos) = self.bookmarks.iter().position(|b| b.url == url) {
            self.bookmarks.remove(pos);
            self.save_bookmarks();
            false
        } else {
            let clean_title = if title.trim().is_empty() { url } else { title.trim() };
            self.bookmarks.insert(
                0,
                Bookmark {
                    title: clean_title.to_string(),
                    url: url.to_string(),
                },
            );
            if self.bookmarks.len() > MAX_BOOKMARKS {
                self.bookmarks.truncate(MAX_BOOKMARKS);
            }
            self.save_bookmarks();
            true
        }
    }

    fn load_history(&mut self) {
        self.history.clear();
        if let Ok(content) = fs::read_to_string(self.history_path()) {
            for line in content.lines() {
                let mut parts = line.splitn(3, '\t');
                let ts = parts.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
                let title = parts.next().unwrap_or("");
                let url = parts.next().unwrap_or("");
                if !url.is_empty() {
                    self.history.push(HistoryEntry {
                        timestamp: ts,
                        title: title.to_string(),
                        url: url.to_string(),
                    });
                }
            }
        }
    }

    fn save_history(&self) {
        let mut out = String::new();
        for h in self.history.iter().take(MAX_HISTORY_ITEMS) {
            let t = h.title.replace(['\t', '\r', '\n'], " ");
            let u = h.url.replace(['\t', '\r', '\n'], "");
            out.push_str(&format!("{}\t{}\t{}\n", h.timestamp, t, u));
        }
        let _ = fs::write(self.history_path(), out);
    }

    pub fn record_visit(&mut self, title: &str, url: &str) {
        if url.is_empty() || url.starts_with("ferro://") || url == "about:blank" {
            return;
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        // Deduplicate if most recent entry matches URL
        if let Some(first) = self.history.first_mut() {
            if first.url == url {
                first.timestamp = now;
                if !title.trim().is_empty() {
                    first.title = title.trim().to_string();
                }
                self.save_history();
                return;
            }
        }

        let clean_title = if title.trim().is_empty() { url } else { title.trim() };
        self.history.insert(
            0,
            HistoryEntry {
                timestamp: now,
                title: clean_title.to_string(),
                url: url.to_string(),
            },
        );
        if self.history.len() > MAX_HISTORY_ITEMS {
            self.history.truncate(MAX_HISTORY_ITEMS);
        }
        self.save_history();
    }

    /// Measure total disk usage of Ferro Browser: executable + DLL + ferro_data folder.
    pub fn total_disk_bytes(&self) -> u64 {
        let mut total = 0u64;
        if let Ok(exe) = std::env::current_exe() {
            if let Ok(meta) = fs::metadata(&exe) {
                total += meta.len();
            }
        }
        let dll = self.app_dir.join("WebView2Loader.dll");
        if let Ok(meta) = fs::metadata(&dll) {
            total += meta.len();
        }
        total += dir_size_bytes(&self.data_dir);
        total
    }

    /// Purge bulky Chromium caches while preserving cookies/bookmarks/history so total disk
    /// stays strictly under the 100 MB ceiling.
    pub fn enforce_disk_quota(&self) {
        if self.total_disk_bytes() <= PRUNE_THRESHOLD_BYTES {
            return;
        }
        let eb = self.webview_udf_dir.join("EBWebView");
        let default_profile = eb.join("Default");
        let cache_dirs = [
            default_profile.join("Cache"),
            default_profile.join("Code Cache"),
            default_profile.join("GPUCache"),
            default_profile.join("DawnGraphiteCache"),
            default_profile.join("DawnWebGPUCache"),
            default_profile.join("Service Worker").join("CacheStorage"),
            eb.join("GrShaderCache"),
            eb.join("GraphiteDawnCache"),
            eb.join("ShaderCache"),
            eb.join("Crashpad"),
        ];
        for dir in &cache_dirs {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

pub fn dir_size_bytes(path: &Path) -> u64 {
    let mut sum = 0u64;
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    for entry in entries.flatten() {
        if let Ok(meta) = entry.metadata() {
            if meta.is_file() {
                sum = sum.saturating_add(meta.len());
            } else if meta.is_dir() {
                sum = sum.saturating_add(dir_size_bytes(&entry.path()));
            }
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_disk_dir_size() {
        let tmp = std::env::temp_dir().join("ferro_browser_test_dir_size");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        fs::write(tmp.join("a.bin"), vec![0u8; 4096]).unwrap();
        assert_eq!(dir_size_bytes(&tmp), 4096);
        let _ = fs::remove_dir_all(&tmp);
    }
}
