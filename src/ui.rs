/// Native Win32 main browser window, custom dark-slate chrome, tab manager, and dual-engine coordinator.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Environment;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CLEARTYPE_QUALITY, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW,
    CreatePen, CreateSolidBrush, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT,
    DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, Ellipse, EndPaint, FillRect,
    HBRUSH, HDC, HFONT, InvalidateRect, LineTo, MoveToEx, PAINTSTRUCT, PS_SOLID, RoundRect,
    SRCCOPY, SelectObject, SetBkColor, SetBkMode, SetTextColor, TRANSPARENT, UpdateWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::EM_SETSEL;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SetFocus, VK_BACK, VK_CONTROL, VK_ESCAPE, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN,
    VK_SHIFT, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CW_USEDEFAULT, CallWindowProcW, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyMenu, DestroyWindow, DispatchMessageW, ES_AUTOHSCROLL, ES_LEFT, GWLP_USERDATA,
    GWLP_WNDPROC, GetClientRect, GetMessageW, GetWindowLongPtrW, GetWindowTextLengthW,
    GetWindowTextW, HCURSOR, HMENU, IDC_ARROW, IDC_HAND, KillTimer, LoadCursorW, MF_SEPARATOR,
    MF_STRING, MSG, PostMessageW, PostQuitMessage, RegisterClassW, SW_SHOW, SW_SHOWNORMAL,
    SendMessageW, SetCursor, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos,
    SetWindowTextW, ShowWindow, TPM_LEFTALIGN,
    TPM_RETURNCMD, TPM_TOPALIGN, TrackPopupMenu, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_APP, WM_CHAR, WM_CLOSE, WM_CREATE, WM_CTLCOLOREDIT, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SETCURSOR,
    WM_SETFONT, WM_SIZE, WM_SYSKEYDOWN, WM_TIMER, WNDCLASSW, WNDPROC, WS_CHILD, WS_CLIPCHILDREN,
    WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};
use windows_core::{PCWSTR, w};

use crate::adblock;
use crate::html::{self, BannerAction, Document};
use crate::lite_view::{self, HitAction, LiteViewState};
use crate::metrics::{self, MemorySnapshot};
use crate::net;
use crate::storage::{MAX_TOTAL_DISK_MB, Storage};
use crate::url_util::{normalize_omnibox_input, percent_encode_query, recommends_full_engine};
use crate::webview::{
    self, EventQueue, WM_FERRO_SHORTCUT, WM_FERRO_WV_EVENT, WebViewEvent, WebViewInstance,
};

const WM_FERRO_LITE_DONE: u32 = WM_APP + 11;
const WM_FERRO_ADDR_ENTER: u32 = WM_APP + 12;
const WM_FERRO_ADDR_ESC: u32 = WM_APP + 13;

const TIMER_METRICS: usize = 1;
const TIMER_HIBERNATE: usize = 2;
const TIMER_SELFTEST: usize = 3;
const TIMER_DEFERRED_INIT: usize = 4;

const HIBERNATE_IDLE_SECS: u64 = 60;
const LITE_CACHE_MAX_PAGES: usize = 8;
const LITE_CACHE_TTL_SECS: u64 = 60;

const ID_ADDR_EDIT: isize = 1001;

const MENU_BOOKMARKS: u32 = 2001;
const MENU_HISTORY: u32 = 2002;
const MENU_ABOUT: u32 = 2003;
const MENU_NEW_FULL_TAB: u32 = 2004;
const MENU_ZOOM_IN: u32 = 2005;
const MENU_ZOOM_OUT: u32 = 2006;
const MENU_ZOOM_RESET: u32 = 2007;
const MENU_TRIM_RAM: u32 = 2008;
const MENU_CLEAR_CACHE: u32 = 2009;

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

// Google Chrome Material You Dark palette
const COL_CHROME_BG: COLORREF = rgb(32, 33, 36);     // #202124 Tab strip & omnibox
const COL_TOOLBAR_BG: COLORREF = rgb(53, 54, 58);    // #35363A Seamless active tab + toolbar
const COL_TAB_ACTIVE: COLORREF = rgb(53, 54, 58);    // #35363A Merges with toolbar
const COL_TAB_HOVER: COLORREF = rgb(45, 46, 50);     // #2D2E32 Soft inactive tab hover
const COL_BTN_HOVER: COLORREF = rgb(72, 74, 80);     // #484A50 Circular icon hover
const COL_ADDR_BG: COLORREF = rgb(32, 33, 36);       // #202124 Pill omnibox fill
const COL_BORDER: COLORREF = rgb(75, 78, 84);        // #4B4E54 Subtle separator
const COL_DIVIDER: COLORREF = rgb(60, 64, 67);       // #3C4043 Hairline
const COL_TEXT: COLORREF = rgb(232, 234, 237);       // #E8EAED Chrome primary text
const COL_TEXT_BRIGHT: COLORREF = rgb(255, 255, 255);// #FFFFFF Crisp white
const COL_MUTED: COLORREF = rgb(154, 160, 166);      // #9AA0A6 Secondary icons/text
const COL_DISABLED: COLORREF = rgb(105, 109, 115);   // #696D73 Disabled arrow
const COL_LITE_PILL: COLORREF = rgb(30, 70, 53);     // Soft Google Green pill
const COL_LITE_TEXT: COLORREF = rgb(129, 201, 149);  // #81C995
const COL_FULL_PILL: COLORREF = rgb(29, 58, 95);     // Soft Google Blue pill
const COL_FULL_TEXT: COLORREF = rgb(138, 180, 248);  // #8AB4F8
const COL_SHIELD_ON: COLORREF = rgb(44, 52, 84);     // Soft indigo chip
const COL_SHIELD_OFF: COLORREF = rgb(66, 68, 74);
const COL_GOLD: COLORREF = rgb(251, 188, 5);         // Google Yellow star
const COL_WARN_RED: COLORREF = rgb(242, 139, 130);   // Google Red soft
const COL_GOOD_GREEN: COLORREF = rgb(129, 201, 149); // Google Green soft

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineMode {
    Lite,
    Full,
}

#[derive(Debug, Clone)]
pub struct LaunchConfig {
    pub initial_url: String,
    pub force_mode: Option<EngineMode>,
    pub self_test_secs: Option<u64>,
    pub self_test_report_path: Option<String>,
}

struct LiteFetchDone {
    tab_id: u64,
    seq: u64,
    result: Result<Document, String>,
    requested_url: String,
}

struct Tab {
    id: u64,
    mode: EngineMode,
    url: String,
    title: String,
    loading: bool,
    fetch_seq: u64,
    // Lite Engine state
    lite_doc: Document,
    lite_view: LiteViewState,
    lite_history: Vec<String>,
    lite_hist_idx: usize,
    // Full Engine (WebView2) state
    webview: Option<WebViewInstance>,
    wv_creating: bool,
    hibernated: bool,
    wv_can_back: bool,
    wv_can_forward: bool,
    last_active: Instant,
}

impl Tab {
    fn new_home(id: u64, storage: &Storage) -> Self {
        let doc = Document::home_page(&storage.bookmarks);
        Self {
            id,
            mode: EngineMode::Lite,
            url: "ferro://home".to_string(),
            title: "New Tab".to_string(),
            loading: false,
            fetch_seq: 0,
            lite_doc: doc,
            lite_view: LiteViewState::default(),
            lite_history: vec!["ferro://home".to_string()],
            lite_hist_idx: 0,
            webview: None,
            wv_creating: false,
            hibernated: false,
            wv_can_back: false,
            wv_can_forward: false,
            last_active: Instant::now(),
        }
    }

    fn can_go_back(&self) -> bool {
        match self.mode {
            EngineMode::Lite => self.lite_hist_idx > 0,
            EngineMode::Full => self.wv_can_back,
        }
    }

