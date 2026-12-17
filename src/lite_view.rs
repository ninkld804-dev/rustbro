/// Pure-Rust Win32 GDI double-buffered document renderer for Ferro's Lite Engine.
/// Zero Chromium, zero GPU process — renders real web pages with Thai/Unicode typography,
/// clickable links, interactive search forms, and smooth scrolling in < 5 MB RAM.

use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CLEARTYPE_QUALITY, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW,
    CreatePen, CreateSolidBrush, DT_CALCRECT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX,
    DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, DeleteDC, DeleteObject, DrawTextW, Ellipse, FW_BOLD,
    FW_NORMAL, FillRect, GetTextExtentPoint32W, HBRUSH, HDC, HFONT, HPEN, LineTo, MoveToEx,
    PS_SOLID, RoundRect, SRCCOPY, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_core::PCWSTR;

use crate::html::{BannerAction, Block, Document, Span};
use crate::url_util::percent_encode_query;

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

// Google Chrome Material Dark palette
const COL_BG: COLORREF = rgb(32, 33, 36);            // #202124 Chrome Dark
const COL_SURFACE: COLORREF = rgb(48, 49, 52);       // #303134 Elevated pill / card
const COL_SURFACE_ALT: COLORREF = rgb(41, 42, 45);   // #292A2D Code / Banner surface
const COL_BORDER: COLORREF = rgb(95, 99, 104);       // #5F6368 Chrome subtle border
const COL_DIVIDER: COLORREF = rgb(60, 64, 67);       // #3C4043 Hairline divider
const COL_TEXT: COLORREF = rgb(232, 234, 237);       // #E8EAED Primary text
const COL_HEADING: COLORREF = rgb(255, 255, 255);    // #FFFFFF Pure crisp heading
const COL_MUTED: COLORREF = rgb(154, 160, 166);      // #9AA0A6 Secondary text
const COL_LINK: COLORREF = rgb(138, 180, 248);       // #8AB4F8 Google Blue Dark-mode link
const COL_LINK_HOVER: COLORREF = rgb(174, 203, 250); // #AECBFA Hover link
const COL_ACCENT: COLORREF = rgb(26, 115, 232);      // #1A73E8 Google Blue button
const COL_CODE_TEXT: COLORREF = rgb(129, 201, 149);  // #81C995 Google Green soft
const COL_QUOTE_BAR: COLORREF = rgb(138, 180, 248);
const COL_SCROLL_TRACK: COLORREF = rgb(32, 33, 36);
const COL_SCROLL_THUMB: COLORREF = rgb(95, 99, 104);

#[derive(Debug, Clone)]
pub enum HitAction {
    Navigate(String),
    Banner(BannerAction),
    FocusSearchInput,
    SubmitSearch { action_url: String, param_name: String },
}

#[derive(Debug, Clone)]
pub struct HitBox {
    pub rect: RECT,
    pub action: HitAction,
    pub hover_text: String,
}

pub struct LiteViewState {
    pub scroll_y: i32,
    pub content_height: i32,
    pub hit_boxes: Vec<HitBox>,
    pub hovered_url: Option<String>,
    pub search_input_text: String,
    pub search_input_focused: bool,
    pub active_form: Option<(String, String)>, // (action_url, param_name)
    cached_fonts: Option<(i32, FontSet)>,      // (dpi_key, FontSet) — zero per-frame font churn
}

impl Default for LiteViewState {
    fn default() -> Self {
        Self {
            scroll_y: 0,
            content_height: 0,
            hit_boxes: Vec::new(),
            hovered_url: None,
            search_input_text: String::new(),
            search_input_focused: false,
            active_form: None,
            cached_fonts: None,
        }
    }
}

impl LiteViewState {
    pub fn reset_for_new_page(&mut self) {
        self.scroll_y = 0;
        self.content_height = 0;
        self.hit_boxes.clear();
        self.hovered_url = None;
        self.search_input_text.clear();
        self.search_input_focused = false;
        self.active_form = None;
    }

    pub fn scroll_by(&mut self, delta: i32, viewport_h: i32) {
        let max_scroll = (self.content_height - viewport_h).max(0);
        self.scroll_y = (self.scroll_y + delta).clamp(0, max_scroll);
    }

