/// Ultra-tuned WebView2 Full Engine wrapper for Ferro Browser.
/// Features:
/// - Lazy shared ICoreWebView2Environment (zero msedgewebview2.exe until first Full tab!)
/// - Chromium low-end device mode + strict 16 MB disk cache / 8 MB media cache + V8 64 MB cap
/// - Native Rust Ad & Tracker Blocker via WebResourceRequested (204 instant drop)
/// - Automatic background TrySuspend + MemoryUsageTargetLevel::Low + tab hibernation (Close)

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::Path;
use std::rc::Rc;

use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_KEY_EVENT_KIND, COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN,
    COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
    CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2, ICoreWebView2_3, ICoreWebView2_12,
    ICoreWebView2_19, ICoreWebView2Controller, ICoreWebView2Environment,
    ICoreWebView2EnvironmentOptions,
};
use webview2_com::{
    AcceleratorKeyPressedEventHandler, CoreWebView2EnvironmentOptions,
    CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler,
    DocumentTitleChangedEventHandler, HistoryChangedEventHandler, NavigationCompletedEventHandler,
    NavigationStartingEventHandler, NewWindowRequestedEventHandler, SourceChangedEventHandler,
    StatusBarTextChangedEventHandler, TrySuspendCompletedHandler,
    WebResourceRequestedEventHandler, take_pwstr,
};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Com::IStream;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT, VK_TAB};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
use windows_core::{HSTRING, Interface, PCWSTR, PWSTR, w};

use crate::adblock;

pub const WM_FERRO_WV_EVENT: u32 = WM_APP + 10;
pub const WM_FERRO_SHORTCUT: u32 = WM_APP + 14;

/// Aggressive low-memory & disk-bounded Chromium flags.
const LOW_MEMORY_BROWSER_ARGS: &str = concat!(
    "--enable-low-end-device-mode ",
    "--in-process-gpu ",
    "--process-per-site ",
    "--disable-extensions ",
    "--disable-background-networking ",
    "--disable-sync ",
    "--disable-component-update ",
    "--disable-default-apps ",
    "--disable-features=BackForwardCache,Translate,OptimizationHints,MediaRouter,CalculateNativeWinOcclusion,AutofillServerCommunication,msWebOOUI,msPdfOOUI,msSmartScreenProtection ",
    "--disk-cache-size=16777216 ",
    "--media-cache-size=8388608 ",
    "--js-flags=--max-old-space-size=64 ",
    "--msWebView2SimulateMemoryPressureWhenInactive"
);

pub enum WebViewEvent {
    EnvironmentReady(Result<ICoreWebView2Environment, String>),
    ControllerReady {
        tab_id: u64,
        result: Result<WebViewInstance, String>,
    },
    NavigationStarting {
        tab_id: u64,
        url: String,
    },
    NavigationCompleted {
        tab_id: u64,
        success: bool,
    },
    SourceChanged {
        tab_id: u64,
        url: String,
    },
    TitleChanged {
        tab_id: u64,
        title: String,
    },
    HistoryChanged {
        tab_id: u64,
        can_back: bool,
        can_forward: bool,
    },
    NewWindowRequested {
        url: String,
    },
    StatusTextChanged {
        tab_id: u64,
        text: String,
    },
    BrowserPid(u32),
}

pub type EventQueue = Rc<RefCell<VecDeque<WebViewEvent>>>;

fn push_event(queue: &EventQueue, hwnd: HWND, ev: WebViewEvent) {
    queue.borrow_mut().push_back(ev);
    unsafe {
        let _ = PostMessageW(hwnd, WM_FERRO_WV_EVENT, WPARAM(0), LPARAM(0));
    }
}

pub struct WebViewInstance {
    pub controller: ICoreWebView2Controller,
    pub webview: ICoreWebView2,
    pub suspended: bool,
    pub visible: bool,
    pub zoom: f64,
}

impl WebViewInstance {
    pub fn navigate(&self, url: &str) {
        let wide = HSTRING::from(url);
        unsafe {
            let _ = self.webview.Navigate(PCWSTR(wide.as_ptr()));
        }
    }

    pub fn go_back(&self) {
        unsafe {
            let _ = self.webview.GoBack();
        }
    }

    pub fn go_forward(&self) {
        unsafe {
            let _ = self.webview.GoForward();
        }
    }

    pub fn reload(&self) {
        unsafe {
            let _ = self.webview.Reload();
        }
    }

    pub fn stop(&self) {
        unsafe {
            let _ = self.webview.Stop();
        }
    }