    fn can_go_forward(&self) -> bool {
        match self.mode {
            EngineMode::Lite => self.lite_hist_idx + 1 < self.lite_history.len(),
            EngineMode::Full => self.wv_can_forward,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChromeHit {
    Tab(usize),
    TabClose(usize),
    NewTab,
    Back,
    Forward,
    ReloadOrStop,
    Home,
    Bookmark,
    Menu,
    ToggleEngine,
    ToggleAdblock,
    TrimRam,
}

struct ChromeButtonRect {
    rect: RECT,
    hit: ChromeHit,
    tooltip: &'static str,
}

struct BrowserApp {
    hwnd: HWND,
    addr_edit: HWND,
    addr_bg_brush: HBRUSH,
    ui_font: HFONT,
    ui_font_bold: HFONT,
    ui_font_small: HFONT,
    dpi_scale: f32,
    client_w: i32,
    client_h: i32,

    storage: Storage,
    tabs: Vec<Tab>,
    active_tab: usize,
    next_tab_id: u64,

    wv_env: Option<ICoreWebView2Environment>,
    wv_env_initializing: bool,
    wv_browser_pid: Option<u32>,
    wv_queue: EventQueue,
    lite_done_queue: Arc<Mutex<Vec<LiteFetchDone>>>,
    lite_cache: Arc<Mutex<VecDeque<(String, Document, Instant)>>>,
    prefetch_inflight: Arc<Mutex<Option<String>>>,
    deferred_loaded: bool,

    chrome_hits: Vec<ChromeButtonRect>,
    hovered_chrome: Option<ChromeHit>,
    status_left: String,
    mem_snap: MemorySnapshot,
    disk_bytes: u64,
    pointer_cursor: bool,

    launch_config: LaunchConfig,
}

static mut ORIG_ADDR_WNDPROC: WNDPROC = None;

pub fn run_browser(config: LaunchConfig) -> Result<(), String> {
    unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(PCWSTR::null())
            .map_err(|e| format!("GetModuleHandleW failed: {e}"))?
            .into();

        let class_name = w!("FerroBrowserMainWindow");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(main_wnd_proc),
            hInstance: hinstance,
            lpszClassName: class_name,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or(HCURSOR::default()),
            ..Default::default()
        };
        RegisterClassW(&wc);

        let app = Box::new(BrowserApp::new(config));
        let app_ptr = Box::into_raw(app);

        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            w!("Ferro Browser — Ultra-Light Rust Browser"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1180,
            780,
            None,
            None,
            hinstance,
            Some(app_ptr as *const _),
        )
        .map_err(|e| {
            let _ = Box::from_raw(app_ptr);
            format!("CreateWindowExW failed: {e}")
        })?;

        // First ShowWindow honors STARTUPINFO.wShowWindow (which may be SW_HIDE from script launchers);
        // calling SW_SHOW a second time guarantees the window is visibly shown on desktop.
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = UpdateWindow(hwnd);
        let _ = SetForegroundWindow(hwnd);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
            // Global browser shortcuts even while address bar or viewport has focus
            if msg.message == WM_KEYDOWN || msg.message == WM_SYSKEYDOWN {
                if handle_global_shortcut(hwnd, msg.wParam.0 as u16) {
                    continue;
                }
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

impl BrowserApp {
    fn new(config: LaunchConfig) -> Self {
        let storage = Storage::init();
        let first_tab = Tab::new_home(1, &storage);
        Self {
            hwnd: HWND::default(),
            addr_edit: HWND::default(),
            addr_bg_brush: HBRUSH::default(),
            ui_font: HFONT::default(),
            ui_font_bold: HFONT::default(),
            ui_font_small: HFONT::default(),
            dpi_scale: 1.0,
            client_w: 1180,
            client_h: 780,
            storage,
            tabs: vec![first_tab],
            active_tab: 0,
            next_tab_id: 2,
            wv_env: None,
            wv_env_initializing: false,
            wv_browser_pid: None,
            wv_queue: Rc::new(RefCell::new(VecDeque::new())),
            lite_done_queue: Arc::new(Mutex::new(Vec::new())),
            lite_cache: Arc::new(Mutex::new(VecDeque::new())),
            prefetch_inflight: Arc::new(Mutex::new(None)),
            deferred_loaded: false,
            chrome_hits: Vec::new(),
            hovered_chrome: None,
            status_left: "Ready — Lite Engine (zero Chromium processes)".to_string(),
            mem_snap: MemorySnapshot::default(),
            disk_bytes: 0,
            pointer_cursor: false,
            launch_config: config,
        }
    }

    fn tab_bar_h(&self) -> i32 {
        (38.0 * self.dpi_scale).round() as i32
    }

    fn nav_bar_h(&self) -> i32 {
        (44.0 * self.dpi_scale).round() as i32
    }

    fn chrome_h(&self) -> i32 {
        self.tab_bar_h() + self.nav_bar_h()
    }

    fn status_bar_h(&self) -> i32 {
        (24.0 * self.dpi_scale).round() as i32
    }

    fn viewport_rect(&self) -> RECT {
        RECT {
            left: 0,
            top: self.chrome_h(),
            right: self.client_w.max(1),
            bottom: (self.client_h - self.status_bar_h()).max(self.chrome_h() + 1),
        }
    }

    fn on_create(&mut self, hwnd: HWND) {
        self.hwnd = hwnd;
        unsafe {
            // Enable native Windows 10/11 Dark Title Bar to seamlessly match Chrome Dark chrome
            let dark: u32 = 1;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &dark as *const u32 as *const _,
                std::mem::size_of::<u32>() as u32,
            );
            let dpi = GetDpiForWindow(hwnd);
            self.dpi_scale = if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 };

            self.addr_bg_brush = CreateSolidBrush(COL_ADDR_BG);
            self.ui_font = make_ui_font("Segoe UI", -((14.0 * self.dpi_scale) as i32), 400);
            self.ui_font_bold = make_ui_font("Segoe UI", -((13.0 * self.dpi_scale) as i32), 600);
            self.ui_font_small = make_ui_font("Segoe UI", -((12.0 * self.dpi_scale) as i32), 400);

            // Create native Win32 Edit control for the address bar
            let hinst: HINSTANCE = GetModuleHandleW(PCWSTR::null()).unwrap_or_default().into();
            if let Ok(edit) = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("EDIT"),
                w!("ferro://home"),
                WINDOW_STYLE(
                    WS_CHILD.0 | WS_VISIBLE.0 | (ES_LEFT as u32) | (ES_AUTOHSCROLL as u32),
                ),
                140,
                42,
                500,
                24,
                hwnd,
                HMENU(ID_ADDR_EDIT as *mut _),
                hinst,
                None,
            ) {
                self.addr_edit = edit;
                SendMessageW(edit, WM_SETFONT, WPARAM(self.ui_font.0 as usize), LPARAM(1));
                let prev = SetWindowLongPtrW(edit, GWLP_WNDPROC, addr_edit_wnd_proc as *const () as isize);
                ORIG_ADDR_WNDPROC = std::mem::transmute::<isize, WNDPROC>(prev);
            }

            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            self.client_w = rc.right - rc.left;
            self.client_h = rc.bottom - rc.top;
            self.layout_controls();

            // Timers: deferred disk/RAM init after window paints (250ms), live metrics (1.5s), auto-hibernate (15s)
            SetTimer(hwnd, TIMER_DEFERRED_INIT, 250, None);
            SetTimer(hwnd, TIMER_METRICS, 1500, None);
            SetTimer(hwnd, TIMER_HIBERNATE, 15_000, None);

            if let Some(secs) = self.launch_config.self_test_secs {
                SetTimer(hwnd, TIMER_SELFTEST, (secs.max(1) * 1000) as u32, None);
            }
        }

        // Apply initial launch URL & mode if provided
        let initial_url = self.launch_config.initial_url.clone();
        let force_mode = self.launch_config.force_mode;
        if let Some(m) = force_mode {
            self.tabs[0].mode = m;
        }
        if initial_url != "ferro://home" {
            self.navigate_active(&initial_url, force_mode);
        } else if force_mode == Some(EngineMode::Full) {
            self.navigate_active("https://example.com", Some(EngineMode::Full));
        } else {
            self.sync_address_bar();
        }
    }

    fn layout_controls(&mut self) {
        let s = self.dpi_scale;
        let tab_h = self.tab_bar_h();
        let nav_h = self.nav_bar_h();
        let pad = (8.0 * s) as i32;
        let btn_w = (30.0 * s) as i32;
        let btn_h = (28.0 * s) as i32;
        let btn_y = tab_h + (nav_h - btn_h) / 2;

        // Left navigation buttons: Back, Forward, Reload, Home
        let left_end = pad + (btn_w + (4.0 * s) as i32) * 4 + (4.0 * s) as i32;

        // Right action pills: Engine, Shield, Trim, Menu (Bookmark star sits inside right edge of omnibox!)
        let menu_w = (30.0 * s) as i32;
        let trim_w = (58.0 * s) as i32;
        let ad_w = (56.0 * s) as i32;
        let eng_w = (68.0 * s) as i32;
        let gap = (6.0 * s) as i32;
        let right_total = menu_w + trim_w + ad_w + eng_w + gap * 4 + pad;

        let pill_left = left_end + (6.0 * s) as i32;
        let pill_right = (self.client_w - right_total - (6.0 * s) as i32).max(pill_left + 160);
        let addr_x = pill_left + (30.0 * s) as i32; // room for left lock/mode icon
        let addr_w = (pill_right - addr_x - (34.0 * s) as i32).max(80); // room for right ★ star inside pill
        let edit_h = (20.0 * s) as i32;
        let edit_y = tab_h + (nav_h - edit_h) / 2;

        unsafe {
            if !self.addr_edit.is_invalid() {
                let _ = SetWindowPos(
                    self.addr_edit,
                    HWND::default(),
                    addr_x,
                    edit_y,
                    addr_w,
                    edit_h,
                    windows::Win32::UI::WindowsAndMessaging::SWP_NOZORDER,
                );
            }
        }

        // Update active WebView bounds if in Full mode
        let vp = self.viewport_rect();
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            if tab.mode == EngineMode::Full {
                if let Some(ref wv) = tab.webview {
                    wv.set_bounds(vp);
                }
            }
        }

        self.rebuild_chrome_hitboxes(btn_y, btn_h, btn_w, left_end, right_total);
    }

    fn rebuild_chrome_hitboxes(
        &mut self,
        btn_y: i32,
        btn_h: i32,
        btn_w: i32,
        _left_end: i32,
        _right_total: i32,
    ) {
        self.chrome_hits.clear();
        let s = self.dpi_scale;
        let tab_h = self.tab_bar_h();
        let pad = (8.0 * s) as i32;
        let gap = (6.0 * s) as i32;

        // Tab strip hitboxes
        let new_tab_w = (30.0 * s) as i32;
        let avail_tabs_w = (self.client_w - new_tab_w - pad * 2).max(120);
        let tab_count = self.tabs.len().max(1) as i32;
        let tab_w = (avail_tabs_w / tab_count).clamp((92.0 * s) as i32, (210.0 * s) as i32);
        let mut tx = pad;
        let close_w = (20.0 * s) as i32;

        for i in 0..self.tabs.len() {
            let tab_rc = RECT {
                left: tx,
                top: (4.0 * s) as i32,
                right: tx + tab_w - (4.0 * s) as i32,
                bottom: tab_h,
            };
            let close_rc = RECT {
                left: tab_rc.right - close_w - (4.0 * s) as i32,
                top: tab_rc.top + (5.0 * s) as i32,
                right: tab_rc.right - (4.0 * s) as i32,
                bottom: tab_rc.bottom - (5.0 * s) as i32,
            };
            // Push close button BEFORE tab so hit-test matches close first
            self.chrome_hits.push(ChromeButtonRect {
                rect: close_rc,
                hit: ChromeHit::TabClose(i),
                tooltip: "Close Tab (Ctrl+W)",
            });
            self.chrome_hits.push(ChromeButtonRect {
                rect: tab_rc,
                hit: ChromeHit::Tab(i),
                tooltip: "Switch Tab",
            });
            tx += tab_w;
        }

        // "+" New Tab button
        self.chrome_hits.push(ChromeButtonRect {
            rect: RECT {
                left: tx + (2.0 * s) as i32,
                top: (5.0 * s) as i32,
                right: tx + (2.0 * s) as i32 + new_tab_w,
                bottom: tab_h - (4.0 * s) as i32,
            },
            hit: ChromeHit::NewTab,
            tooltip: "New Lite Tab (Ctrl+T)",
        });

        // Left navigation buttons
        let mut bx = pad;
        for (hit, tip) in [
            (ChromeHit::Back, "Back (Alt+Left)"),
            (ChromeHit::Forward, "Forward (Alt+Right)"),
            (ChromeHit::ReloadOrStop, "Reload / Stop (F5)"),
            (ChromeHit::Home, "Ferro Home"),
        ] {
            self.chrome_hits.push(ChromeButtonRect {
                rect: RECT {
                    left: bx,
                    top: btn_y,
                    right: bx + btn_w,
                    bottom: btn_y + btn_h,
                },
                hit,
                tooltip: tip,
            });
            bx += btn_w + (4.0 * s) as i32;
        }

        // Right toolbar chips (Chrome order: Engine, Shield, Trim, ⋮ Menu) + ★ inside right edge of omnibox
        let menu_w = (30.0 * s) as i32;
        let trim_w = (58.0 * s) as i32;
        let ad_w = (56.0 * s) as i32;
        let eng_w = (68.0 * s) as i32;

        let mut rx = self.client_w - pad;
        for (w_px, hit, tip) in [
            (menu_w, ChromeHit::Menu, "Customize and control Ferro (Bookmarks, History, Zoom)"),
            (trim_w, ChromeHit::TrimRam, "Hibernate idle tabs & trim RAM (Ctrl+Shift+M)"),
            (ad_w, ChromeHit::ToggleAdblock, "Toggle Native Ad & Tracker Blocker"),
            (eng_w, ChromeHit::ToggleEngine, "Toggle Lite Engine (<=40MB RAM) / Full WebView2 (Ctrl+Shift+E)"),
        ] {
            self.chrome_hits.push(ChromeButtonRect {
                rect: RECT {
                    left: rx - w_px,
                    top: btn_y,
                    right: rx,
                    bottom: btn_y + btn_h,
                },
                hit,
                tooltip: tip,
            });
            rx -= w_px + gap;
        }

        // Bookmark ★ star sits cleanly inside the right edge of the Chrome pill omnibox
        let star_d = (26.0 * s) as i32;
        let star_right = rx - (10.0 * s) as i32;
        let star_y = btn_y + (btn_h - star_d) / 2;
        self.chrome_hits.push(ChromeButtonRect {
            rect: RECT {
                left: star_right - star_d,
                top: star_y,
                right: star_right,
                bottom: star_y + star_d,
            },
            hit: ChromeHit::Bookmark,
            tooltip: "Bookmark this tab (Ctrl+D)",
        });
    }