    pub fn hit_test(&self, x: i32, y: i32) -> Option<&HitBox> {
        self.hit_boxes.iter().find(|hb| {
            x >= hb.rect.left && x <= hb.rect.right && y >= hb.rect.top && y <= hb.rect.bottom
        })
    }

    pub fn submit_active_search(&self) -> Option<String> {
        let (action_url, param_name) = self.active_form.as_ref()?;
        let q = self.search_input_text.trim();
        if q.is_empty() {
            return None;
        }
        let encoded = percent_encode_query(q);
        let sep = if action_url.contains('?') { '&' } else { '?' };
        Some(format!("{action_url}{sep}{param_name}={encoded}"))
    }
}

struct FontSet {
    hero: HFONT,
    tile_icon: HFONT,
    h1: HFONT,
    h2: HFONT,
    h3: HFONT,
    body: HFONT,
    body_bold: HFONT,
    body_italic: HFONT,
    link: HFONT,
    code: HFONT,
    small: HFONT,
}

impl FontSet {
    unsafe fn create(dpi_scale: f32) -> Self {
        let s = |px: i32| -((px as f32 * dpi_scale).round() as i32);
        unsafe {
            Self {
                hero: make_font("Segoe UI", s(58), FW_BOLD.0 as i32, false, false),
                tile_icon: make_font("Segoe UI", s(20), FW_BOLD.0 as i32, false, false),
                h1: make_font("Segoe UI", s(24), FW_BOLD.0 as i32, false, false),
                h2: make_font("Segoe UI", s(19), FW_BOLD.0 as i32, false, false),
                h3: make_font("Segoe UI", s(16), FW_BOLD.0 as i32, false, false),
                body: make_font("Segoe UI", s(15), FW_NORMAL.0 as i32, false, false),
                body_bold: make_font("Segoe UI", s(15), FW_BOLD.0 as i32, false, false),
                body_italic: make_font("Segoe UI", s(15), FW_NORMAL.0 as i32, true, false),
                link: make_font("Segoe UI", s(15), FW_NORMAL.0 as i32, false, true),
                code: make_font("Consolas", s(13), FW_NORMAL.0 as i32, false, false),
                small: make_font("Segoe UI", s(13), FW_NORMAL.0 as i32, false, false),
            }
        }
    }
}

impl Drop for FontSet {
    fn drop(&mut self) {
        unsafe {
            for f in [
                self.hero,
                self.tile_icon,
                self.h1,
                self.h2,
                self.h3,
                self.body,
                self.body_bold,
                self.body_italic,
                self.link,
                self.code,
                self.small,
            ] {
                let _ = DeleteObject(f);
            }
        }
    }
}

unsafe fn make_font(face: &str, height: i32, weight: i32, italic: bool, underline: bool) -> HFONT {
    let mut wide: Vec<u16> = face.encode_utf16().chain(std::iter::once(0)).collect();
    if wide.len() > 32 {
        wide.truncate(31);
        wide.push(0);
    }
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            weight,
            if italic { 1 } else { 0 },
            if underline { 1 } else { 0 },
            0,
            1, // DEFAULT_CHARSET (full Thai + Unicode fallback)
            0,
            0,
            CLEARTYPE_QUALITY.0 as u32,
            0,
            PCWSTR(wide.as_ptr()),
        )
    }
}