    pub fn set_bounds(&self, rect: RECT) {
        unsafe {
            let _ = self.controller.SetBounds(rect);
        }
    }

    pub fn set_zoom(&mut self, zoom: f64) {
        self.zoom = zoom.clamp(0.5, 2.5);
        unsafe {
            let _ = self.controller.SetZoomFactor(self.zoom);
        }
    }

    pub fn show(&mut self, rect: RECT) {
        unsafe {
            if self.suspended {
                if let Ok(wv3) = self.webview.cast::<ICoreWebView2_3>() {
                    let _ = wv3.Resume();
                }
                self.suspended = false;
            }
            if let Ok(wv19) = self.webview.cast::<ICoreWebView2_19>() {
                let _ = wv19.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL);
            }
            let _ = self.controller.SetBounds(rect);
            let _ = self.controller.SetIsVisible(BOOL(1));
        }
        self.visible = true;
    }

    pub fn hide_and_suspend(&mut self) {
        unsafe {
            let _ = self.controller.SetIsVisible(BOOL(0));
            if let Ok(wv19) = self.webview.cast::<ICoreWebView2_19>() {
                let _ = wv19.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW);
            }
            if !self.suspended {
                if let Ok(wv3) = self.webview.cast::<ICoreWebView2_3>() {
                    let handler = TrySuspendCompletedHandler::create(Box::new(|_res, _ok| Ok(())));
                    let _ = wv3.TrySuspend(&handler);
                    self.suspended = true;
                }
            }
        }
        self.visible = false;
    }

    pub fn hint_low_memory(&self) {
        unsafe {
            if let Ok(wv19) = self.webview.cast::<ICoreWebView2_19>() {
                let _ = wv19.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW);
            }
        }
    }

    pub fn close(self) {
        unsafe {
            let _ = self.controller.SetIsVisible(BOOL(0));
            let _ = self.controller.Close();
        }
    }
}

/// Start asynchronous creation of the single shared WebView2 Environment.
pub fn init_environment(hwnd: HWND, udf_dir: &Path, queue: EventQueue) {
    let udf_str = udf_dir.to_string_lossy().to_string();
    let udf_h = HSTRING::from(udf_str);

    let options_impl = CoreWebView2EnvironmentOptions::default();
    unsafe {
        options_impl.set_additional_browser_arguments(LOW_MEMORY_BROWSER_ARGS.to_string());
        options_impl.set_enable_tracking_prevention(true);
        options_impl.set_are_browser_extensions_enabled(false);
    }
    let options_iface: ICoreWebView2EnvironmentOptions = options_impl.into();

    let q = queue.clone();
    let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |hr, env| {
        let res = match (hr, env) {
            (Ok(()), Some(e)) => Ok(e),
            (Err(e), _) => Err(format!("WebView2 env error: {e}")),
            _ => Err("WebView2 runtime returned null environment".to_string()),
        };
        push_event(&q, hwnd, WebViewEvent::EnvironmentReady(res));
        Ok(())
    }));

    unsafe {
        if let Err(e) = CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            PCWSTR(udf_h.as_ptr()),
            &options_iface,
            &handler,
        ) {
            push_event(
                &queue,
                hwnd,
                WebViewEvent::EnvironmentReady(Err(format!(
                    "WebView2 init failed (is Edge WebView2 Runtime installed?): {e}"
                ))),
            );
        }
    }
}