    fn invalidate(&self) {
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn sync_address_bar(&self) {
        if let Some(tab) = self.tabs.get(self.active_tab) {
            let wide: Vec<u16> = tab.url.encode_utf16().chain(std::iter::once(0)).collect();
            unsafe {
                let _ = SetWindowTextW(self.addr_edit, PCWSTR(wide.as_ptr()));
            }
            let title_str = format!(
                "{} [{}] — Ferro Browser",
                tab.title,
                if tab.mode == EngineMode::Lite { "Lite" } else { "Full" }
            );
            let title_w: Vec<u16> = title_str.encode_utf16().chain(std::iter::once(0)).collect();
            unsafe {
                let _ = SetWindowTextW(self.hwnd, PCWSTR(title_w.as_ptr()));
            }
        }
    }

    fn read_address_bar(&self) -> String {
        unsafe {
            let len = GetWindowTextLengthW(self.addr_edit);
            if len <= 0 {
                return String::new();
            }
            let mut buf = vec![0u16; (len + 1) as usize];
            let copied = GetWindowTextW(self.addr_edit, &mut buf);
            String::from_utf16_lossy(&buf[..copied as usize])
        }
    }

    fn focus_address_bar(&self) {
        unsafe {
            let _ = SetFocus(self.addr_edit);
            SendMessageW(self.addr_edit, EM_SETSEL, WPARAM(0), LPARAM(-1));
        }
    }

    fn open_new_tab(&mut self, url: Option<String>, mode: EngineMode) {
        let id = self.next_tab_id;
        self.next_tab_id += 1;

        // Hide & suspend outgoing Full tab
        if let Some(old) = self.tabs.get_mut(self.active_tab) {
            if let Some(ref mut wv) = old.webview {
                wv.hide_and_suspend();
            }
        }

        let mut tab = Tab::new_home(id, &self.storage);
        tab.mode = mode;
        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
        self.layout_controls();

        if let Some(u) = url {
            self.navigate_active(&u, Some(mode));
        } else {
            self.sync_address_bar();
            self.focus_address_bar();
            self.invalidate();
        }
    }

    fn switch_to_tab(&mut self, idx: usize) {
        if idx >= self.tabs.len() || idx == self.active_tab {
            return;
        }
        // Suspend outgoing Full tab immediately to shed memory
        if let Some(old) = self.tabs.get_mut(self.active_tab) {
            old.last_active = Instant::now();
            if let Some(ref mut wv) = old.webview {
                wv.hide_and_suspend();
            }
        }

        self.active_tab = idx;
        let vp = self.viewport_rect();
        let needs_wake = {
            let tab = &mut self.tabs[idx];
            tab.last_active = Instant::now();
            if tab.mode == EngineMode::Full {
                if let Some(ref mut wv) = tab.webview {
                    wv.show(vp);
                    false
                } else {
                    true
                }
            } else {
                false
            }
        };

        if needs_wake {
            let tab_id = self.tabs[idx].id;
            let url = self.tabs[idx].url.clone();
            self.tabs[idx].hibernated = false;
            self.ensure_webview_for_tab(tab_id, url, true);
        }

        self.layout_controls();
        self.sync_address_bar();
        self.invalidate();
    }

    fn close_tab(&mut self, idx: usize) {
        if idx >= self.tabs.len() {
            return;
        }
        let mut removed = self.tabs.remove(idx);
        if let Some(wv) = removed.webview.take() {
            wv.close();
        }

        if self.tabs.is_empty() {
            let id = self.next_tab_id;
            self.next_tab_id += 1;
            self.tabs.push(Tab::new_home(id, &self.storage));
            self.active_tab = 0;
        } else if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        } else if idx < self.active_tab {
            self.active_tab -= 1;
        }

        // Show new active Full tab if needed
        let vp = self.viewport_rect();
        let wake_info = {
            let active = &mut self.tabs[self.active_tab];
            active.last_active = Instant::now();
            if active.mode == EngineMode::Full {
                if let Some(ref mut wv) = active.webview {
                    wv.show(vp);
                    None
                } else {
                    active.hibernated = false;
                    Some((active.id, active.url.clone()))
                }
            } else {
                None
            }
        };
        if let Some((tid, u)) = wake_info {
            self.ensure_webview_for_tab(tid, u, true);
        }

        self.maybe_release_unused_webview_env();
        self.layout_controls();
        self.sync_address_bar();
        self.invalidate();
    }

    /// If ZERO tabs use Full WebView2 mode, drop the WebView2 environment & trim RAM back to <= 20 MB!
    fn maybe_release_unused_webview_env(&mut self) {
        let any_full_alive = self
            .tabs
            .iter()
            .any(|t| t.mode == EngineMode::Full && (t.webview.is_some() || t.wv_creating));
        if !any_full_alive {
            self.wv_env = None;
            self.wv_env_initializing = false;
            self.wv_browser_pid = None;
            metrics::trim_working_sets(None);
        }
    }