/// Paint the Lite Engine document into `viewport` on `target_hdc`.
pub unsafe fn paint_lite_document(
    target_hdc: HDC,
    viewport: RECT,
    doc: &Document,
    state: &mut LiteViewState,
    dpi_scale: f32,
) {
    let vw = (viewport.right - viewport.left).max(1);
    let vh = (viewport.bottom - viewport.top).max(1);

    unsafe {
        let mem_dc = CreateCompatibleDC(target_hdc);
        let mem_bmp = CreateCompatibleBitmap(target_hdc, vw, vh);
        let old_bmp = SelectObject(mem_dc, mem_bmp);

        // Background
        let bg_brush = CreateSolidBrush(COL_BG);
        let local_rc = RECT {
            left: 0,
            top: 0,
            right: vw,
            bottom: vh,
        };
        FillRect(mem_dc, &local_rc, bg_brush);
        let _ = DeleteObject(bg_brush);

        SetBkMode(mem_dc, TRANSPARENT);
        let dpi_key = (dpi_scale * 100.0).round() as i32;
        if state.cached_fonts.as_ref().map(|(k, _)| *k) != Some(dpi_key) {
            state.cached_fonts = Some((dpi_key, FontSet::create(dpi_scale)));
        }
        // Temporarily take FontSet out so `state` can be mutably borrowed for hitboxes without recreating GDI fonts
        let fonts = state.cached_fonts.take().unwrap().1;

        state.hit_boxes.clear();
        state.active_form = None;

        // Centered readable column up to 860px wide
        let pad_x = (28.0 * dpi_scale) as i32;
        let max_col_w = (860.0 * dpi_scale) as i32;
        let scrollbar_w = (12.0 * dpi_scale) as i32;
        let avail_w = (vw - pad_x * 2 - scrollbar_w).max(200);
        let col_w = avail_w.min(max_col_w);
        let col_x = ((vw - scrollbar_w - col_w) / 2).max(pad_x);

        let mut y = (20.0 * dpi_scale) as i32 - state.scroll_y;
        let start_y = y;

        // Search results have no card renderer on Windows: draw them as heading/paragraphs.
        let expanded: Vec<Block>;
        let blocks: &[Block] = if doc.blocks.iter().any(|b| matches!(b, Block::SearchResult { .. })) {
            expanded = doc
                .blocks
                .iter()
                .flat_map(|b| match b {
                    Block::SearchResult { url, title, site, snippet } => Block::search_result_fallback(url, title, site, snippet),
                    other => vec![other.clone()],
                })
                .collect();
            &expanded
        } else {
            &doc.blocks
        };
        for block in blocks {
            match block {
                Block::ChromeHero { subtitle } => {
                    // Vertically spacious Google New Tab wordmark ("Ferro" in Google 4-color palette)
                    y += (44.0 * dpi_scale) as i32;
                    let letters: &[(&str, COLORREF)] = &[
                        ("F", rgb(66, 133, 244)),  // Blue
                        ("e", rgb(234, 67, 53)),   // Red
                        ("r", rgb(251, 188, 5)),   // Yellow
                        ("r", rgb(66, 133, 244)),  // Blue
                        ("o", rgb(52, 168, 83)),   // Green
                    ];
                    SelectObject(mem_dc, fonts.hero);
                    let mut total_w = 0i32;
                    let mut widths = [0i32; 5];
                    for (idx, (ch, _)) in letters.iter().enumerate() {
                        let w_u16: Vec<u16> = ch.encode_utf16().collect();
                        let mut sz = windows::Win32::Foundation::SIZE::default();
                        let _ = GetTextExtentPoint32W(mem_dc, &w_u16, &mut sz);
                        widths[idx] = sz.cx;
                        total_w += sz.cx;
                    }
                    let word_h = (68.0 * dpi_scale) as i32;
                    let mut lx = col_x + (col_w - total_w) / 2;
                    if y + word_h >= 0 && y <= vh {
                        for (idx, (ch, col)) in letters.iter().enumerate() {
                            draw_single_line(mem_dc, fonts.hero, *col, ch, lx, y, widths[idx] + 6, word_h);
                            lx += widths[idx];
                        }
                    }
                    y += word_h + (6.0 * dpi_scale) as i32;
                    let sub_h = (22.0 * dpi_scale) as i32;
                    if y + sub_h >= 0 && y <= vh {
                        draw_centered_line(mem_dc, fonts.small, COL_MUTED, subtitle, col_x, y, col_w, sub_h);
                    }
                    y += sub_h + (24.0 * dpi_scale) as i32;
                }
                Block::ShortcutGrid { tiles } => {
                    let cols = 4.min(tiles.len().max(1)) as i32;
                    let tile_w = (112.0 * dpi_scale) as i32;
                    let tile_h = (108.0 * dpi_scale) as i32;
                    let gap_x = (16.0 * dpi_scale) as i32;
                    let gap_y = (12.0 * dpi_scale) as i32;
                    let circle_d = (48.0 * dpi_scale) as i32;
                    let grid_w = cols * tile_w + (cols - 1) * gap_x;
                    let gx0 = col_x + (col_w - grid_w) / 2;

                    let rows = ((tiles.len() as i32) + cols - 1) / cols;
                    for (idx, tile) in tiles.iter().enumerate() {
                        let r = (idx as i32) / cols;
                        let c = (idx as i32) % cols;
                        let tx = gx0 + c * (tile_w + gap_x);
                        let ty = y + r * (tile_h + gap_y);
                        if ty + tile_h >= 0 && ty <= vh {
                            let is_hovered = state.hovered_url.as_deref() == Some(tile.url.as_str());
                            if is_hovered {
                                draw_rounded_box(
                                    mem_dc,
                                    tx,
                                    ty,
                                    tx + tile_w,
                                    ty + tile_h,
                                    COL_SURFACE,
                                    COL_DIVIDER,
                                    12,
                                );
                            }
                            let cx = tx + (tile_w - circle_d) / 2;
                            let cy = ty + (14.0 * dpi_scale) as i32;
                            let fill = rgb(tile.color.0, tile.color.1, tile.color.2);
                            draw_circle(mem_dc, cx, cy, circle_d, fill);
                            draw_centered_line(
                                mem_dc,
                                fonts.tile_icon,
                                COL_HEADING,
                                &tile.badge,
                                cx,
                                cy,
                                circle_d,
                                circle_d,
                            );
                            let lbl_y = cy + circle_d + (10.0 * dpi_scale) as i32;
                            let lbl_h = (22.0 * dpi_scale) as i32;
                            let mut lbl_w: Vec<u16> = tile.label.encode_utf16().collect();
                            let mut lbl_rc = RECT {
                                left: tx + 6,
                                top: lbl_y,
                                right: tx + tile_w - 6,
                                bottom: lbl_y + lbl_h,
                            };
                            SelectObject(mem_dc, fonts.small);
                            SetTextColor(mem_dc, COL_TEXT);
                            DrawTextW(
                                mem_dc,
                                &mut lbl_w,
                                &mut lbl_rc,
                                DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
                            );

                            push_hitbox(
                                state,
                                viewport,
                                tx,
                                ty,
                                tx + tile_w,
                                ty + tile_h,
                                HitAction::Navigate(tile.url.clone()),
                                tile.url.clone(),
                            );
                        }
                    }
                    y += rows * (tile_h + gap_y) + (20.0 * dpi_scale) as i32;
                }
                Block::Heading { level, spans } => {
                    let font = match level {
                        1 => fonts.h1,
                        2 => fonts.h2,
                        _ => fonts.h3,
                    };
                    y += (if *level == 1 { 10.0 } else { 14.0 } * dpi_scale) as i32;
                    let text = join_spans_text(spans);
                    let h = draw_wrapped_text(
                        mem_dc,
                        font,
                        COL_HEADING,
                        &text,
                        col_x,
                        y,
                        col_w,
                        vh,
                    );
                    // If heading contains a link, make whole heading clickable
                    if let Some(href) = spans.iter().find_map(|s| s.href.as_ref()) {
                        push_hitbox(
                            state,
                            viewport,
                            col_x,
                            y,
                            col_x + col_w,
                            y + h,
                            HitAction::Navigate(href.clone()),
                            href.clone(),
                        );
                    }
                    y += h + (8.0 * dpi_scale) as i32;
                }
                Block::Paragraph { spans } => {
                    let h = draw_rich_spans(
                        mem_dc,
                        &fonts,
                        spans,
                        col_x,
                        y,
                        col_w,
                        vh,
                        viewport,
                        state,
                        dpi_scale,
                    );
                    y += h + (10.0 * dpi_scale) as i32;
                }
                Block::ListItem { bullet, spans } => {
                    let indent = (20.0 * dpi_scale) as i32;
                    if y + 30 >= 0 && y <= vh {
                        draw_single_line(mem_dc, fonts.body_bold, COL_LINK, bullet, col_x, y, indent, (22.0 * dpi_scale) as i32);
                    }
                    let h = draw_rich_spans(
                        mem_dc,
                        &fonts,
                        spans,
                        col_x + indent,
                        y,
                        (col_w - indent).max(120),
                        vh,
                        viewport,
                        state,
                        dpi_scale,
                    );
                    y += h + (6.0 * dpi_scale) as i32;
                }
                Block::Quote { spans } => {
                    let indent = (16.0 * dpi_scale) as i32;
                    let q_start = y;
                    let h = draw_rich_spans(
                        mem_dc,
                        &fonts,
                        spans,
                        col_x + indent,
                        y,
                        (col_w - indent).max(120),
                        vh,
                        viewport,
                        state,
                        dpi_scale,
                    );
                    if y + h >= 0 && q_start <= vh {
                        let bar_brush = CreateSolidBrush(COL_QUOTE_BAR);
                        let bar_rc = RECT {
                            left: col_x,
                            top: q_start,
                            right: col_x + (3.0 * dpi_scale) as i32,
                            bottom: q_start + h,
                        };
                        FillRect(mem_dc, &bar_rc, bar_brush);
                        let _ = DeleteObject(bar_brush);
                    }
                    y += h + (10.0 * dpi_scale) as i32;
                }
                Block::CodeBlock { text } => {
                    let pad = (12.0 * dpi_scale) as i32;
                    let text_h = measure_wrapped_text(mem_dc, fonts.code, text, (col_w - pad * 2).max(100));
                    let box_h = text_h + pad * 2;
                    if y + box_h >= 0 && y <= vh {
                        draw_rounded_box(mem_dc, col_x, y, col_x + col_w, y + box_h, COL_SURFACE_ALT, COL_DIVIDER, 10);
                        draw_wrapped_text(
                            mem_dc,
                            fonts.code,
                            COL_CODE_TEXT,
                            text,
                            col_x + pad,
                            y + pad,
                            (col_w - pad * 2).max(100),
                            vh,
                        );
                    }
                    y += box_h + (12.0 * dpi_scale) as i32;
                }
                Block::Image { alt, .. } => {
                    let alt = alt.trim();
                    if !alt.is_empty() {
                        let text = format!("[img: {alt}]");
                        let h = measure_wrapped_text(mem_dc, fonts.small, &text, col_w);
                        if y + h >= 0 && y <= vh {
                            draw_wrapped_text(mem_dc, fonts.small, COL_MUTED, &text, col_x, y, col_w, vh);
                        }
                        y += h + (10.0 * dpi_scale) as i32;
                    }
                }
                Block::SearchResult { .. } => {} // expanded above
                Block::Divider => {
                    y += (6.0 * dpi_scale) as i32;
                    if y >= 0 && y <= vh {
                        let pen: HPEN = CreatePen(PS_SOLID, 1, COL_DIVIDER);
                        let old_pen = SelectObject(mem_dc, pen);
                        let _ = MoveToEx(mem_dc, col_x, y, None);
                        let _ = LineTo(mem_dc, col_x + col_w, y);
                        SelectObject(mem_dc, old_pen);
                        let _ = DeleteObject(pen);
                    }
                    y += (12.0 * dpi_scale) as i32;
                }
                Block::SearchForm {
                    action_url,
                    param_name,
                    placeholder,
                    button_label,
                } => {
                    state.active_form = Some((action_url.clone(), param_name.clone()));
                    // Google-style centered full-capsule search pill
                    let box_h = (46.0 * dpi_scale) as i32;
                    let pill_w = col_w.min((600.0 * dpi_scale) as i32);
                    let px = col_x + (col_w - pill_w) / 2;
                    let btn_w = (88.0 * dpi_scale) as i32;
                    let btn_pad = (5.0 * dpi_scale) as i32;
                    let btn_h = box_h - btn_pad * 2;
                    let icon_w = (36.0 * dpi_scale) as i32;

                    if y + box_h >= 0 && y <= vh {
                        let border_col = if state.search_input_focused {
                            COL_LINK
                        } else {
                            COL_BORDER
                        };
                        draw_rounded_box(mem_dc, px, y, px + pill_w, y + box_h, COL_SURFACE, border_col, box_h);

                        // Left search magnifying icon
                        draw_centered_line(mem_dc, fonts.body, COL_MUTED, "🔍", px + (8.0 * dpi_scale) as i32, y, icon_w, box_h);

                        let display = if state.search_input_text.is_empty() && !state.search_input_focused {
                            placeholder.as_str()
                        } else {
                            state.search_input_text.as_str()
                        };
                        let text_col = if state.search_input_text.is_empty() && !state.search_input_focused {
                            COL_MUTED
                        } else {
                            COL_HEADING
                        };
                        let shown = if state.search_input_focused {
                            format!("{display}|")
                        } else {
                            display.to_string()
                        };
                        let text_x = px + icon_w + (8.0 * dpi_scale) as i32;
                        let text_w = (pill_w - icon_w - btn_w - btn_pad * 2 - (16.0 * dpi_scale) as i32).max(100);
                        draw_single_line(
                            mem_dc,
                            fonts.body,
                            text_col,
                            &shown,
                            text_x,
                            y,
                            text_w,
                            box_h,
                        );

                        // Embedded Google-Blue pill button on right side of search bar
                        let bx = px + pill_w - btn_w - btn_pad;
                        let by = y + btn_pad;
                        draw_rounded_box(mem_dc, bx, by, bx + btn_w, by + btn_h, COL_ACCENT, COL_ACCENT, btn_h);
                        draw_centered_line(mem_dc, fonts.body_bold, COL_HEADING, button_label, bx, by, btn_w, btn_h);

                        push_hitbox(
                            state,
                            viewport,
                            px,
                            y,
                            bx - 2,
                            y + box_h,
                            HitAction::FocusSearchInput,
                            "Type search query and press Enter".into(),
                        );
                        push_hitbox(
                            state,
                            viewport,
                            bx,
                            by,
                            bx + btn_w,
                            by + btn_h,
                            HitAction::SubmitSearch {
                                action_url: action_url.clone(),
                                param_name: param_name.clone(),
                            },
                            format!("Search via {action_url}"),
                        );
                    }
                    y += box_h + (24.0 * dpi_scale) as i32;
                }
                Block::ActionBanner {
                    message,
                    button_label,
                    action,
                } => {
                    let pad = (14.0 * dpi_scale) as i32;
                    let btn_w = (150.0 * dpi_scale) as i32;
                    let btn_h = (32.0 * dpi_scale) as i32;
                    let text_w = (col_w - btn_w - pad * 3).max(120);
                    let msg_h = measure_wrapped_text(mem_dc, fonts.small, message, text_w);
                    let box_h = msg_h.max(btn_h) + pad * 2;

                    if y + box_h >= 0 && y <= vh {
                        draw_rounded_box(mem_dc, col_x, y, col_x + col_w, y + box_h, COL_SURFACE_ALT, COL_ACCENT, 10);
                        draw_wrapped_text(mem_dc, fonts.small, COL_TEXT, message, col_x + pad, y + pad, text_w, vh);
                        let bx = col_x + col_w - pad - btn_w;
                        let by = y + (box_h - btn_h) / 2;
                        draw_rounded_box(mem_dc, bx, by, bx + btn_w, by + btn_h, COL_ACCENT, COL_ACCENT, 6);
                        draw_centered_line(mem_dc, fonts.body_bold, COL_HEADING, button_label, bx, by, btn_w, btn_h);

                        push_hitbox(
                            state,
                            viewport,
                            bx,
                            by,
                            bx + btn_w,
                            by + btn_h,
                            HitAction::Banner(action.clone()),
                            "Switch this tab to Full WebView2 Engine".into(),
                        );
                    }
                    y += box_h + (14.0 * dpi_scale) as i32;
                }
            }
        }

        state.content_height = (y - start_y) + (40.0 * dpi_scale) as i32;
        let max_scroll = (state.content_height - vh).max(0);
        if state.scroll_y > max_scroll {
            state.scroll_y = max_scroll;
        }

        // Slim scrollbar
        if state.content_height > vh {
            let track_rc = RECT {
                left: vw - scrollbar_w,
                top: 0,
                right: vw,
                bottom: vh,
            };
            let track_br = CreateSolidBrush(COL_SCROLL_TRACK);
            FillRect(mem_dc, &track_rc, track_br);
            let _ = DeleteObject(track_br);

            let thumb_h = ((vh as f64 / state.content_height as f64) * vh as f64).max(28.0) as i32;
            let scroll_ratio = state.scroll_y as f64 / max_scroll.max(1) as f64;
            let thumb_y = (scroll_ratio * (vh - thumb_h) as f64) as i32;
            let thumb_rc = RECT {
                left: vw - scrollbar_w + 2,
                top: thumb_y + 2,
                right: vw - 2,
                bottom: (thumb_y + thumb_h - 2).min(vh - 2),
            };
            let thumb_br = CreateSolidBrush(COL_SCROLL_THUMB);
            FillRect(mem_dc, &thumb_rc, thumb_br);
            let _ = DeleteObject(thumb_br);
        }

        let _ = BitBlt(
            target_hdc,
            viewport.left,
            viewport.top,
            vw,
            vh,
            mem_dc,
            0,
            0,
            SRCCOPY,
        );

        SelectObject(mem_dc, old_bmp);
        let _ = DeleteObject(mem_bmp);
        let _ = DeleteDC(mem_dc);
        state.cached_fonts = Some((dpi_key, fonts));
    }
}