/// Create a new WebView2 controller bound to our native Win32 main HWND for a specific tab.
pub fn create_controller(
    env: &ICoreWebView2Environment,
    hwnd: HWND,
    tab_id: u64,
    initial_url: String,
    bounds: RECT,
    show_immediately: bool,
    queue: EventQueue,
) {
    let env_clone = env.clone();
    let q = queue.clone();

    let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |hr, ctrl| {
        let res = match (hr, ctrl) {
            (Ok(()), Some(controller)) => {
                setup_controller(
                    &env_clone,
                    controller,
                    hwnd,
                    tab_id,
                    &initial_url,
                    bounds,
                    show_immediately,
                    q.clone(),
                )
            }
            (Err(e), _) => Err(format!("CreateCoreWebView2Controller failed: {e}")),
            _ => Err("Controller was null".to_string()),
        };
        push_event(&q, hwnd, WebViewEvent::ControllerReady { tab_id, result: res });
        Ok(())
    }));

    unsafe {
        if let Err(e) = env.CreateCoreWebView2Controller(hwnd, &handler) {
            push_event(
                &queue,
                hwnd,
                WebViewEvent::ControllerReady {
                    tab_id,
                    result: Err(format!("CreateCoreWebView2Controller call failed: {e}")),
                },
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn setup_controller(
    env: &ICoreWebView2Environment,
    controller: ICoreWebView2Controller,
    hwnd: HWND,
    tab_id: u64,
    initial_url: &str,
    bounds: RECT,
    show_immediately: bool,
    queue: EventQueue,
) -> Result<WebViewInstance, String> {
    unsafe {
        let webview = controller
            .CoreWebView2()
            .map_err(|e| format!("CoreWebView2() failed: {e}"))?;

        if let Ok(settings) = webview.Settings() {
            let _ = settings.SetIsStatusBarEnabled(BOOL(0));
            let _ = settings.SetAreDefaultContextMenusEnabled(BOOL(1));
            let _ = settings.SetAreDevToolsEnabled(BOOL(1));
            let _ = settings.SetIsZoomControlEnabled(BOOL(1));
        }

        // Report Chromium browser process PID for accurate RAM telemetry
        let mut pid: u32 = 0;
        if webview.BrowserProcessId(&mut pid).is_ok() && pid != 0 {
            push_event(&queue, hwnd, WebViewEvent::BrowserPid(pid));
        }

        // Native Rust Ad & Tracker Blocker via WebResourceRequested
        let _ = webview.AddWebResourceRequestedFilter(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL);
        let env_for_block = env.clone();
        let mut tok = Default::default();
        let req_handler = WebResourceRequestedEventHandler::create(Box::new(move |_wv, args| {
            if let Some(args) = args {
                if let Ok(req) = args.Request() {
                    let mut uri_raw = PWSTR::null();
                    if req.Uri(&mut uri_raw).is_ok() {
                        let uri = take_pwstr(uri_raw);
                        if adblock::should_block_url(&uri) {
                            if let Ok(resp) = env_for_block.CreateWebResourceResponse(
                                Option::<&IStream>::None,
                                204,
                                w!("Blocked"),
                                w!("Content-Type: text/plain\r\nX-Ferro-Blocked: 1"),
                            ) {
                                let _ = args.SetResponse(&resp);
                            }
                        }
                    }
                }
            }
            Ok(())
        }));
        let _ = webview.add_WebResourceRequested(&req_handler, &mut tok);

        // NavigationStarting
        {
            let q = queue.clone();
            let h = NavigationStartingEventHandler::create(Box::new(move |_wv, args| {
                if let Some(args) = args {
                    let mut uri_raw = PWSTR::null();
                    if args.Uri(&mut uri_raw).is_ok() {
                        let url = take_pwstr(uri_raw);
                        push_event(&q, hwnd, WebViewEvent::NavigationStarting { tab_id, url });
                    }
                }
                Ok(())
            }));
            let _ = webview.add_NavigationStarting(&h, &mut Default::default());
        }

        // NavigationCompleted
        {
            let q = queue.clone();
            let h = NavigationCompletedEventHandler::create(Box::new(move |_wv, args| {
                let mut ok = BOOL(1);
                if let Some(args) = args {
                    let _ = args.IsSuccess(&mut ok);
                }
                push_event(
                    &q,
                    hwnd,
                    WebViewEvent::NavigationCompleted {
                        tab_id,
                        success: ok.as_bool(),
                    },
                );
                Ok(())
            }));
            let _ = webview.add_NavigationCompleted(&h, &mut Default::default());
        }

        // SourceChanged
        {
            let q = queue.clone();
            let h = SourceChangedEventHandler::create(Box::new(move |wv, _args| {
                if let Some(wv) = wv {
                    let mut uri_raw = PWSTR::null();
                    if wv.Source(&mut uri_raw).is_ok() {
                        let url = take_pwstr(uri_raw);
                        push_event(&q, hwnd, WebViewEvent::SourceChanged { tab_id, url });
                    }
                }
                Ok(())
            }));
            let _ = webview.add_SourceChanged(&h, &mut Default::default());
        }

        // DocumentTitleChanged
        {
            let q = queue.clone();
            let h = DocumentTitleChangedEventHandler::create(Box::new(move |wv, _args| {
                if let Some(wv) = wv {
                    let mut title_raw = PWSTR::null();
                    if wv.DocumentTitle(&mut title_raw).is_ok() {
                        let title = take_pwstr(title_raw);
                        push_event(&q, hwnd, WebViewEvent::TitleChanged { tab_id, title });
                    }
                }
                Ok(())
            }));
            let _ = webview.add_DocumentTitleChanged(&h, &mut Default::default());
        }

        // HistoryChanged
        {
            let q = queue.clone();
            let h = HistoryChangedEventHandler::create(Box::new(move |wv, _args| {
                if let Some(wv) = wv {
                    let mut can_back = BOOL(0);
                    let mut can_forward = BOOL(0);
                    let _ = wv.CanGoBack(&mut can_back);
                    let _ = wv.CanGoForward(&mut can_forward);
                    push_event(
                        &q,
                        hwnd,
                        WebViewEvent::HistoryChanged {
                            tab_id,
                            can_back: can_back.as_bool(),
                            can_forward: can_forward.as_bool(),
                        },
                    );
                }
                Ok(())
            }));
            let _ = webview.add_HistoryChanged(&h, &mut Default::default());
        }

        // NewWindowRequested -> open target="_blank" in a new Ferro tab!
        {
            let q = queue.clone();
            let h = NewWindowRequestedEventHandler::create(Box::new(move |_wv, args| {
                if let Some(args) = args {
                    let mut uri_raw = PWSTR::null();
                    if args.Uri(&mut uri_raw).is_ok() {
                        let url = take_pwstr(uri_raw);
                        if !url.is_empty() {
                            let _ = args.SetHandled(BOOL(1));
                            push_event(&q, hwnd, WebViewEvent::NewWindowRequested { url });
                        }
                    }
                }
                Ok(())
            }));
            let _ = webview.add_NewWindowRequested(&h, &mut Default::default());
        }

        // StatusBarTextChanged (hover URL) — defined on ICoreWebView2_12
        if let Ok(wv12) = webview.cast::<ICoreWebView2_12>() {
            let q = queue.clone();
            let h = StatusBarTextChangedEventHandler::create(Box::new(move |wv, _args| {
                if let Some(wv) = wv {
                    if let Ok(wv12_cb) = wv.cast::<ICoreWebView2_12>() {
                        let mut text_raw = PWSTR::null();
                        if wv12_cb.StatusBarText(&mut text_raw).is_ok() {
                            let text = take_pwstr(text_raw);
                            push_event(&q, hwnd, WebViewEvent::StatusTextChanged { tab_id, text });
                        }
                    }
                }
                Ok(())
            }));
            let _ = wv12.add_StatusBarTextChanged(&h, &mut Default::default());
        }

        // Forward browser shortcuts from inside WebView2 back to Ferro's main window
        {
            let h = AcceleratorKeyPressedEventHandler::create(Box::new(move |_ctrl, args| {
                if let Some(args) = args {
                    let mut kind = COREWEBVIEW2_KEY_EVENT_KIND(0);
                    let mut vk: u32 = 0;
                    if args.KeyEventKind(&mut kind).is_ok()
                        && (kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                            || kind == COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN)
                        && args.VirtualKey(&mut vk).is_ok()
                    {
                        let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                        let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
                        let alt = GetKeyState(VK_MENU.0 as i32) < 0;
                        let is_browser_key = (ctrl
                            && !alt
                            && matches!(
                                vk as u16,
                                0x54 | 0x57 | 0x4C | 0x52 | 0x44 | 0xBB | 0x6B | 0xBD | 0x6D | 0x30 | 0x60
                            ))
                            || (ctrl && !alt && vk as u16 == VK_TAB.0)
                            || (ctrl && shift && !alt && matches!(vk as u16, 0x45 | 0x4D))
                            || (alt && !ctrl && matches!(vk as u16, 0x25 | 0x27 | 0x44))
                            || (!ctrl && !alt && vk as u16 == 0x74);
                        if is_browser_key {
                            let _ = args.SetHandled(BOOL(1));
                            let _ = PostMessageW(hwnd, WM_FERRO_SHORTCUT, WPARAM(vk as usize), LPARAM(0));
                        }
                    }
                }
                Ok(())
            }));
            let _ = controller.add_AcceleratorKeyPressed(&h, &mut Default::default());
        }

        let _ = controller.SetBounds(bounds);
        let _ = controller.SetIsVisible(BOOL(if show_immediately { 1 } else { 0 }));

        let mut instance = WebViewInstance {
            controller,
            webview,
            suspended: false,
            visible: show_immediately,
            zoom: 1.0,
        };

        if !initial_url.is_empty() && !initial_url.starts_with("ferro://") {
            instance.navigate(initial_url);
        }

        if !show_immediately {
            instance.hide_and_suspend();
        }

        Ok(instance)
    }
}