    fn navigate_active(&mut self, raw_input: &str, force_mode: Option<EngineMode>) {
        let cur_mode = self.tabs[self.active_tab].mode;
        let prefer_lite = matches!(force_mode.unwrap_or(cur_mode), EngineMode::Lite);
        let url = normalize_omnibox_input(raw_input, prefer_lite);

        // Internal ferro:// pages ALWAYS render in ultra-fast Pure-Rust Lite Engine (0 Chromium!)
        if url.starts_with("ferro://") {
            if !self.deferred_loaded {
                self.storage.load_deferred();
                self.deferred_loaded = true;
            }
            let tab = &mut self.tabs[self.active_tab];
            if let Some(wv) = tab.webview.take() {
                wv.close();
            }
            tab.mode = EngineMode::Lite;
            tab.hibernated = false;
            tab.loading = false;
            tab.url = url.clone();
            tab.lite_view.reset_for_new_page();
            tab.lite_doc = match url.as_str() {
                "ferro://bookmarks" => Document::bookmarks_page(&self.storage.bookmarks),
                "ferro://history" => Document::history_page(&self.storage.history),
                "ferro://about" => Document::about_page(),
                _ => Document::home_page(&self.storage.bookmarks),
            };
            tab.title = tab.lite_doc.title.clone();
            Self::push_lite_history(tab, &url);
            self.maybe_release_unused_webview_env();
            self.status_left = "Lite Engine — internal page (0 ms)".to_string();
            self.sync_address_bar();
            self.invalidate();
            return;
        }

        // Decide target engine: respect explicit mode override; auto-upgrade known video/SPA apps unless forced Lite
        let target_mode = match force_mode {
            Some(m) => m,
            None => {
                if cur_mode == EngineMode::Full {
                    EngineMode::Full
                } else if recommends_full_engine(&url) {
                    EngineMode::Full
                } else {
                    EngineMode::Lite
                }
            }
        };

        let tab_id = self.tabs[self.active_tab].id;
        match target_mode {
            EngineMode::Lite => {
                // Fast-path: check bounded in-memory LRU cache (prefetched hover links + Back/Forward = <1ms!)
                let cached_doc = self.take_cached_lite_doc(&url);
                let tab = &mut self.tabs[self.active_tab];
                if let Some(wv) = tab.webview.take() {
                    wv.close();
                }
                tab.mode = EngineMode::Lite;
                tab.hibernated = false;
                tab.url = url.clone();
                tab.fetch_seq += 1;
                tab.lite_view.reset_for_new_page();
                Self::push_lite_history(tab, &url);

                if let Some(doc) = cached_doc {
                    let kb = doc.bytes_read as f64 / 1024.0;
                    let title = doc.title.clone();
                    let final_url = doc.url.clone();
                    tab.url = final_url.clone();
                    tab.title = title.clone();
                    tab.loading = false;
                    tab.lite_doc = doc;
                    self.storage.record_visit(&title, &final_url);
                    self.maybe_release_unused_webview_env();
                    self.status_left = format!("⚡ Lite instant cache (<1 ms, {kb:.1} KB)");
                    self.sync_address_bar();
                    self.invalidate();
                    return;
                }

                tab.title = format!("Loading {url}");
                tab.loading = true;
                let seq = tab.fetch_seq;
                tab.lite_doc = Document::loading(&url);

                self.maybe_release_unused_webview_env();
                self.status_left = format!("⚡ Lite fetching {url}...");
                self.sync_address_bar();
                self.invalidate();

                let queue = self.lite_done_queue.clone();
                let cache = self.lite_cache.clone();
                let hwnd_val = self.hwnd.0 as isize;
                let req_url = url.clone();
                std::thread::spawn(move || {
                    let res = match net::fetch_url(&req_url) {
                        Ok(resp) => {
                            let doc = html::parse_html(
                                &resp.final_url,
                                &resp.body,
                                &resp.content_type,
                                resp.status_code,
                                resp.elapsed_ms,
                                resp.bytes_read,
                            );
                            store_cached_lite_doc(&cache, &req_url, &doc);
                            if doc.url != req_url {
                                store_cached_lite_doc(&cache, &doc.url, &doc);
                            }
                            Ok(doc)
                        }
                        Err(e) => Err(e),
                    };
                    if let Ok(mut q) = queue.lock() {
                        q.push(LiteFetchDone {
                            tab_id,
                            seq,
                            result: res,
                            requested_url: req_url,
                        });
                    }
                    unsafe {
                        let _ = PostMessageW(
                            HWND(hwnd_val as *mut _),
                            WM_FERRO_LITE_DONE,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                });
            }
            EngineMode::Full => {
                let vp = self.viewport_rect();
                let has_wv = {
                    let tab = &mut self.tabs[self.active_tab];
                    tab.mode = EngineMode::Full;
                    tab.hibernated = false;
                    tab.url = url.clone();
                    tab.loading = true;
                    if let Some(ref mut wv) = tab.webview {
                        wv.show(vp);
                        wv.navigate(&url);
                        true
                    } else {
                        false
                    }
                };
                self.status_left = format!("🌐 Full Engine loading {url}...");
                self.sync_address_bar();
                if !has_wv {
                    self.ensure_webview_for_tab(tab_id, url, true);
                }
                self.invalidate();
            }
        }
    }

    fn push_lite_history(tab: &mut Tab, url: &str) {
        if tab.lite_history.get(tab.lite_hist_idx).map(|s| s.as_str()) == Some(url) {
            return;
        }
        tab.lite_history.truncate(tab.lite_hist_idx + 1);
        tab.lite_history.push(url.to_string());
        tab.lite_hist_idx = tab.lite_history.len() - 1;
    }

    fn toggle_active_engine(&mut self) {
        let tab = &self.tabs[self.active_tab];
        let cur_url = tab.url.clone();
        let next_mode = match tab.mode {
            EngineMode::Lite => EngineMode::Full,
            EngineMode::Full => EngineMode::Lite,
        };
        if cur_url.starts_with("ferro://") && next_mode == EngineMode::Full {
            self.navigate_active("https://duckduckgo.com", Some(EngineMode::Full));
        } else {
            self.navigate_active(&cur_url, Some(next_mode));
        }
    }

    fn ensure_webview_for_tab(&mut self, tab_id: u64, url: String, show_immediately: bool) {
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
            if tab.wv_creating || tab.webview.is_some() {
                return;
            }
            tab.wv_creating = true;
        }

        if let Some(ref env) = self.wv_env {
            let vp = self.viewport_rect();
            webview::create_controller(
                env,
                self.hwnd,
                tab_id,
                url,
                vp,
                show_immediately,
                self.wv_queue.clone(),
            );
        } else if !self.wv_env_initializing {
            self.wv_env_initializing = true;
            self.status_left = "Initializing Ultra-Tuned WebView2 Engine...".to_string();
            webview::init_environment(
                self.hwnd,
                &self.storage.webview_udf_dir,
                self.wv_queue.clone(),
            );
        }
    }

    fn drain_lite_results(&mut self) {
        let items: Vec<LiteFetchDone> = {
            let Ok(mut q) = self.lite_done_queue.lock() else {
                return;
            };
            std::mem::take(&mut *q)
        };

        for done in items {
            let Some(idx) = self.tabs.iter().position(|t| t.id == done.tab_id) else {
                continue;
            };
            let tab = &mut self.tabs[idx];
            if tab.fetch_seq != done.seq || tab.mode != EngineMode::Lite {
                continue;
            }
            tab.loading = false;
            match done.result {
                Ok(doc) => {
                    let kb = doc.bytes_read as f64 / 1024.0;
                    let ms = doc.load_ms;
                    let code = doc.status_code;
                    let final_url = doc.url.clone();
                    let title = doc.title.clone();
                    tab.url = final_url.clone();
                    tab.title = title.clone();
                    tab.lite_doc = doc;
                    self.storage.record_visit(&title, &final_url);
                    if idx == self.active_tab {
                        self.status_left = format!("⚡ Lite HTTP {code} in {ms} ms ({kb:.1} KB)");
                        self.sync_address_bar();
                    }
                }
                Err(err) => {
                    tab.title = "Load Error".to_string();
                    tab.lite_doc = Document::error_page(&done.requested_url, &err);
                    if idx == self.active_tab {
                        self.status_left = format!("Lite error: {err}");
                        self.sync_address_bar();
                    }
                }
            }
        }
        self.invalidate();
    }

    fn drain_webview_events(&mut self) {
        let mut pending = Vec::new();
        {
            let mut q = self.wv_queue.borrow_mut();
            while let Some(ev) = q.pop_front() {
                pending.push(ev);
            }
        }

        for ev in pending {
            match ev {
                WebViewEvent::EnvironmentReady(res) => {
                    self.wv_env_initializing = false;
                    match res {
                        Ok(env) => {
                            self.wv_env = Some(env.clone());
                            // Spawn controllers for any waiting Full tabs
                            let vp = self.viewport_rect();
                            let active_id = self.tabs.get(self.active_tab).map(|t| t.id);
                            let waiting: Vec<(u64, String)> = self
                                .tabs
                                .iter()
                                .filter(|t| t.mode == EngineMode::Full && t.webview.is_none() && t.wv_creating)
                                .map(|t| (t.id, t.url.clone()))
                                .collect();
                            for (tid, url) in waiting {
                                webview::create_controller(
                                    &env,
                                    self.hwnd,
                                    tid,
                                    url,
                                    vp,
                                    Some(tid) == active_id,
                                    self.wv_queue.clone(),
                                );
                            }
                        }
                        Err(e) => {
                            self.status_left = e.clone();
                            // Fall back waiting tabs to Lite error banner
                            for tab in &mut self.tabs {
                                if tab.wv_creating {
                                    tab.wv_creating = false;
                                    tab.mode = EngineMode::Lite;
                                    tab.loading = false;
                                    tab.lite_doc = Document::error_page(&tab.url, &e);
                                }
                            }
                        }
                    }
                }
                WebViewEvent::ControllerReady { tab_id, result } => {
                    if let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) {
                        self.tabs[idx].wv_creating = false;
                        match result {
                            Ok(mut inst) => {
                                let vp = self.viewport_rect();
                                if idx == self.active_tab && self.tabs[idx].mode == EngineMode::Full {
                                    inst.show(vp);
                                } else {
                                    inst.hide_and_suspend();
                                }
                                self.tabs[idx].webview = Some(inst);
                            }
                            Err(e) => {
                                self.tabs[idx].mode = EngineMode::Lite;
                                self.tabs[idx].loading = false;
                                self.tabs[idx].lite_doc = Document::error_page(&self.tabs[idx].url, &e);
                                self.status_left = e;
                            }
                        }
                    }
                }
                WebViewEvent::BrowserPid(pid) => {
                    self.wv_browser_pid = Some(pid);
                }
                WebViewEvent::NavigationStarting { tab_id, url } => {
                    if let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) {
                        self.tabs[idx].loading = true;
                        self.tabs[idx].url = url.clone();
                        if idx == self.active_tab {
                            self.status_left = format!("🌐 Loading {url}...");
                            self.sync_address_bar();
                        }
                    }
                }
                WebViewEvent::NavigationCompleted { tab_id, success } => {
                    if let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) {
                        self.tabs[idx].loading = false;
                        let title = self.tabs[idx].title.clone();
                        let url = self.tabs[idx].url.clone();
                        if success {
                            self.storage.record_visit(&title, &url);
                        }
                        if idx == self.active_tab {
                            self.status_left = if success {
                                format!("🌐 Ready — Ads blocked: {}", adblock::blocked_count())
                            } else {
                                "🌐 Navigation failed".to_string()
                            };
                        }
                    }
                }
                WebViewEvent::SourceChanged { tab_id, url } => {
                    if let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) {
                        self.tabs[idx].url = url;
                        if idx == self.active_tab {
                            self.sync_address_bar();
                        }
                    }
                }
                WebViewEvent::TitleChanged { tab_id, title } => {
                    if let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) {
                        if !title.is_empty() {
                            self.tabs[idx].title = title;
                            if idx == self.active_tab {
                                self.sync_address_bar();
                            }
                        }
                    }
                }
                WebViewEvent::HistoryChanged {
                    tab_id,
                    can_back,
                    can_forward,
                } => {
                    if let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) {
                        self.tabs[idx].wv_can_back = can_back;
                        self.tabs[idx].wv_can_forward = can_forward;
                    }
                }
                WebViewEvent::NewWindowRequested { url } => {
                    self.open_new_tab(Some(url), EngineMode::Full);
                }
                WebViewEvent::StatusTextChanged { tab_id, text } => {
                    if self.tabs.get(self.active_tab).map(|t| t.id) == Some(tab_id) {
                        if !text.is_empty() {
                            self.status_left = text;
                        }
                    }
                }
            }
        }
        self.invalidate();
    }

    fn go_back(&mut self) {
        let tab = &mut self.tabs[self.active_tab];
        match tab.mode {
            EngineMode::Full => {
                if let Some(ref wv) = tab.webview {
                    wv.go_back();
                }
            }
            EngineMode::Lite => {
                if tab.lite_hist_idx > 0 {
                    tab.lite_hist_idx -= 1;
                    let url = tab.lite_history[tab.lite_hist_idx].clone();
                    self.navigate_active(&url, Some(EngineMode::Lite));
                }
            }
        }
    }

    fn go_forward(&mut self) {
        let tab = &mut self.tabs[self.active_tab];
        match tab.mode {
            EngineMode::Full => {
                if let Some(ref wv) = tab.webview {
                    wv.go_forward();
                }
            }
            EngineMode::Lite => {
                if tab.lite_hist_idx + 1 < tab.lite_history.len() {
                    tab.lite_hist_idx += 1;
                    let url = tab.lite_history[tab.lite_hist_idx].clone();
                    self.navigate_active(&url, Some(EngineMode::Lite));
                }
            }
        }
    }

    fn reload_or_stop(&mut self) {
        let (mode, loading, url) = {
            let t = &self.tabs[self.active_tab];
            (t.mode, t.loading, t.url.clone())
        };
        match mode {
            EngineMode::Full => {
                if let Some(ref wv) = self.tabs[self.active_tab].webview {
                    if loading {
                        wv.stop();
                    } else {
                        wv.reload();
                    }
                }
            }
            EngineMode::Lite => {
                if loading {
                    self.tabs[self.active_tab].loading = false;
                    self.tabs[self.active_tab].fetch_seq += 1;
                    self.status_left = "Stopped".to_string();
                } else {
                    self.evict_cached_lite_doc(&url);
                    self.navigate_active(&url, Some(EngineMode::Lite));
                }
            }
        }
        self.invalidate();
    }

    fn toggle_bookmark(&mut self) {
        let (title, url) = {
            let t = &self.tabs[self.active_tab];
            (t.title.clone(), t.url.clone())
        };
        let added = self.storage.toggle_bookmark(&title, &url);
        self.status_left = if added {
            format!("★ Bookmarked: {title}")
        } else {
            "Removed bookmark".to_string()
        };
        self.invalidate();
    }

    fn hibernate_background_tabs(&mut self, force_all_bg: bool) -> usize {
        let mut count = 0;
        let now = Instant::now();
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            if i == self.active_tab || tab.mode != EngineMode::Full {
                continue;
            }
            let idle = now.duration_since(tab.last_active).as_secs();
            if (force_all_bg || idle >= HIBERNATE_IDLE_SECS) && tab.webview.is_some() {
                if let Some(wv) = tab.webview.take() {
                    wv.close();
                }
                tab.hibernated = true;
                count += 1;
            }
        }
        if count > 0 {
            self.maybe_release_unused_webview_env();
        }
        count
    }

    fn trim_ram_now(&mut self) {
        let hibernated = self.hibernate_background_tabs(true);
        if let Ok(mut cache) = self.lite_cache.lock() {
            cache.clear();
        }
        if let Some(tab) = self.tabs.get(self.active_tab) {
            if let Some(ref wv) = tab.webview {
                wv.hint_low_memory();
            }
        }
        metrics::trim_working_sets(self.wv_browser_pid);
        self.storage.enforce_disk_quota();
        self.refresh_metrics();
        self.status_left = format!(
            "🧹 RAM trimmed ({hibernated} tab hibernated) — Private: {:.1} MB | WS: {:.1} MB",
            self.mem_snap.total_private_mb(),
            self.mem_snap.total_ws_mb()
        );
        self.invalidate();
    }

    fn take_cached_lite_doc(&self, url: &str) -> Option<Document> {
        let now = Instant::now();
        let mut cache = self.lite_cache.lock().ok()?;
        cache.retain(|(_, _, ts)| now.duration_since(*ts).as_secs() <= LITE_CACHE_TTL_SECS);
        cache.iter().find(|(u, _, _)| u == url).map(|(_, d, _)| d.clone())
    }

    fn evict_cached_lite_doc(&self, url: &str) {
        if let Ok(mut cache) = self.lite_cache.lock() {
            cache.retain(|(u, _, _)| u != url);
        }
    }

    fn maybe_prefetch_hover(&self, url: &str) {
        if !(url.starts_with("http://") || url.starts_with("https://")) || recommends_full_engine(url) {
            return;
        }
        if self.take_cached_lite_doc(url).is_some() {
            return;
        }
        let Ok(mut slot) = self.prefetch_inflight.lock() else {
            return;
        };
        if slot.is_some() {
            return;
        }
        *slot = Some(url.to_string());
        drop(slot);

        let target = url.to_string();
        let cache = self.lite_cache.clone();
        let inflight = self.prefetch_inflight.clone();
        std::thread::spawn(move || {
            if let Ok(resp) = net::fetch_url(&target) {
                let doc = html::parse_html(
                    &resp.final_url,
                    &resp.body,
                    &resp.content_type,
                    resp.status_code,
                    resp.elapsed_ms,
                    resp.bytes_read,
                );
                store_cached_lite_doc(&cache, &target, &doc);
                if doc.url != target {
                    store_cached_lite_doc(&cache, &doc.url, &doc);
                }
            }
            if let Ok(mut s) = inflight.lock() {
                *s = None;
            }
        });
    }

    fn refresh_metrics(&mut self) {
        self.mem_snap = metrics::sample_memory(self.wv_browser_pid);
        self.disk_bytes = self.storage.total_disk_bytes();
        self.storage.enforce_disk_quota();
    }

    fn adjust_zoom(&mut self, delta: f64, reset: bool) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            if let Some(ref mut wv) = tab.webview {
                let next = if reset { 1.0 } else { wv.zoom + delta };
                wv.set_zoom(next);
                self.status_left = format!("Zoom: {:.0}%", wv.zoom * 100.0);
            }
        }
        self.invalidate();
    }

    fn show_menu(&mut self, anchor_x: i32, anchor_y: i32) {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return;
            };
            let _ = AppendMenuW(menu, MF_STRING, MENU_BOOKMARKS as usize, w!("★  Bookmarks (ferro://bookmarks)"));
            let _ = AppendMenuW(menu, MF_STRING, MENU_HISTORY as usize, w!("🕘 History (ferro://history)"));
            let _ = AppendMenuW(menu, MF_STRING, MENU_NEW_FULL_TAB as usize, w!("🌐 New Full WebView2 Tab"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, MENU_ZOOM_IN as usize, w!("Zoom In (+)"));
            let _ = AppendMenuW(menu, MF_STRING, MENU_ZOOM_OUT as usize, w!("Zoom Out (-)"));
            let _ = AppendMenuW(menu, MF_STRING, MENU_ZOOM_RESET as usize, w!("Reset Zoom (100%)"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, MENU_TRIM_RAM as usize, w!("🧹 Trim RAM & Hibernate Tabs"));
            let _ = AppendMenuW(menu, MF_STRING, MENU_CLEAR_CACHE as usize, w!("💾 Enforce Disk Quota (<100 MB)"));
            let _ = AppendMenuW(menu, MF_STRING, MENU_ABOUT as usize, w!("ℹ  About Ferro Browser"));

            let mut pt = POINT {
                x: anchor_x,
                y: anchor_y,
            };
            let _ = windows::Win32::Graphics::Gdi::ClientToScreen(self.hwnd, &mut pt);
            let cmd = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(menu);

            match cmd.0 as u32 {
                MENU_BOOKMARKS => self.navigate_active("ferro://bookmarks", Some(EngineMode::Lite)),
                MENU_HISTORY => self.navigate_active("ferro://history", Some(EngineMode::Lite)),
                MENU_ABOUT => self.navigate_active("ferro://about", Some(EngineMode::Lite)),
                MENU_NEW_FULL_TAB => self.open_new_tab(Some("https://duckduckgo.com".into()), EngineMode::Full),
                MENU_ZOOM_IN => self.adjust_zoom(0.1, false),
                MENU_ZOOM_OUT => self.adjust_zoom(-0.1, false),
                MENU_ZOOM_RESET => self.adjust_zoom(0.0, true),
                MENU_TRIM_RAM => self.trim_ram_now(),
                MENU_CLEAR_CACHE => {
                    self.storage.enforce_disk_quota();
                    self.refresh_metrics();
                    self.status_left = format!(
                        "Disk usage: {:.2} / {:.0} MB",
                        self.disk_bytes as f64 / (1024.0 * 1024.0),
                        MAX_TOTAL_DISK_MB
                    );
                    self.invalidate();
                }
                _ => {}
            }
        }
    }

    fn on_left_click(&mut self, x: i32, y: i32) {
        // 1. Check chrome buttons / tabs
        let hit_match = self
            .chrome_hits
            .iter()
            .find(|b| x >= b.rect.left && x <= b.rect.right && y >= b.rect.top && y <= b.rect.bottom)
            .map(|b| (b.hit, b.rect));

        if let Some((hit, rect)) = hit_match {
            match hit {
                ChromeHit::Tab(i) => self.switch_to_tab(i),
                ChromeHit::TabClose(i) => self.close_tab(i),
                ChromeHit::NewTab => self.open_new_tab(None, EngineMode::Lite),
                ChromeHit::Back => self.go_back(),
                ChromeHit::Forward => self.go_forward(),
                ChromeHit::ReloadOrStop => self.reload_or_stop(),
                ChromeHit::Home => self.navigate_active("ferro://home", Some(EngineMode::Lite)),
                ChromeHit::Bookmark => self.toggle_bookmark(),
                ChromeHit::Menu => self.show_menu(rect.left, rect.bottom + 2),
                ChromeHit::ToggleEngine => self.toggle_active_engine(),
                ChromeHit::ToggleAdblock => {
                    let on = adblock::toggle();
                    self.status_left = format!(
                        "🛡 Native Ad & Tracker Blocker: {}",
                        if on { "ON" } else { "OFF" }
                    );
                    self.invalidate();
                }
                ChromeHit::TrimRam => self.trim_ram_now(),
            }
            return;
        }

        // 2. Check Lite Engine viewport hitboxes
        let vp = self.viewport_rect();
        if y >= vp.top && y <= vp.bottom && self.tabs[self.active_tab].mode == EngineMode::Lite {
            let action = self.tabs[self.active_tab]
                .lite_view
                .hit_test(x, y)
                .map(|hb| hb.action.clone());

            self.tabs[self.active_tab].lite_view.search_input_focused = false;
            unsafe {
                let _ = SetFocus(self.hwnd);
            }

            if let Some(act) = action {
                match act {
                    HitAction::Navigate(target) => {
                        self.navigate_active(&target, None);
                    }
                    HitAction::Banner(BannerAction::SwitchToFull) => {
                        let cur_url = self.tabs[self.active_tab].url.clone();
                        self.navigate_active(&cur_url, Some(EngineMode::Full));
                    }
                    HitAction::FocusSearchInput => {
                        self.tabs[self.active_tab].lite_view.search_input_focused = true;
                        self.invalidate();
                    }
                    HitAction::SubmitSearch {
                        action_url,
                        param_name,
                    } => {
                        let q = self.tabs[self.active_tab]
                            .lite_view
                            .search_input_text
                            .trim()
                            .to_string();
                        if !q.is_empty() {
                            let sep = if action_url.contains('?') { '&' } else { '?' };
                            let url = format!("{action_url}{sep}{param_name}={}", percent_encode_query(&q));
                            self.navigate_active(&url, Some(EngineMode::Lite));
                        }
                    }
                }
            } else {
                self.invalidate();
            }
        }
    }

    fn on_middle_click(&mut self, x: i32, y: i32) {
        let hit = self
            .chrome_hits
            .iter()
            .find(|b| x >= b.rect.left && x <= b.rect.right && y >= b.rect.top && y <= b.rect.bottom)
            .map(|b| b.hit);
        if let Some(ChromeHit::Tab(i) | ChromeHit::TabClose(i)) = hit {
            self.close_tab(i);
        }
    }

    fn on_mouse_move(&mut self, x: i32, y: i32) {
        let mut need_repaint = false;
        let mut want_hand = false;

        let chrome_match = self
            .chrome_hits
            .iter()
            .find(|b| x >= b.rect.left && x <= b.rect.right && y >= b.rect.top && y <= b.rect.bottom)
            .map(|b| (b.hit, b.tooltip));

        let next_hover = chrome_match.map(|(h, _)| h);
        if next_hover != self.hovered_chrome {
            self.hovered_chrome = next_hover;
            if let Some((_, tip)) = chrome_match {
                self.status_left = tip.to_string();
            }
            need_repaint = true;
        }
        if chrome_match.is_some() {
            want_hand = true;
        }

        if self.tabs[self.active_tab].mode == EngineMode::Lite {
            let vp = self.viewport_rect();
            if y >= vp.top && y <= vp.bottom {
                let hit_info = self.tabs[self.active_tab]
                    .lite_view
                    .hit_test(x, y)
                    .map(|hb| hb.hover_text.clone());
                if hit_info.is_some() {
                    want_hand = true;
                }
                if self.tabs[self.active_tab].lite_view.hovered_url != hit_info {
                    if let Some(ref txt) = hit_info {
                        self.status_left = txt.clone();
                        self.maybe_prefetch_hover(txt);
                    }
                    self.tabs[self.active_tab].lite_view.hovered_url = hit_info;
                    need_repaint = true;
                }
            }
        }

        self.pointer_cursor = want_hand;
        if need_repaint {
            self.invalidate();
        }
    }

    fn on_mouse_wheel(&mut self, delta: i16) {
        if self.tabs[self.active_tab].mode == EngineMode::Lite {
            let vp = self.viewport_rect();
            let vh = vp.bottom - vp.top;
            let step = -(delta as i32) * 56 / 120;
            self.tabs[self.active_tab].lite_view.scroll_by(step, vh);
            self.invalidate();
        }
    }

    fn on_char(&mut self, ch: u16) {
        let tab = &mut self.tabs[self.active_tab];
        if tab.mode != EngineMode::Lite || !tab.lite_view.search_input_focused {
            return;
        }
        if ch == VK_RETURN.0 {
            if let Some(url) = tab.lite_view.submit_active_search() {
                self.navigate_active(&url, Some(EngineMode::Lite));
            }
            return;
        }
        if ch == VK_BACK.0 {
            tab.lite_view.search_input_text.pop();
            self.invalidate();
            return;
        }
        if ch == VK_ESCAPE.0 {
            tab.lite_view.search_input_focused = false;
            self.invalidate();
            return;
        }
        if ch >= 32 {
            if let Some(c) = char::from_u32(ch as u32) {
                tab.lite_view.search_input_text.push(c);
                self.invalidate();
            }
        }
    }

    fn on_key_down(&mut self, vk: u16) {
        if self.tabs[self.active_tab].mode == EngineMode::Lite
            && !self.tabs[self.active_tab].lite_view.search_input_focused
        {
            let vp = self.viewport_rect();
            let vh = vp.bottom - vp.top;
            let lv = &mut self.tabs[self.active_tab].lite_view;
            match vk {
                x if x == VK_PRIOR.0 => {
                    lv.scroll_by(-(vh - 60).max(100), vh);
                    self.invalidate();
                }
                x if x == VK_NEXT.0 => {
                    lv.scroll_by((vh - 60).max(100), vh);
                    self.invalidate();
                }
                0x26 => {
                    // Up arrow
                    lv.scroll_by(-48, vh);
                    self.invalidate();
                }
                0x28 => {
                    // Down arrow
                    lv.scroll_by(48, vh);
                    self.invalidate();
                }
                _ => {}
            }
        }
    }

    fn finish_self_test(&mut self) {
        self.refresh_metrics();
        let tab = &self.tabs[self.active_tab];
        let report = format!(
            "MODE={:?}\nURL={}\nTITLE={}\nHOST_PRIV_MB={:.2}\nENGINE_PRIV_MB={:.2}\nTOTAL_PRIV_MB={:.2}\nHOST_WS_MB={:.2}\nENGINE_WS_MB={:.2}\nTOTAL_WS_MB={:.2}\nENGINE_PROCS={}\nDISK_MB={:.2}\nBLOCKED_ADS={}\n",
            tab.mode,
            tab.url,
            tab.title,
            self.mem_snap.host_private_mb(),
            self.mem_snap.engine_private_mb(),
            self.mem_snap.total_private_mb(),
            self.mem_snap.host_ws_mb(),
            self.mem_snap.engine_ws_mb(),
            self.mem_snap.total_ws_mb(),
            self.mem_snap.engine_process_count,
            self.disk_bytes as f64 / (1024.0 * 1024.0),
            adblock::blocked_count(),
        );
        if let Some(ref path) = self.launch_config.self_test_report_path {
            let _ = std::fs::write(path, &report);
        } else {
            print!("{report}");
        }
        unsafe {
            let _ = PostMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }

    unsafe fn paint(&mut self, target_hdc: HDC) {
        let s = self.dpi_scale;
        let tab_h = self.tab_bar_h();
        let chrome_h = self.chrome_h();
        let status_h = self.status_bar_h();
        let w = self.client_w.max(1);

        unsafe {
            // Double-buffer top chrome bar (tab bar + nav toolbar) for zero hover flicker
            let top_dc = CreateCompatibleDC(target_hdc);
            let top_bmp = CreateCompatibleBitmap(target_hdc, w, chrome_h.max(1));
            let old_top_bmp = SelectObject(top_dc, top_bmp);
            let hdc = top_dc;
            SetBkMode(hdc, TRANSPARENT);

            // 1. Tab bar background
            fill_rect_col(hdc, 0, 0, self.client_w, tab_h, COL_CHROME_BG);

            // 2. Navigation toolbar background (#35363A — merges seamlessly with active Chrome tab)
            fill_rect_col(hdc, 0, tab_h, self.client_w, chrome_h, COL_TOOLBAR_BG);
            draw_hline(hdc, 0, self.client_w, chrome_h - 1, COL_DIVIDER);

            // 3. Google Chrome stadium-pill Omnibox behind native EDIT control
            let mut edit_rc = RECT::default();
            if !self.addr_edit.is_invalid() {
                let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowRect(self.addr_edit, &mut edit_rc);
                let mut tl = POINT {
                    x: edit_rc.left,
                    y: edit_rc.top,
                };
                let mut br = POINT {
                    x: edit_rc.right,
                    y: edit_rc.bottom,
                };
                let _ = windows::Win32::Graphics::Gdi::ScreenToClient(self.hwnd, &mut tl);
                let _ = windows::Win32::Graphics::Gdi::ScreenToClient(self.hwnd, &mut br);
                let pill_l = tl.x - (30.0 * s) as i32;
                let pill_t = tab_h + (6.0 * s) as i32;
                let pill_r = br.x + (34.0 * s) as i32;
                let pill_b = chrome_h - (6.0 * s) as i32;
                let pill_h = (pill_b - pill_t).max(20);
                draw_rounded(hdc, pill_l, pill_t, pill_r, pill_b, COL_ADDR_BG, COL_BORDER, pill_h);

                // Left security/engine icon inside omnibox
                let active_url = &self.tabs[self.active_tab].url;
                let (badge, badge_col) = if active_url.starts_with("https://") {
                    ("🔒", COL_GOOD_GREEN)
                } else if active_url.starts_with("ferro://") {
                    ("🔍", COL_MUTED)
                } else {
                    ("⚡", COL_MUTED)
                };
                draw_centered(
                    hdc,
                    self.ui_font_small,
                    badge_col,
                    badge,
                    RECT {
                        left: pill_l + (6.0 * s) as i32,
                        top: pill_t,
                        right: tl.x - (2.0 * s) as i32,
                        bottom: pill_b,
                    },
                );
            }

            // 4. Draw Chrome Tabs and Borderless Circular / Pill Controls
            let active_idx = self.active_tab;
            let active_mode = self.tabs[active_idx].mode;
            let active_loading = self.tabs[active_idx].loading;
            let can_back = self.tabs[active_idx].can_go_back();
            let can_fwd = self.tabs[active_idx].can_go_forward();
            let is_bm = self.storage.is_bookmarked(&self.tabs[active_idx].url);
            let ad_on = adblock::is_enabled();

            for b in &self.chrome_hits {
                let hovered = self.hovered_chrome == Some(b.hit);
                match b.hit {
                    ChromeHit::Tab(i) => {
                        let is_act = i == active_idx;
                        if is_act {
                            // Seamless Chrome active tab: rounded top corners, flat bottom merging into toolbar
                            draw_rounded(
                                hdc,
                                b.rect.left,
                                b.rect.top + (2.0 * s) as i32,
                                b.rect.right,
                                tab_h + (1.0 * s) as i32,
                                COL_TAB_ACTIVE,
                                COL_TAB_ACTIVE,
                                14,
                            );
                            fill_rect_col(
                                hdc,
                                b.rect.left,
                                tab_h - (8.0 * s) as i32,
                                b.rect.right,
                                tab_h + (1.0 * s) as i32,
                                COL_TAB_ACTIVE,
                            );
                        } else if hovered {
                            draw_rounded(
                                hdc,
                                b.rect.left,
                                b.rect.top + (3.0 * s) as i32,
                                b.rect.right,
                                tab_h - (3.0 * s) as i32,
                                COL_TAB_HOVER,
                                COL_TAB_HOVER,
                                12,
                            );
                        } else if i + 1 != active_idx {
                            // Subtle vertical Chrome tab divider
                            draw_vline(hdc, b.rect.right + (1.0 * s) as i32, b.rect.top + (8.0 * s) as i32, tab_h - (8.0 * s) as i32, COL_DIVIDER);
                        }
                        if let Some(t) = self.tabs.get(i) {
                            let badge = if t.hibernated {
                                "💤 "
                            } else if t.mode == EngineMode::Lite {
                                "⚡ "
                            } else {
                                "🌐 "
                            };
                            let label = format!("{badge}{}", t.title);
                            draw_text(
                                hdc,
                                if is_act { self.ui_font_bold } else { self.ui_font_small },
                                if is_act { COL_TEXT_BRIGHT } else { COL_MUTED },
                                &label,
                                b.rect.left + (10.0 * s) as i32,
                                b.rect.top + (2.0 * s) as i32,
                                (b.rect.right - b.rect.left - (30.0 * s) as i32).max(20),
                                b.rect.bottom - b.rect.top - (2.0 * s) as i32,
                                DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
                            );
                        }
                    }
                    ChromeHit::TabClose(_) => {}
                    ChromeHit::NewTab => {
                        if hovered {
                            draw_circle_rc(hdc, b.rect, COL_BTN_HOVER);
                        }
                        draw_centered(hdc, self.ui_font_bold, COL_TEXT, "+", b.rect);
                    }
                    ChromeHit::Back => {
                        if hovered && can_back {
                            draw_circle_rc(hdc, b.rect, COL_BTN_HOVER);
                        }
                        draw_centered(hdc, self.ui_font_bold, if can_back { COL_TEXT } else { COL_DISABLED }, "←", b.rect);
                    }
                    ChromeHit::Forward => {
                        if hovered && can_fwd {
                            draw_circle_rc(hdc, b.rect, COL_BTN_HOVER);
                        }
                        draw_centered(hdc, self.ui_font_bold, if can_fwd { COL_TEXT } else { COL_DISABLED }, "→", b.rect);
                    }
                    ChromeHit::ReloadOrStop => {
                        if hovered {
                            draw_circle_rc(hdc, b.rect, COL_BTN_HOVER);
                        }
                        draw_centered(hdc, self.ui_font_bold, COL_TEXT, if active_loading { "✕" } else { "↻" }, b.rect);
                    }
                    ChromeHit::Home => {
                        if hovered {
                            draw_circle_rc(hdc, b.rect, COL_BTN_HOVER);
                        }
                        draw_centered(hdc, self.ui_font_bold, COL_TEXT, "⌂", b.rect);
                    }
                    ChromeHit::Bookmark => {
                        if hovered {
                            draw_circle_rc(hdc, b.rect, COL_BTN_HOVER);
                        }
                        draw_centered(hdc, self.ui_font_bold, if is_bm { COL_GOLD } else { COL_MUTED }, if is_bm { "★" } else { "☆" }, b.rect);
                    }
                    ChromeHit::Menu => {
                        if hovered {
                            draw_circle_rc(hdc, b.rect, COL_BTN_HOVER);
                        }
                        draw_centered(hdc, self.ui_font_bold, COL_TEXT, "⋮", b.rect);
                    }
                    ChromeHit::ToggleEngine => {
                        let (bg, fg, lbl) = match active_mode {
                            EngineMode::Lite => (COL_LITE_PILL, COL_LITE_TEXT, "⚡ Lite"),
                            EngineMode::Full => (COL_FULL_PILL, COL_FULL_TEXT, "🌐 Full"),
                        };
                        let h = b.rect.bottom - b.rect.top;
                        draw_rounded(hdc, b.rect.left, b.rect.top, b.rect.right, b.rect.bottom, bg, bg, h);
                        draw_centered(hdc, self.ui_font_bold, fg, lbl, b.rect);
                    }
                    ChromeHit::ToggleAdblock => {
                        let bg = if ad_on { COL_SHIELD_ON } else { COL_SHIELD_OFF };
                        let fg = if ad_on { COL_FULL_TEXT } else { COL_MUTED };
                        let lbl = if ad_on { "🛡 ON" } else { "🛡" };
                        let h = b.rect.bottom - b.rect.top;
                        draw_rounded(hdc, b.rect.left, b.rect.top, b.rect.right, b.rect.bottom, bg, bg, h);
                        draw_centered(hdc, self.ui_font_small, fg, lbl, b.rect);
                    }
                    ChromeHit::TrimRam => {
                        let bg = if hovered { COL_BTN_HOVER } else { COL_ADDR_BG };
                        let h = b.rect.bottom - b.rect.top;
                        draw_rounded(hdc, b.rect.left, b.rect.top, b.rect.right, b.rect.bottom, bg, COL_BORDER, h);
                        draw_centered(hdc, self.ui_font_small, COL_TEXT, "🧹 Trim", b.rect);
                    }
                }
            }
            // Second pass: circular tab close '×' icons on top of tabs
            for b in &self.chrome_hits {
                if let ChromeHit::TabClose(_) = b.hit {
                    let hovered = self.hovered_chrome == Some(b.hit);
                    if hovered {
                        draw_circle_rc(hdc, b.rect, COL_BTN_HOVER);
                    }
                    draw_centered(hdc, self.ui_font_small, if hovered { COL_WARN_RED } else { COL_MUTED }, "×", b.rect);
                }
            }

            // Blit top chrome bar cleanly onto target_hdc (WS_CLIPCHILDREN preserves addr_edit)
            let _ = BitBlt(target_hdc, 0, 0, w, chrome_h, top_dc, 0, 0, SRCCOPY);
            SelectObject(top_dc, old_top_bmp);
            let _ = DeleteObject(top_bmp);
            let _ = DeleteDC(top_dc);

            // 5. Viewport
            let vp = self.viewport_rect();
            let dpi = self.dpi_scale;
            if self.tabs[active_idx].mode == EngineMode::Lite {
                let tab = &mut self.tabs[active_idx];
                lite_view::paint_lite_document(target_hdc, vp, &tab.lite_doc, &mut tab.lite_view, dpi);
            } else if self.tabs[active_idx].webview.is_none() {
                // Placeholder while WebView2 initializes or wakes up
                fill_rect_col(target_hdc, vp.left, vp.top, vp.right, vp.bottom, rgb(15, 23, 42));
                SetBkMode(target_hdc, TRANSPARENT);
                draw_centered(
                    target_hdc,
                    self.ui_font,
                    COL_MUTED,
                    "Starting Ultra-Tuned WebView2 Engine...",
                    vp,
                );
            }

            // 6. Status Bar (double-buffered) with live RAM & Disk Telemetry HUD
            let sy = self.client_h - status_h;
            let bot_dc = CreateCompatibleDC(target_hdc);
            let bot_bmp = CreateCompatibleBitmap(target_hdc, w, status_h.max(1));
            let old_bot_bmp = SelectObject(bot_dc, bot_bmp);
            SetBkMode(bot_dc, TRANSPARENT);

            fill_rect_col(bot_dc, 0, 0, w, status_h, COL_CHROME_BG);
            draw_hline(bot_dc, 0, w, 0, COL_DIVIDER);

            let total_ram = self.mem_snap.total_private_mb();
            let host_ram = self.mem_snap.host_private_mb();
            let eng_ram = self.mem_snap.engine_private_mb();
            let disk_mb = self.disk_bytes as f64 / (1024.0 * 1024.0);
            let blocked = adblock::blocked_count();
            let hud = format!(
                "RAM: {total_ram:.1} MB (Host {host_ram:.1} + WV2 {eng_ram:.1})  |  Disk: {disk_mb:.1}/{MAX_TOTAL_DISK_MB:.0} MB  |  Blocked: {blocked}"
            );
            let hud_col = if total_ram <= 40.0 {
                COL_GOOD_GREEN
            } else {
                COL_TEXT
            };

            let right_w = (460.0 * s) as i32;
            let left_w = (self.client_w - right_w - (24.0 * s) as i32).max(120);
            draw_text(
                bot_dc,
                self.ui_font_small,
                COL_MUTED,
                &self.status_left,
                (10.0 * s) as i32,
                0,
                left_w,
                status_h,
                DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            draw_text(
                bot_dc,
                self.ui_font_small,
                hud_col,
                &hud,
                self.client_w - right_w - (10.0 * s) as i32,
                0,
                right_w,
                status_h,
                DT_RIGHT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
            );

            let _ = BitBlt(target_hdc, 0, sy, w, status_h, bot_dc, 0, 0, SRCCOPY);
            SelectObject(bot_dc, old_bot_bmp);
            let _ = DeleteObject(bot_bmp);
            let _ = DeleteDC(bot_dc);
        }
    }
}

impl Drop for BrowserApp {
    fn drop(&mut self) {
        for mut tab in self.tabs.drain(..) {
            if let Some(wv) = tab.webview.take() {
                wv.close();
            }
        }
        self.wv_env = None;
        self.storage.enforce_disk_quota();
        unsafe {
            if !self.addr_bg_brush.is_invalid() {
                let _ = DeleteObject(self.addr_bg_brush);
            }
            for f in [self.ui_font, self.ui_font_bold, self.ui_font_small] {
                if !f.is_invalid() {
                    let _ = DeleteObject(f);
                }
            }
        }
    }
}

unsafe fn get_app<'a>(hwnd: HWND) -> Option<&'a mut BrowserApp> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut BrowserApp;
    if ptr.is_null() {
        None
    } else {
        Some(unsafe { &mut *ptr })
    }
}