/// Render inline spans with word wrapping, inline bold/italic/code, and clickable link hitboxes.
#[allow(clippy::too_many_arguments)]
unsafe fn draw_rich_spans(
    hdc: HDC,
    fonts: &FontSet,
    spans: &[Span],
    x: i32,
    y: i32,
    max_w: i32,
    vh: i32,
    viewport: RECT,
    state: &mut LiteViewState,
    dpi_scale: f32,
) -> i32 {
    let line_h = (22.0 * dpi_scale) as i32;
    let mut cur_x = x;
    let mut cur_y = y;

    // Fast path: single plain non-link span uses DrawTextW DT_WORDBREAK (handles Thai word breaking natively!)
    if spans.len() == 1 && spans[0].href.is_none() {
        let s = &spans[0];
        let font = if s.code {
            fonts.code
        } else if s.bold {
            fonts.body_bold
        } else if s.italic {
            fonts.body_italic
        } else {
            fonts.body
        };
        let col = if s.code { COL_CODE_TEXT } else { COL_TEXT };
        return unsafe { draw_wrapped_text(hdc, font, col, &s.text, x, y, max_w, vh) };
    }

    for span in spans {
        let font = if span.href.is_some() {
            fonts.link
        } else if span.code {
            fonts.code
        } else if span.bold {
            fonts.body_bold
        } else if span.italic {
            fonts.body_italic
        } else {
            fonts.body
        };

        let is_hovered = span
            .href
            .as_ref()
            .zip(state.hovered_url.as_ref())
            .map(|(a, b)| a == b)
            .unwrap_or(false);

        let color = if span.href.is_some() {
            if is_hovered { COL_LINK_HOVER } else { COL_LINK }
        } else if span.code {
            COL_CODE_TEXT
        } else {
            COL_TEXT
        };

        unsafe {
            SelectObject(hdc, font);
            SetTextColor(hdc, color);
        }

        // Tokenize by spaces (and break very long non-space tokens like Thai phrases or URLs cleanly)
        let tokens = split_tokens(&span.text);
        for tok in tokens {
            let wide: Vec<u16> = tok.encode_utf16().collect();
            if wide.is_empty() {
                continue;
            }
            let mut sz = windows::Win32::Foundation::SIZE::default();
            unsafe {
                let _ = GetTextExtentPoint32W(hdc, &wide, &mut sz);
            }

            if cur_x > x && cur_x + sz.cx > x + max_w {
                cur_x = x;
                cur_y += line_h;
            }

            // If token itself is wider than max_w, draw wrapped on its own lines
            if sz.cx > max_w {
                if cur_x > x {
                    cur_y += line_h;
                }
                let h = unsafe { draw_wrapped_text(hdc, font, color, tok, x, cur_y, max_w, vh) };
                if let Some(ref href) = span.href {
                    push_hitbox(
                        state,
                        viewport,
                        x,
                        cur_y,
                        x + max_w,
                        cur_y + h,
                        HitAction::Navigate(href.clone()),
                        href.clone(),
                    );
                }
                cur_y += h;
                cur_x = x;
                continue;
            }

            if cur_y + line_h >= 0 && cur_y <= vh {
                let mut rc = RECT {
                    left: cur_x,
                    top: cur_y,
                    right: cur_x + sz.cx + 4,
                    bottom: cur_y + line_h,
                };
                let mut w_mut = wide;
                unsafe {
                    DrawTextW(hdc, &mut w_mut, &mut rc, DT_LEFT | DT_SINGLELINE | DT_NOPREFIX);
                }
                if let Some(ref href) = span.href {
                    push_hitbox(
                        state,
                        viewport,
                        cur_x,
                        cur_y,
                        cur_x + sz.cx,
                        cur_y + line_h,
                        HitAction::Navigate(href.clone()),
                        href.clone(),
                    );
                }
            }

            cur_x += sz.cx;
        }
    }

    (cur_y - y) + line_h
}

fn split_tokens(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, ch) in s.char_indices() {
        if ch == ' ' {
            if i > start {
                out.push(&s[start..i]);
            }
            out.push(&s[i..i + 1]);
            start = i + 1;
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

fn join_spans_text(spans: &[Span]) -> String {
    let mut out = String::new();
    for s in spans {
        out.push_str(&s.text);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn push_hitbox(
    state: &mut LiteViewState,
    viewport: RECT,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    action: HitAction,
    hover_text: String,
) {
    let vh = viewport.bottom - viewport.top;
    if bottom < 0 || top > vh {
        return;
    }
    state.hit_boxes.push(HitBox {
        rect: RECT {
            left: viewport.left + left,
            top: viewport.top + top,
            right: viewport.left + right,
            bottom: viewport.top + bottom,
        },
        action,
        hover_text,
    });
}

unsafe fn measure_wrapped_text(hdc: HDC, font: HFONT, text: &str, max_w: i32) -> i32 {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    if wide.is_empty() {
        return 18;
    }
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: max_w.max(60),
        bottom: 0,
    };
    unsafe {
        SelectObject(hdc, font);
        DrawTextW(hdc, &mut wide, &mut rc, DT_LEFT | DT_WORDBREAK | DT_CALCRECT | DT_NOPREFIX);
    }
    (rc.bottom - rc.top).max(18)
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_wrapped_text(
    hdc: HDC,
    font: HFONT,
    color: COLORREF,
    text: &str,
    x: i32,
    y: i32,
    max_w: i32,
    vh: i32,
) -> i32 {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    if wide.is_empty() {
        return 18;
    }
    let mut rc = RECT {
        left: x,
        top: y,
        right: x + max_w.max(60),
        bottom: y,
    };
    unsafe {
        SelectObject(hdc, font);
        DrawTextW(hdc, &mut wide, &mut rc, DT_LEFT | DT_WORDBREAK | DT_CALCRECT | DT_NOPREFIX);
        let h = (rc.bottom - rc.top).max(18);
        if y + h >= 0 && y <= vh {
            SetTextColor(hdc, color);
            rc.right = x + max_w.max(60);
            DrawTextW(hdc, &mut wide, &mut rc, DT_LEFT | DT_WORDBREAK | DT_NOPREFIX);
        }
        h
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_single_line(
    hdc: HDC,
    font: HFONT,
    color: COLORREF,
    text: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    let mut rc = RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    unsafe {
        SelectObject(hdc, font);
        SetTextColor(hdc, color);
        DrawTextW(hdc, &mut wide, &mut rc, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_centered_line(
    hdc: HDC,
    font: HFONT,
    color: COLORREF,
    text: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    let mut rc = RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    unsafe {
        SelectObject(hdc, font);
        SetTextColor(hdc, color);
        DrawTextW(
            hdc,
            &mut wide,
            &mut rc,
            windows::Win32::Graphics::Gdi::DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_rounded_box(
    hdc: HDC,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    fill: COLORREF,
    border: COLORREF,
    radius: i32,
) {
    unsafe {
        let brush: HBRUSH = CreateSolidBrush(fill);
        let pen: HPEN = CreatePen(PS_SOLID, 1, border);
        let old_b = SelectObject(hdc, brush);
        let old_p = SelectObject(hdc, pen);
        let _ = RoundRect(hdc, left, top, right, bottom, radius, radius);
        SelectObject(hdc, old_b);
        SelectObject(hdc, old_p);
        let _ = DeleteObject(brush);
        let _ = DeleteObject(pen);
    }
}

unsafe fn draw_circle(hdc: HDC, x: i32, y: i32, diameter: i32, fill: COLORREF) {
    unsafe {
        let brush: HBRUSH = CreateSolidBrush(fill);
        let pen: HPEN = CreatePen(PS_SOLID, 1, fill);
        let old_b = SelectObject(hdc, brush);
        let old_p = SelectObject(hdc, pen);
        let _ = Ellipse(hdc, x, y, x + diameter, y + diameter);
        SelectObject(hdc, old_b);
        SelectObject(hdc, old_p);
        let _ = DeleteObject(brush);
        let _ = DeleteObject(pen);
    }
}