unsafe fn handle_global_shortcut(hwnd: HWND, vk: u16) -> bool {
    let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 };
    let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 };
    let alt = unsafe { GetKeyState(VK_MENU.0 as i32) < 0 };

    let Some(app) = (unsafe { get_app(hwnd) }) else {
        return false;
    };

    if ctrl && !alt {
        match vk {
            0x54 => {
                // Ctrl+T: New Tab
                app.open_new_tab(None, EngineMode::Lite);
                return true;
            }
            0x57 => {
                // Ctrl+W: Close Tab
                let idx = app.active_tab;
                app.close_tab(idx);
                return true;
            }
            0x4C => {
                // Ctrl+L: Focus Address Bar
                app.focus_address_bar();
                return true;
            }
            0x52 => {
                // Ctrl+R: Reload
                app.reload_or_stop();
                return true;
            }
            0x44 => {
                // Ctrl+D: Bookmark
                app.toggle_bookmark();
                return true;
            }
            0x45 if shift => {
                // Ctrl+Shift+E: Toggle Lite / Full Engine
                app.toggle_active_engine();
                return true;
            }
            0x4D if shift => {
                // Ctrl+Shift+M: Trim RAM & Hibernate
                app.trim_ram_now();
                return true;
            }
            x if x == VK_TAB.0 => {
                let len = app.tabs.len();
                if len > 1 {
                    let next = if shift {
                        (app.active_tab + len - 1) % len
                    } else {
                        (app.active_tab + 1) % len
                    };
                    app.switch_to_tab(next);
                }
                return true;
            }
            0xBB | 0x6B => {
                // Ctrl + '+'
                app.adjust_zoom(0.1, false);
                return true;
            }
            0xBD | 0x6D => {
                // Ctrl + '-'
                app.adjust_zoom(-0.1, false);
                return true;
            }
            0x30 | 0x60 => {
                // Ctrl + '0'
                app.adjust_zoom(0.0, true);
                return true;
            }
            _ => {}
        }
    } else if alt && !ctrl {
        match vk {
            0x25 => {
                // Alt+Left
                app.go_back();
                return true;
            }
            0x27 => {
                // Alt+Right
                app.go_forward();
                return true;
            }
            0x44 => {
                // Alt+D
                app.focus_address_bar();
                return true;
            }
            _ => {}
        }
    } else if vk == 0x74 {
        // F5 Reload
        app.reload_or_stop();
        return true;
    }

    false
}

unsafe extern "system" fn addr_edit_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            if vk == VK_RETURN.0 {
                if let Ok(parent) = unsafe { windows::Win32::UI::WindowsAndMessaging::GetParent(hwnd) } {
                    unsafe {
                        let _ = PostMessageW(parent, WM_FERRO_ADDR_ENTER, WPARAM(0), LPARAM(0));
                    }
                }
                return LRESULT(0);
            }
            if vk == VK_ESCAPE.0 {
                if let Ok(parent) = unsafe { windows::Win32::UI::WindowsAndMessaging::GetParent(hwnd) } {
                    unsafe {
                        let _ = PostMessageW(parent, WM_FERRO_ADDR_ESC, WPARAM(0), LPARAM(0));
                    }
                }
                return LRESULT(0);
            }
            if vk == 0x41 && unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 } {
                unsafe {
                    SendMessageW(hwnd, EM_SETSEL, WPARAM(0), LPARAM(-1));
                }
                return LRESULT(0);
            }
        }
        WM_CHAR => {
            // Suppress system beep on Enter/Escape inside single-line EDIT
            if wparam.0 as u16 == VK_RETURN.0 || wparam.0 as u16 == VK_ESCAPE.0 {
                return LRESULT(0);
            }
        }
        _ => {}
    }
    unsafe { CallWindowProcW(ORIG_ADDR_WNDPROC, hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn main_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cs = lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW;
            if !cs.is_null() {
                let app_ptr = unsafe { (*cs).lpCreateParams as isize };
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, app_ptr);
                }
                if let Some(app) = unsafe { get_app(hwnd) } {
                    app.on_create(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_SIZE => {
            if let Some(app) = unsafe { get_app(hwnd) } {
                app.client_w = (lparam.0 & 0xFFFF) as i16 as i32;
                app.client_h = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                app.layout_controls();
                app.invalidate();
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            if let Some(app) = unsafe { get_app(hwnd) } {
                unsafe {
                    app.paint(hdc);
                }
            }
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_CTLCOLOREDIT => {
            if let Some(app) = unsafe { get_app(hwnd) } {
                let hdc = HDC(wparam.0 as *mut _);
                unsafe {
                    SetTextColor(hdc, COL_TEXT_BRIGHT);
                    SetBkColor(hdc, COL_ADDR_BG);
                }
                return LRESULT(app.addr_bg_brush.0 as isize);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            if let Some(app) = unsafe { get_app(hwnd) } {
                app.on_left_click(x, y);
            }
            LRESULT(0)
        }
        WM_MBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            if let Some(app) = unsafe { get_app(hwnd) } {
                app.on_middle_click(x, y);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            if let Some(app) = unsafe { get_app(hwnd) } {
                app.on_mouse_move(x, y);
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u32 == 1 {
                // HTCLIENT
                if let Some(app) = unsafe { get_app(hwnd) } {
                    let idc = if app.pointer_cursor { IDC_HAND } else { IDC_ARROW };
                    unsafe {
                        if let Ok(cur) = LoadCursorW(None, idc) {
                            SetCursor(cur);
                        }
                    }
                    return LRESULT(1);
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            if let Some(app) = unsafe { get_app(hwnd) } {
                app.on_mouse_wheel(delta);
            }
            LRESULT(0)
        }
        WM_CHAR => {
            if let Some(app) = unsafe { get_app(hwnd) } {
                app.on_char(wparam.0 as u16);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if let Some(app) = unsafe { get_app(hwnd) } {
                app.on_key_down(wparam.0 as u16);
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if let Some(app) = unsafe { get_app(hwnd) } {
                match wparam.0 {
                    TIMER_DEFERRED_INIT => {
                        unsafe {
                            let _ = KillTimer(hwnd, TIMER_DEFERRED_INIT);
                        }
                        if !app.deferred_loaded {
                            app.storage.load_deferred();
                            app.deferred_loaded = true;
                        }
                        app.refresh_metrics();
                        app.invalidate();
                    }
                    TIMER_METRICS => {
                        app.refresh_metrics();
                        app.invalidate();
                    }
                    TIMER_HIBERNATE => {
                        let count = app.hibernate_background_tabs(false);
                        if count > 0 {
                            app.refresh_metrics();
                            app.invalidate();
                        }
                    }
                    TIMER_SELFTEST => {
                        unsafe {
                            let _ = KillTimer(hwnd, TIMER_SELFTEST);
                        }
                        app.finish_self_test();
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_FERRO_ADDR_ENTER => {
            if let Some(app) = unsafe { get_app(hwnd) } {
                let text = app.read_address_bar();
                unsafe {
                    let _ = SetFocus(hwnd);
                }
                app.navigate_active(&text, None);
            }
            LRESULT(0)
        }
        WM_FERRO_ADDR_ESC => {
            if let Some(app) = unsafe { get_app(hwnd) } {
                app.sync_address_bar();
                unsafe {
                    let _ = SetFocus(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_FERRO_LITE_DONE => {
            if let Some(app) = unsafe { get_app(hwnd) } {
                app.drain_lite_results();
            }
            LRESULT(0)
        }
        WM_FERRO_WV_EVENT => {
            if let Some(app) = unsafe { get_app(hwnd) } {
                app.drain_webview_events();
            }
            LRESULT(0)
        }
        WM_FERRO_SHORTCUT => {
            unsafe {
                handle_global_shortcut(hwnd, wparam.0 as u16);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            unsafe {
                let _ = KillTimer(hwnd, TIMER_METRICS);
                let _ = KillTimer(hwnd, TIMER_HIBERNATE);
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut BrowserApp;
            if !ptr.is_null() {
                unsafe {
                    drop(Box::from_raw(ptr));
                }
            }
            unsafe {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn store_cached_lite_doc(
    cache: &Arc<Mutex<VecDeque<(String, Document, Instant)>>>,
    url: &str,
    doc: &Document,
) {
    if let Ok(mut guard) = cache.lock() {
        guard.retain(|(u, _, _)| u != url);
        while guard.len() >= LITE_CACHE_MAX_PAGES {
            guard.pop_front();
        }
        guard.push_back((url.to_string(), doc.clone(), Instant::now()));
    }
}

unsafe fn make_ui_font(face: &str, height: i32, weight: i32) -> HFONT {
    let wide: Vec<u16> = face.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            1,
            0,
            0,
            CLEARTYPE_QUALITY.0 as u32,
            0,
            PCWSTR(wide.as_ptr()),
        )
    }
}

unsafe fn fill_rect_col(hdc: HDC, l: i32, t: i32, r: i32, b: i32, col: COLORREF) {
    unsafe {
        let br = CreateSolidBrush(col);
        let rc = RECT {
            left: l,
            top: t,
            right: r,
            bottom: b,
        };
        FillRect(hdc, &rc, br);
        let _ = DeleteObject(br);
    }
}

unsafe fn draw_hline(hdc: HDC, x1: i32, x2: i32, y: i32, col: COLORREF) {
    unsafe {
        let pen = CreatePen(PS_SOLID, 1, col);
        let old = SelectObject(hdc, pen);
        let _ = MoveToEx(hdc, x1, y, None);
        let _ = LineTo(hdc, x2, y);
        SelectObject(hdc, old);
        let _ = DeleteObject(pen);
    }
}

unsafe fn draw_vline(hdc: HDC, x: i32, y1: i32, y2: i32, col: COLORREF) {
    unsafe {
        let pen = CreatePen(PS_SOLID, 1, col);
        let old = SelectObject(hdc, pen);
        let _ = MoveToEx(hdc, x, y1, None);
        let _ = LineTo(hdc, x, y2);
        SelectObject(hdc, old);
        let _ = DeleteObject(pen);
    }
}

unsafe fn draw_circle_rc(hdc: HDC, rc: RECT, fill: COLORREF) {
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;
    let d = w.min(h);
    let x = rc.left + (w - d) / 2;
    let y = rc.top + (h - d) / 2;
    unsafe {
        let br = CreateSolidBrush(fill);
        let pen = CreatePen(PS_SOLID, 1, fill);
        let ob = SelectObject(hdc, br);
        let op = SelectObject(hdc, pen);
        let _ = Ellipse(hdc, x, y, x + d, y + d);
        SelectObject(hdc, ob);
        SelectObject(hdc, op);
        let _ = DeleteObject(br);
        let _ = DeleteObject(pen);
    }
}

unsafe fn draw_rounded(hdc: HDC, l: i32, t: i32, r: i32, b: i32, fill: COLORREF, border: COLORREF, rad: i32) {
    unsafe {
        let br = CreateSolidBrush(fill);
        let pen = CreatePen(PS_SOLID, 1, border);
        let ob = SelectObject(hdc, br);
        let op = SelectObject(hdc, pen);
        let _ = RoundRect(hdc, l, t, r, b, rad, rad);
        SelectObject(hdc, ob);
        SelectObject(hdc, op);
        let _ = DeleteObject(br);
        let _ = DeleteObject(pen);
    }
}

unsafe fn draw_centered(hdc: HDC, font: HFONT, col: COLORREF, text: &str, mut rc: RECT) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        SelectObject(hdc, font);
        SetTextColor(hdc, col);
        DrawTextW(hdc, &mut wide, &mut rc, DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_text(
    hdc: HDC,
    font: HFONT,
    col: COLORREF,
    text: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    flags: windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT,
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
        SetTextColor(hdc, col);
        DrawTextW(hdc, &mut wide, &mut rc, flags);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lite_lru_cache_bound() {
        let cache = Arc::new(Mutex::new(VecDeque::new()));
        let doc = Document::about_page();
        for i in 0..12 {
            store_cached_lite_doc(&cache, &format!("https://example.com/{i}"), &doc);
        }
        let guard = cache.lock().unwrap();
        assert_eq!(guard.len(), LITE_CACHE_MAX_PAGES);
        assert_eq!(guard.front().unwrap().0, "https://example.com/4");
        assert_eq!(guard.back().unwrap().0, "https://example.com/11");
    }
}
