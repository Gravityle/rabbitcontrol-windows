#![windows_subsystem = "windows"]
//! RabbitControl Windows desktop client:
//! Main Console window + independent multi-instance Remote Session windows (`windows-rs` + Direct2D + D3D11 + rc-client-core).

mod backend;
mod fluent_ui;
mod session_shell;
mod tools_ui;

use std::ffi::c_void;
use std::ptr;
use std::sync::Arc;
use std::time::Instant;

use backend::{BackendEvent, ClientBackend, WM_APP_BACKEND_EVENT};
use fluent_ui::{
    AuthTab, EditField, EditSlot, FluentD2DRenderer, GateStep, HitRegion, NavTab,
    SecurityHitRegion, SecurityHitZone, SecurityPopupModel, SessionWindowModel, UiRenderModel,
};
use rc_tools::{
    default_home_dir, list_local_dir, FileEntry, FileEvent, PortMapRuleSnapshot, TerminalEvent,
    TransferItem, TransferStatus,
};
use tools_ui::{
    TerminalScreen, TerminalTabInfo, ToolTab, ToolsEditSlots, ToolsHitRegion, ToolsHitZone,
    ToolsWindowModel,
};
use rc_client_core::host_bridge::{ActiveControllerSession, HostApprovalPrompt};
use rc_client_core::lan_discovery::LanPeer;
use rc_client_core::server_config::{format_device_id, ServerConnectionState};
use rc_client_core::session_bridge::{SessionCommand, SessionUpdate};
use rc_encode::Codec;
use rc_input::{normalize_coord, InputEvent, MouseButton};
use rc_session::ClipboardBackend;
use rc_win_input::WinClipboardBackend;
use rc_win_media::probe_mft_available;
use session_shell::{
    hash_lock_pin, AppViewState, ClientShellState, ConnectionStrategy, DeviceFilter, DeviceItem,
    HudTelemetry, ThemeMode, WinLocalPrefs,
};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateRoundRectRgn, CreateSolidBrush, DeleteObject, EndPaint,
    GetMonitorInfoW, InvalidateRect, MonitorFromWindow, ScreenToClient, SetBkColor, SetTextColor,
    SetWindowRgn, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH,
    FF_DONTCARE, FW_NORMAL, HBRUSH, HDC, HFONT, HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    OUT_DEFAULT_PRECIS, PAINTSTRUCT,
};
use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_SINGLETHREADED};
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, GetKeyState, ReleaseCapture, SetCapture, SetFocus, VK_BACK, VK_CONTROL, VK_DOWN,
    VK_INSERT, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_RCONTROL, VK_RETURN,
    VK_RIGHT, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_TAB, VK_UP,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CallNextHookEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DestroyWindow, DispatchMessageW, GetClientRect, GetCursorPos, GetForegroundWindow, GetMessageW,
    GetParent, GetSystemMetrics, GetWindowLongPtrW, GetWindowLongW, GetWindowPlacement,
    GetWindowRect, GetWindowTextW, IsDialogMessageW, IsWindow, IsZoomed, KillTimer, LoadCursorW, LoadIconW,
    MoveWindow, PostMessageW, PostQuitMessage, RegisterClassW, SendMessageW, SetCursor,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowLongW, SetWindowPlacement,
    SetWindowPos, SetWindowTextW, SetWindowsHookExW, ShowWindow, TrackPopupMenu,
    TranslateMessage, UnhookWindowsHookEx, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, EN_CHANGE,
    EN_KILLFOCUS, EN_SETFOCUS, ES_AUTOHSCROLL, ES_PASSWORD, GWLP_USERDATA, GWL_STYLE, HHOOK,
    HICON, HMENU, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT,
    HTTOP, HTTOPLEFT, HTTOPRIGHT, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, IDC_ARROW, IDC_HAND,
    IDC_SIZEWE, KBDLLHOOKSTRUCT, LLKHF_UP, MF_CHECKED, MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED,
    MINMAXINFO, MSG, NCCALCSIZE_PARAMS, SM_CXFRAME, SM_CXPADDEDBORDER, SM_CYFRAME,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER,
    SWP_SHOWWINDOW, SW_HIDE,
    SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOW, TPM_RETURNCMD, TPM_RIGHTBUTTON, WA_INACTIVE,
    WH_KEYBOARD_LL, WINDOWPLACEMENT, WINDOW_EX_STYLE, WINDOW_STYLE, WM_ACTIVATE, WM_APP, WM_CHAR,
    WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLOREDIT, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND,
    WM_GETMINMAXINFO, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCALCSIZE, WM_NCHITTEST,
    WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETFOCUS, WM_SETFONT, WM_SETCURSOR, WM_SIZE,
    WM_SYSCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER, WNDCLASSW, WS_CHILD, WS_CLIPCHILDREN,
    WS_CLIPSIBLINGS, WS_OVERLAPPEDWINDOW, WS_POPUP, WS_TABSTOP, WS_VISIBLE,
};

const EM_SETPASSWORDCHAR: u32 = 0x00CC;
const EM_SETCUEBANNER: u32 = 0x1501;
const TIMER_HUD_ID: usize = 1;
const SESSION_CLASS_NAME: PCWSTR = w!("RabbitControlSessionWindow");
const TOOL_CLASS_NAME: PCWSTR = w!("RabbitControlToolsWindow");
const SECURITY_POPUP_CLASS_NAME: PCWSTR = w!("RabbitControlSecurityPopup");
const WM_APP_TOOL_SWITCH_TAB: u32 = WM_APP + 20;
const WM_APP_TOOL_ENTER: u32 = WM_APP + 21;
const WM_APP_LL_KEY: u32 = WM_APP + 22;
const WM_APP_TOOLS_DRAWER_CLOSED: u32 = WM_APP + 23;
const WM_APP_TRAY_ICON: u32 = WM_APP + 24;
const TRAY_ICON_ID: u32 = 1;

fn install_tray_icon(hwnd: HWND, icon: HICON) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_ID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_APP_TRAY_ICON,
        hIcon: icon,
        ..Default::default()
    };
    let tip = "RabbitControl (点击打开主界面)";
    for (i, u) in tip.encode_utf16().take(nid.szTip.len() - 1).enumerate() {
        nid.szTip[i] = u;
    }
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
    }
}

fn center_window_on_work_area(hwnd: HWND) {
    let mut win_rc = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut win_rc) }.is_err() {
        return;
    }
    let w = (win_rc.right - win_rc.left).max(1);
    let h = (win_rc.bottom - win_rc.top).max(1);
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(monitor, &mut mi) }.as_bool() {
        let work = mi.rcWork;
        let x = work.left + ((work.right - work.left - w).max(0)) / 2;
        let y = work.top + ((work.bottom - work.top - h).max(0)) / 2;
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                HWND::default(),
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
            );
        }
    }
}

fn remove_tray_icon(hwnd: HWND) {
    let nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_ID,
        ..Default::default()
    };
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

static ACTIVE_SESSION_HWND: std::sync::atomic::AtomicIsize =
    std::sync::atomic::AtomicIsize::new(0);
static LL_LWIN_DOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static LL_RWIN_DOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static LL_KEY_HOOK: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static SESSION_HOOK_COUNT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// Low-level keyboard hook that intercepts Win keys while a remote session window is focused
/// so Windows shell shortcuts (such as `Win+V` clipboard history) do not steal `Cmd+<key>`.
unsafe extern "system" fn ll_keyboard_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    use std::sync::atomic::Ordering;
    if code >= 0 && lparam.0 != 0 {
        let target_raw = ACTIVE_SESSION_HWND.load(Ordering::Relaxed);
        if target_raw != 0 {
            let target_hwnd = HWND(target_raw as *mut c_void);
            if GetForegroundWindow() == target_hwnd {
                let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
                let vk = kb.vkCode;
                let pressed = (kb.flags.0 & LLKHF_UP.0) == 0;
                if vk == VK_LWIN.0 as u32 {
                    if pressed || LL_LWIN_DOWN.load(Ordering::Relaxed) {
                        LL_LWIN_DOWN.store(pressed, Ordering::SeqCst);
                        let _ = PostMessageW(
                            target_hwnd,
                            WM_APP_LL_KEY,
                            WPARAM(0xE05B),
                            LPARAM(if pressed { 1 } else { 0 }),
                        );
                        return LRESULT(1);
                    }
                } else if vk == VK_RWIN.0 as u32 {
                    if pressed || LL_RWIN_DOWN.load(Ordering::Relaxed) {
                        LL_RWIN_DOWN.store(pressed, Ordering::SeqCst);
                        let _ = PostMessageW(
                            target_hwnd,
                            WM_APP_LL_KEY,
                            WPARAM(0xE05C),
                            LPARAM(if pressed { 1 } else { 0 }),
                        );
                        return LRESULT(1);
                    }
                }
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

fn install_session_key_hook() {
    use std::sync::atomic::Ordering;
    if SESSION_HOOK_COUNT.fetch_add(1, Ordering::SeqCst) == 0 {
        if let Ok(hook) = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard_proc), None, 0) }
        {
            LL_KEY_HOOK.store(hook.0 as isize, Ordering::SeqCst);
        }
    }
}

fn uninstall_session_key_hook() {
    use std::sync::atomic::Ordering;
    if SESSION_HOOK_COUNT.fetch_sub(1, Ordering::SeqCst) == 1 {
        let raw = LL_KEY_HOOK.swap(0, Ordering::SeqCst);
        if raw != 0 {
            unsafe {
                let _ = UnhookWindowsHookEx(HHOOK(raw as *mut c_void));
            }
        }
    }
}

fn release_session_win_keys(hwnd: HWND, ptr: *mut SessionWindowState) {
    use std::sync::atomic::Ordering;
    let raw = hwnd.0 as isize;
    let _ = ACTIVE_SESSION_HWND.compare_exchange(raw, 0, Ordering::SeqCst, Ordering::Relaxed);
    let lwin_was_down = LL_LWIN_DOWN.swap(false, Ordering::SeqCst);
    let rwin_was_down = LL_RWIN_DOWN.swap(false, Ordering::SeqCst);
    if !ptr.is_null() {
        let state = unsafe { &*ptr };
        if !state.watch_only {
            if lwin_was_down {
                state.backend.send_input(
                    state.session_id,
                    InputEvent::Key {
                        scancode: 0xE05B,
                        pressed: false,
                        modifiers: current_modifier_bits(),
                    },
                );
            }
            if rwin_was_down {
                state.backend.send_input(
                    state.session_id,
                    InputEvent::Key {
                        scancode: 0xE05C,
                        pressed: false,
                        modifiers: current_modifier_bits(),
                    },
                );
            }
        }
    }
}

#[link(name = "imm32")]
extern "system" {
    fn ImmAssociateContext(hwnd: HWND, himc: isize) -> isize;
}

#[derive(Clone)]
enum ConnectTarget {
    Signaling(String),
    Direct(std::net::SocketAddr),
}

/// Captures the current Windows modifier key state into `rc_input::batch::modifier_bits`.
fn current_modifier_bits() -> u8 {
    use rc_input::batch::modifier_bits;
    let is_down = |vk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY| -> bool {
        (unsafe { GetKeyState(vk.0 as i32) } as u16 & 0x8000) != 0
    };
    let mut bits = 0u8;
    if is_down(VK_LCONTROL) {
        bits |= modifier_bits::LEFT_CTRL;
    }
    if is_down(VK_LSHIFT) {
        bits |= modifier_bits::LEFT_SHIFT;
    }
    if is_down(VK_LMENU) {
        bits |= modifier_bits::LEFT_ALT;
    }
    if is_down(VK_LWIN) || LL_LWIN_DOWN.load(std::sync::atomic::Ordering::Relaxed) {
        bits |= modifier_bits::LEFT_GUI;
    }
    if is_down(VK_RCONTROL) {
        bits |= modifier_bits::RIGHT_CTRL;
    }
    if is_down(VK_RSHIFT) {
        bits |= modifier_bits::RIGHT_SHIFT;
    }
    if is_down(VK_RMENU) {
        bits |= modifier_bits::RIGHT_ALT;
    }
    if is_down(VK_RWIN) || LL_RWIN_DOWN.load(std::sync::atomic::Ordering::Relaxed) {
        bits |= modifier_bits::RIGHT_GUI;
    }
    bits
}

fn parse_direct_addr(raw: &str) -> Option<std::net::SocketAddr> {
    let trimmed = raw.trim();
    if let Ok(addr) = trimmed.parse::<std::net::SocketAddr>() {
        return Some(addr);
    }
    if let Ok(ip) = trimmed.parse::<std::net::IpAddr>() {
        return Some(std::net::SocketAddr::new(ip, 9901));
    }
    None
}

fn mask_server_host(host: &str) -> String {
    let trimmed = host.trim();
    let parts: Vec<&str> = trimmed.split('.').collect();
    if parts.len() == 4 && parts.iter().all(|p| p.parse::<u8>().is_ok()) {
        return format!("{}.{}.*.*", parts[0], parts[1]);
    }
    if parts.len() >= 2 {
        return format!("***.{}", parts[parts.len() - 2..].join("."));
    }
    trimmed.to_string()
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
struct CachedRect {
    visible: bool,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

/// Main Console window state (stays on devices / assistance / settings; spawns independent SessionWindows).
struct AppWindowState {
    backend: Arc<ClientBackend>,
    shell: ClientShellState,
    ui: FluentD2DRenderer,
    gate_step: GateStep,
    auth_tab: AuthTab,
    show_password: bool,
    password_change_forced: bool,
    busy: bool,
    tab: NavTab,
    error_msg: String,
    hovered: Option<HitRegion>,
    pressed: Option<HitRegion>,
    signal_online: bool,
    scroll_devices: f32,
    scroll_settings: f32,
    cpu_info: String,
    mem_mb: u64,
    display_res: String,
    hevc_ok: bool,
    edit_bg_light: HBRUSH,
    edit_bg_dark: HBRUSH,
    edit_font: HFONT,
    edit_font_dpi: u32,
    edit_server: HWND,
    edit_user: HWND,
    edit_pass: HWND,
    edit_old_pass: HWND,
    edit_new_pass: HWND,
    edit_confirm_pass: HWND,
    edit_search: HWND,
    edit_target_code: HWND,
    edit_target_pass: HWND,
    edit_lock_pin: HWND,
    edit_rename_device: HWND,
    edit_host_pass: HWND,
    edit_proxy_url: HWND,
    edit_cache: [Option<CachedRect>; 13],
    active_controllers: Vec<ActiveControllerSession>,
    pending_approval: Option<HostApprovalPrompt>,
    renaming_device_id: Option<String>,
    lan_peers: Vec<LanPeer>,
    host_password: Option<String>,
    tool_windows: std::collections::HashMap<String, isize>,
    session_windows: Vec<isize>,
    force_exit: bool,
}

/// Independent Remote Session window state (supports multiple concurrent remote desktop windows).
struct SessionWindowState {
    session_id: u64,
    backend: Arc<ClientBackend>,
    ui: FluentD2DRenderer,
    theme: ThemeMode,
    target_label: String,
    status: String,
    hud: HudTelemetry,
    watch_only: bool,
    fullscreen: bool,
    fullscreen_bar_expanded: bool,
    hovered: Option<HitRegion>,
    pressed: Option<HitRegion>,
    viewport_hwnd: HWND,
    vp_rect_px: RECT,
    remote_video_size: Option<(u32, u32)>,
    saved_placement: Option<WINDOWPLACEMENT>,
    saved_style: Option<i32>,
    initial_native_res: Option<(u32, u32)>,
    display_presets: Vec<rc_client_core::display_ctrl::DisplayPreset>,
    stream_res: (u32, u32),
    stream_fps: u32,
    max_fps: u32,
    stream_bitrate_bps: u32,
    audio_muted: bool,
    always_on_top: bool,
    displays: Vec<rc_client_core::display_ctrl::DisplayDescriptor>,
    active_display_id: u32,
    host_muted: bool,
    privacy_enabled: bool,
    privacy_mode: String,
    privacy_custom_image_path: String,
    auto_lock_on_disconnect: bool,
    defaults_applied: bool,
    security_popup_hwnd: Option<HWND>,
    target: ConnectTarget,
    connect_password: Option<String>,
    strategy: ConnectionStrategy,
    local_device_id: String,
    terminal_font_size: f32,
    tools_drawer_hwnd: Option<HWND>,
    tools_drawer_open: bool,
    tools_drawer_width_dp: Option<f32>,
}

impl SessionWindowState {
    fn render(&mut self, hwnd: HWND) {
        let mut rect = RECT::default();
        // SAFETY: `hwnd` is valid on the UI thread.
        let _ = unsafe { GetClientRect(hwnd, &mut rect) };
        let is_maximized = unsafe { IsZoomed(hwnd) }.as_bool();
        let model = SessionWindowModel {
            theme: self.theme,
            target_label: &self.target_label,
            status: &self.status,
            hud: &self.hud,
            has_video: self.remote_video_size.is_some(),
            watch_only: self.watch_only,
            fullscreen: self.fullscreen,
            is_maximized,
            fullscreen_bar_expanded: self.fullscreen_bar_expanded,
            displays: &self.displays,
            active_display_id: self.active_display_id,
            privacy_enabled: self.privacy_enabled,
            hovered: self.hovered,
            pressed: self.pressed,
        };
        let _ = self.ui.render_session_window(hwnd, rect, &model);
    }

    fn sync_viewport(&mut self, hwnd: HWND) {
        let mut rect = RECT::default();
        // SAFETY: `hwnd` is valid on the UI thread.
        let _ = unsafe { GetClientRect(hwnd, &mut rect) };
        let w_px = (rect.right - rect.left).max(1);
        let h_px = (rect.bottom - rect.top).max(1);
        let scale = (unsafe { GetDpiForWindow(hwnd) }.max(96) as f32) / 96.0;

        let bar_h = if !self.fullscreen || self.fullscreen_bar_expanded {
            (44.0 * scale).round() as i32
        } else {
            0
        };
        let avail_x = 0;
        let avail_y = bar_h;
        let avail_w = w_px;
        let avail_h = (h_px - bar_h).max(1);

        let (vp_x, vp_y, vp_w, vp_h) = if let Some((rw, rh)) = self.remote_video_size {
            if rw > 0 && rh > 0 {
                let src_aspect = (rw as f64) / (rh as f64);
                let dst_aspect = (avail_w as f64) / (avail_h.max(1) as f64);
                let (fit_w, fit_h) = if src_aspect > dst_aspect {
                    (avail_w, ((avail_w as f64) / src_aspect).round().max(1.0) as i32)
                } else {
                    (((avail_h as f64) * src_aspect).round().max(1.0) as i32, avail_h)
                };
                let cx = avail_x + (avail_w - fit_w) / 2;
                let cy = avail_y + (avail_h - fit_h) / 2;
                (cx, cy, fit_w.max(1), fit_h.max(1))
            } else {
                (avail_x, avail_y, avail_w, avail_h)
            }
        } else {
            (avail_x, avail_y, avail_w, avail_h)
        };

        let new_rect = RECT {
            left: vp_x,
            top: vp_y,
            right: vp_x + vp_w,
            bottom: vp_y + vp_h,
        };
        if self.vp_rect_px != new_rect {
            self.vp_rect_px = new_rect;
            // SAFETY: `viewport_hwnd` is a valid child window of `hwnd`.
            unsafe {
                let _ = MoveWindow(self.viewport_hwnd, vp_x, vp_y, vp_w, vp_h, false);
            }
        }
        self.sync_tools_drawer(hwnd);
    }

    fn sync_tools_drawer(&self, hwnd: HWND) {
        let Some(dh) = self.tools_drawer_hwnd else {
            return;
        };
        if !unsafe { IsWindow(dh) }.as_bool() || !self.tools_drawer_open {
            return;
        }
        let mut rect = RECT::default();
        let _ = unsafe { GetClientRect(hwnd, &mut rect) };
        let w_px = (rect.right - rect.left).max(1);
        let h_px = (rect.bottom - rect.top).max(1);
        let scale = (unsafe { GetDpiForWindow(hwnd) }.max(96) as f32) / 96.0;
        let bar_h = if !self.fullscreen || self.fullscreen_bar_expanded {
            (44.0 * scale).round() as i32
        } else {
            0
        };
        let fw = (w_px as f32) / scale;
        let margin_px = (12.0 * scale).round() as i32;
        let default_w_dp = (fw * 0.48).clamp(460.0, 620.0);
        let drawer_w_dp = self
            .tools_drawer_width_dp
            .unwrap_or(default_w_dp)
            .clamp(380.0, (fw - 32.0).max(380.0));
        let drawer_w = (drawer_w_dp * scale).round() as i32;
        let drawer_h = (h_px - bar_h - margin_px * 2).max(120);
        let drawer_x = (w_px - drawer_w - margin_px).max(margin_px);
        let drawer_y = bar_h + margin_px;
        let r_px = (10.0 * scale).round() as i32;
        unsafe {
            let _ = SetWindowPos(
                dh,
                HWND_TOP,
                drawer_x,
                drawer_y,
                drawer_w,
                drawer_h,
                SWP_NOACTIVATE,
            );
            let hrgn = CreateRoundRectRgn(0, 0, drawer_w + 1, drawer_h + 1, r_px * 2, r_px * 2);
            if !hrgn.is_invalid() {
                let _ = SetWindowRgn(dh, hrgn, true);
            }
            let _ = InvalidateRect(dh, None, false);
        }
    }

    fn toggle_tools_drawer(&mut self, hwnd: HWND) {
        let needs_create = match self.tools_drawer_hwnd {
            Some(dh) => !unsafe { IsWindow(dh) }.as_bool(),
            None => true,
        };
        if needs_create {
            let direct_addr = match &self.target {
                ConnectTarget::Direct(a) => Some(*a),
                ConnectTarget::Signaling(_) => None,
            };
            let dh = create_tool_hwnd(
                Some(hwnd),
                Arc::clone(&self.backend),
                self.session_id,
                false,
                true,
                String::new(),
                direct_addr,
                self.connect_password.clone(),
                self.local_device_id.clone(),
                self.strategy,
                self.theme,
                self.target_label.clone(),
                if self.remote_video_size.is_some() {
                    "工具通道已就绪".to_string()
                } else {
                    "等待会话就绪...".to_string()
                },
                ToolTab::Files,
                self.terminal_font_size,
            );
            if let Some(dh) = dh {
                if self.backend.with_tools(self.session_id, |_| Ok(())).is_ok() {
                    let ptr = unsafe { GetWindowLongPtrW(dh, GWLP_USERDATA) } as *mut ToolWindowState;
                    if !ptr.is_null() {
                        unsafe { (*ptr).on_connected_ready() };
                    }
                }
                self.tools_drawer_hwnd = Some(dh);
            }
        }
        self.tools_drawer_open = !self.tools_drawer_open;
        if let Some(dh) = self.tools_drawer_hwnd {
            if self.tools_drawer_open {
                self.sync_tools_drawer(hwnd);
                unsafe {
                    let _ = ShowWindow(dh, SW_SHOW);
                    let _ = SetWindowPos(
                        dh,
                        HWND_TOP,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE,
                    );
                    let _ = InvalidateRect(dh, None, false);
                }
            } else {
                unsafe {
                    let _ = ShowWindow(dh, SW_HIDE);
                    let _ = SetFocus(hwnd);
                }
            }
        }
    }

    fn toggle_security_popup(&mut self, hwnd: HWND) {
        let needs_create = match self.security_popup_hwnd {
            Some(sp) => !unsafe { IsWindow(sp) }.as_bool(),
            None => true,
        };
        if needs_create {
            let Ok(hinstance) = (unsafe { GetModuleHandleW(None) }) else {
                return;
            };
            let Ok(sp) = (unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    SECURITY_POPUP_CLASS_NAME,
                    w!(""),
                    WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                    0,
                    0,
                    320,
                    228,
                    hwnd,
                    None,
                    hinstance,
                    Some(ptr::null()),
                )
            }) else {
                return;
            };
            let Ok(ui) = FluentD2DRenderer::new() else {
                unsafe {
                    let _ = DestroyWindow(sp);
                }
                return;
            };
            let st = Box::new(SecurityPopupState {
                ui,
                zones: Vec::new(),
                hovered: None,
                pressed: None,
            });
            unsafe {
                SetWindowLongPtrW(sp, GWLP_USERDATA, Box::into_raw(st) as isize);
            }
            self.security_popup_hwnd = Some(sp);
        }
        if let Some(sp) = self.security_popup_hwnd {
            let is_vis = unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(sp) }.as_bool();
            if is_vis {
                unsafe {
                    let _ = ShowWindow(sp, SW_HIDE);
                    let _ = SetFocus(hwnd);
                }
            } else {
                let scale = (unsafe { GetDpiForWindow(hwnd) }.max(96) as f32) / 96.0;
                let x = (14.0 * scale).round() as i32;
                let y = (48.0 * scale).round() as i32;
                let w = (342.0 * scale).round() as i32;
                let h = (236.0 * scale).round() as i32;
                let r_px = (12.0 * scale).round() as i32;
                unsafe {
                    let _ = SetWindowPos(sp, HWND_TOP, x, y, w, h, SWP_SHOWWINDOW);
                    let hrgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, r_px * 2, r_px * 2);
                    if !hrgn.is_invalid() {
                        let _ = SetWindowRgn(sp, hrgn, true);
                    }
                    let _ = SetFocus(sp);
                    let _ = InvalidateRect(sp, None, false);
                }
            }
        }
    }

    fn set_fullscreen(&mut self, hwnd: HWND, enable: bool) {
        if self.fullscreen == enable {
            return;
        }
        self.fullscreen = enable;
        // SAFETY: Standard Win32 borderless fullscreen toggle saving/restoring style & placement.
        unsafe {
            if enable {
                let style = GetWindowLongW(hwnd, GWL_STYLE);
                let mut wp = WINDOWPLACEMENT {
                    length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                    ..Default::default()
                };
                if GetWindowPlacement(hwnd, &mut wp).is_ok() {
                    self.saved_placement = Some(wp);
                }
                self.saved_style = Some(style);
                let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                let _ = SetWindowLongW(
                    hwnd,
                    GWL_STYLE,
                    (WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN).0 as i32,
                );
                if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                    self.fullscreen_bar_expanded = false;
                    let r = mi.rcMonitor;
                    let _ = SetWindowPos(
                        hwnd,
                        HWND_TOP,
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
                    );
                }
            } else {
                self.fullscreen_bar_expanded = false;
                let restore_style = self
                    .saved_style
                    .take()
                    .unwrap_or((WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_VISIBLE).0 as i32);
                let _ = SetWindowLongW(hwnd, GWL_STYLE, restore_style);
                if let Some(wp) = self.saved_placement.take() {
                    let _ = SetWindowPlacement(hwnd, &wp);
                }
                let _ = SetWindowPos(
                    hwnd,
                    HWND::default(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
                );
            }
        }
        self.sync_viewport(hwnd);
        invalidate(hwnd);
    }

    fn poll_hud(&mut self, hwnd: HWND) {
        let updates = self.backend.poll_session_updates(self.session_id);
        if updates.is_empty() {
            return;
        }
        let mut changed = false;
        for ev in updates {
            match ev {
                SessionUpdate::Connecting { phase, .. } => {
                    self.status = format!("连接中 ({phase:?})");
                    changed = true;
                }
                SessionUpdate::Negotiated {
                    width,
                    height,
                    fps,
                    bitrate_bps,
                    backend,
                    transport,
                    ..
                } => {
                    self.status = "已连接".to_string();
                    self.hud.resolution = format!("{width}x{height}");
                    self.hud.fps = f64::from(fps);
                    self.hud.bitrate_kbps = f64::from(bitrate_bps) / 1000.0;
                    self.hud.backend = backend;
                    self.hud.transport = transport;
                    if self.initial_native_res.is_none() && width > 0 && height > 0 {
                        self.initial_native_res = Some((width, height));
                    }
                    self.remote_video_size = Some((width, height));
                    self.sync_viewport(hwnd);
                    self.backend.send_session_display_ctrl(
                        self.session_id,
                        rc_client_core::display_ctrl::DisplayControlMsg::ListDisplays,
                    );
                    if !self.watch_only && !self.defaults_applied {
                        self.defaults_applied = true;
                        if self.privacy_mode != "off" {
                            self.backend.send_session_display_ctrl(
                                self.session_id,
                                rc_client_core::display_ctrl::DisplayControlMsg::SetPrivacyMode {
                                    mode: self.privacy_mode.clone(),
                                    preset: "preset-1".to_string(),
                                    custom_image_base64: None,
                                },
                            );
                        }
                        if self.host_muted {
                            self.backend.send_session_display_ctrl(
                                self.session_id,
                                rc_client_core::display_ctrl::DisplayControlMsg::SetHostMute {
                                    muted: true,
                                    restore_on_exit: true,
                                },
                            );
                        }
                    }
                    unsafe {
                        let _ = ShowWindow(self.viewport_hwnd, SW_SHOW);
                    }
                    if let Some(dh) = self.tools_drawer_hwnd {
                        if unsafe { IsWindow(dh) }.as_bool() {
                            let ptr = unsafe { GetWindowLongPtrW(dh, GWLP_USERDATA) } as *mut ToolWindowState;
                            if !ptr.is_null() {
                                unsafe {
                                    (*ptr).session_id = self.session_id;
                                    (*ptr).on_connected_ready();
                                }
                            }
                            invalidate(dh);
                        }
                    }
                    changed = true;
                }
                SessionUpdate::DisplaysState {
                    displays,
                    active_display_id,
                } => {
                    self.displays = displays;
                    self.active_display_id = active_display_id;
                    changed = true;
                }
                SessionUpdate::PrivacyState { mode, .. } => {
                    self.privacy_enabled = mode != "off";
                    self.privacy_mode = mode;
                    if let Some(sp) = self.security_popup_hwnd {
                        if unsafe { IsWindow(sp) }.as_bool() {
                            invalidate(sp);
                        }
                    }
                    changed = true;
                }
                SessionUpdate::HostMuteState { muted, .. } => {
                    self.host_muted = muted;
                    if let Some(sp) = self.security_popup_hwnd {
                        if unsafe { IsWindow(sp) }.as_bool() {
                            invalidate(sp);
                        }
                    }
                    changed = true;
                }
                SessionUpdate::DisplayConfig {
                    width,
                    height,
                    fps,
                    native_width,
                    native_height,
                    max_fps,
                    presets,
                    ..
                } => {
                    if width > 0 && height > 0 {
                        self.stream_res = (width, height);
                        self.remote_video_size = Some((width, height));
                        self.sync_viewport(hwnd);
                    }
                    if fps > 0 {
                        self.stream_fps = fps;
                    }
                    if max_fps > 0 {
                        self.max_fps = max_fps;
                    }
                    if native_width > 0 && native_height > 0 {
                        self.initial_native_res = Some((native_width, native_height));
                    }
                    if !presets.is_empty() {
                        self.display_presets = presets;
                    }
                }
                SessionUpdate::Hud(snap) => {
                    self.hud.apply_snapshot(&snap);
                    changed = true;
                }
                SessionUpdate::Disconnected {
                    reason, ui_error, ..
                }
                | SessionUpdate::Ended {
                    reason, ui_error, ..
                } => {
                    let msg = ui_error
                        .map(|e| e.message)
                        .filter(|m| !m.trim().is_empty())
                        .unwrap_or(reason);
                    self.status = format!("已断开: {msg}");
                    self.remote_video_size = None;
                    unsafe {
                        let _ = ShowWindow(self.viewport_hwnd, SW_HIDE);
                    }
                    self.backend.disconnect_session(self.session_id);
                    changed = true;
                    break;
                }
                _ => {}
            }
        }
        if changed {
            invalidate(hwnd);
        }
    }

    fn try_forward_mouse_move(&self, x_px: i32, y_px: i32) {
        if self.watch_only {
            return;
        }
        let r = self.vp_rect_px;
        if x_px < r.left || x_px >= r.right || y_px < r.top || y_px >= r.bottom {
            return;
        }
        let w = (r.right - r.left).max(1) as u32;
        let h = (r.bottom - r.top).max(1) as u32;
        let nx = normalize_coord((x_px - r.left) as u32, w);
        let ny = normalize_coord((y_px - r.top) as u32, h);
        self.backend
            .send_input(self.session_id, InputEvent::MouseMove { x: nx, y: ny });
    }

    fn try_forward_mouse_button(
        &self,
        x_px: i32,
        y_px: i32,
        button: MouseButton,
        pressed: bool,
    ) -> bool {
        if self.watch_only {
            return false;
        }
        let r = self.vp_rect_px;
        if x_px < r.left || x_px >= r.right || y_px < r.top || y_px >= r.bottom {
            return false;
        }
        self.backend
            .send_input(self.session_id, InputEvent::MouseButton { button, pressed });
        true
    }

    fn trigger_region(&mut self, hwnd: HWND, hit: HitRegion) {
        match hit {
            HitRegion::BtnWinMin => {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_MINIMIZE);
                }
            }
            HitRegion::BtnWinMax => {
                unsafe {
                    let cmd = if IsZoomed(hwnd).as_bool() {
                        SW_RESTORE
                    } else {
                        SW_MAXIMIZE
                    };
                    let _ = ShowWindow(hwnd, cmd);
                }
            }
            HitRegion::BtnWinClose => {
                unsafe {
                    let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            HitRegion::BtnSessionSecurity => {
                self.toggle_security_popup(hwnd);
            }
            HitRegion::BtnSessionTools => {
                self.toggle_tools_drawer(hwnd);
            }
            HitRegion::BtnSessionDisplay(idx) => {
                if let Some(d) = self.displays.get(idx) {
                    self.active_display_id = d.id;
                    self.backend.send_session_display_ctrl(
                        self.session_id,
                        rc_client_core::display_ctrl::DisplayControlMsg::SwitchDisplay {
                            display_id: d.id,
                        },
                    );
                }
            }
            HitRegion::BtnCreateVirtualDisplay => {
                self.backend.send_session_display_ctrl(
                    self.session_id,
                    rc_client_core::display_ctrl::DisplayControlMsg::CreateVirtualDisplay {
                        width: 1920,
                        height: 1080,
                        hidpi: false,
                    },
                );
            }
            HitRegion::BtnSessionOptions => {
                let mut res_items: Vec<(u32, String, bool)> = Vec::new();
                let mut res_choices: Vec<(u32, u32)> = Vec::new();
                if !self.display_presets.is_empty() {
                    for (idx, preset) in self.display_presets.iter().enumerate() {
                        let id = (idx + 1) as u32;
                        let lbl = if preset.is_native && !preset.label.contains("原生") {
                            format!("{} (原生)", preset.label)
                        } else {
                            preset.label.clone()
                        };
                        res_items.push((id, lbl, self.stream_res == (preset.width, preset.height)));
                        res_choices.push((preset.width, preset.height));
                    }
                } else {
                    if let Some((nw, nh)) = self.initial_native_res {
                        res_items.push((
                            1,
                            format!("原生分辨率 ({nw} × {nh})"),
                            self.stream_res == (0, 0) || self.stream_res == (nw, nh),
                        ));
                        res_choices.push((nw, nh));
                    }
                    for (fw, fh) in [
                        (3840u32, 2160u32),
                        (2560, 1440),
                        (1920, 1080),
                        (1600, 900),
                        (1280, 720),
                    ] {
                        if res_choices.iter().any(|&(w, h)| w == fw && h == fh) {
                            continue;
                        }
                        let id = (res_choices.len() + 1) as u32;
                        res_items.push((id, format!("{fw} × {fh}"), self.stream_res == (fw, fh)));
                        res_choices.push((fw, fh));
                    }
                }
                res_items.push((0, String::new(), false));
                if self.max_fps >= 120 {
                    res_items.push((101, "120 FPS".to_string(), self.stream_fps == 120));
                }
                res_items.push((102, "60 FPS 高刷".to_string(), self.stream_fps == 60));
                res_items.push((103, "30 FPS 省流".to_string(), self.stream_fps == 30));

                let qual_items = [
                    (201, "超清画质 (14 Mbps)", self.stream_bitrate_bps == 14_000_000),
                    (202, "高清画质 (8 Mbps)", self.stream_bitrate_bps == 8_000_000),
                    (203, "流畅画质 (4 Mbps)", self.stream_bitrate_bps == 4_000_000),
                    (204, "省流模式 (2 Mbps)", self.stream_bitrate_bps == 2_000_000),
                ];

                let disp_items: Vec<(u32, String, bool)> = self
                    .displays
                    .iter()
                    .take(16)
                    .enumerate()
                    .map(|(i, d)| {
                        let lbl = if d.name.trim().is_empty() {
                            format!("显示器 {} ({}×{})", d.id, d.width, d.height)
                        } else {
                            format!("{} ({}×{})", d.name, d.width, d.height)
                        };
                        (401 + i as u32, lbl, d.id == self.active_display_id)
                    })
                    .collect();

                let cmd = show_session_options_menu(
                    hwnd,
                    &res_items,
                    &qual_items,
                    &disp_items,
                    self.audio_muted,
                    self.host_muted,
                    self.privacy_enabled,
                    self.always_on_top,
                );
                match cmd {
                    0 => {}
                    101 => {
                        self.stream_fps = 120;
                        self.backend.send_session_command(
                            self.session_id,
                            SessionCommand::SetStreamParams {
                                width: self.stream_res.0,
                                height: self.stream_res.1,
                                fps: self.stream_fps,
                            },
                        );
                    }
                    102 => {
                        self.stream_fps = 60;
                        self.backend.send_session_command(
                            self.session_id,
                            SessionCommand::SetStreamParams {
                                width: self.stream_res.0,
                                height: self.stream_res.1,
                                fps: self.stream_fps,
                            },
                        );
                    }
                    103 => {
                        self.stream_fps = 30;
                        self.backend.send_session_command(
                            self.session_id,
                            SessionCommand::SetStreamParams {
                                width: self.stream_res.0,
                                height: self.stream_res.1,
                                fps: self.stream_fps,
                            },
                        );
                    }
                    201..=204 => {
                        self.stream_bitrate_bps = match cmd {
                            201 => 14_000_000,
                            202 => 8_000_000,
                            203 => 4_000_000,
                            _ => 2_000_000,
                        };
                        self.backend.send_session_command(
                            self.session_id,
                            SessionCommand::SetBitrate {
                                bps: self.stream_bitrate_bps,
                            },
                        );
                    }
                    301 => {
                        self.audio_muted = !self.audio_muted;
                        self.backend.send_session_command(
                            self.session_id,
                            SessionCommand::SetAudioMuted {
                                muted: self.audio_muted,
                            },
                        );
                    }
                    302 => {
                        self.always_on_top = !self.always_on_top;
                        let z = if self.always_on_top { HWND_TOPMOST } else { HWND_NOTOPMOST };
                        unsafe {
                            let _ = SetWindowPos(hwnd, z, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
                        }
                    }
                    303 => {
                        self.backend.request_idr(self.session_id);
                    }
                    304 => {
                        let next = !self.host_muted;
                        self.host_muted = next;
                        self.backend.send_session_display_ctrl(
                            self.session_id,
                            rc_client_core::display_ctrl::DisplayControlMsg::SetHostMute {
                                muted: next,
                                restore_on_exit: true,
                            },
                        );
                    }
                    305 => {
                        let next = !self.privacy_enabled;
                        self.privacy_enabled = next;
                        let custom_b64 = if next && !self.privacy_custom_image_path.trim().is_empty() {
                            std::fs::read(&self.privacy_custom_image_path)
                                .ok()
                                .map(|b| base64_encode_bytes(&b))
                        } else {
                            None
                        };
                        let preset = if custom_b64.is_some() {
                            "custom".to_string()
                        } else {
                            "preset-1".to_string()
                        };
                        self.backend.send_session_display_ctrl(
                            self.session_id,
                            rc_client_core::display_ctrl::DisplayControlMsg::SetPrivacyMode {
                                mode: if next { "privacy".to_string() } else { "off".to_string() },
                                preset,
                                custom_image_base64: custom_b64,
                            },
                        );
                    }
                    306 => {
                        self.backend.send_session_command(
                            self.session_id,
                            SessionCommand::LockRemoteScreen,
                        );
                    }
                    307 => {
                        self.backend.send_session_display_ctrl(
                            self.session_id,
                            rc_client_core::display_ctrl::DisplayControlMsg::ListDisplays,
                        );
                    }
                    401..=416 => {
                        if let Some(d) = self.displays.get((cmd - 401) as usize) {
                            self.active_display_id = d.id;
                            self.backend.send_session_display_ctrl(
                                self.session_id,
                                rc_client_core::display_ctrl::DisplayControlMsg::SwitchDisplay {
                                    display_id: d.id,
                                },
                            );
                        }
                    }
                    490 => {
                        self.backend.send_session_display_ctrl(
                            self.session_id,
                            rc_client_core::display_ctrl::DisplayControlMsg::CreateVirtualDisplay {
                                width: 1920,
                                height: 1080,
                                hidpi: false,
                            },
                        );
                    }
                    n => {
                        if let Some(&(rw, rh)) = res_choices.get((n as usize).saturating_sub(1)) {
                            self.stream_res = (rw, rh);
                            self.backend.send_session_command(
                                self.session_id,
                                SessionCommand::SetStreamParams {
                                    width: self.stream_res.0,
                                    height: self.stream_res.1,
                                    fps: self.stream_fps,
                                },
                            );
                        }
                    }
                }
            }
            HitRegion::BtnToggleFullscreen => {
                let next = !self.fullscreen;
                self.set_fullscreen(hwnd, next);
            }
            HitRegion::BtnSessionReconnect => {
                self.backend.disconnect_session(self.session_id);
                let new_id = self.backend.alloc_session_id();
                self.session_id = new_id;
                self.status = "正在重新连接...".to_string();
                self.remote_video_size = None;
                match &self.target {
                    ConnectTarget::Signaling(raw_digits) => {
                        self.backend.connect_remote(
                            hwnd,
                            new_id,
                            raw_digits.clone(),
                            self.connect_password.clone(),
                            self.strategy,
                            self.viewport_hwnd,
                            self.local_device_id.clone(),
                            self.watch_only,
                        );
                    }
                    ConnectTarget::Direct(addr) => {
                        self.backend.connect_direct(
                            hwnd,
                            new_id,
                            *addr,
                            self.connect_password.clone(),
                            Some(self.viewport_hwnd),
                            self.local_device_id.clone(),
                            false,
                            self.watch_only,
                        );
                    }
                }
                invalidate(hwnd);
            }
            _ => {}
        }
    }
}

impl AppWindowState {
    fn ensure_edit_font(&mut self, hwnd: HWND) {
        // SAFETY: `GetDpiForWindow` returns current monitor DPI.
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        if dpi == self.edit_font_dpi && !self.edit_font.is_invalid() {
            return;
        }
        let old = self.edit_font;
        let height = -((14 * dpi as i32 + 48) / 96);
        // SAFETY: Creating ClearType Segoe UI font scaled for `dpi`.
        let font = unsafe {
            CreateFontW(
                height,
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET.0 as u32,
                OUT_DEFAULT_PRECIS.0 as u32,
                CLIP_DEFAULT_PRECIS.0 as u32,
                CLEARTYPE_QUALITY.0 as u32,
                (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
                w!("Segoe UI"),
            )
        };
        if !font.is_invalid() {
            for ctrl in [
                self.edit_server,
                self.edit_user,
                self.edit_pass,
                self.edit_old_pass,
                self.edit_new_pass,
                self.edit_confirm_pass,
                self.edit_search,
                self.edit_target_code,
                self.edit_target_pass,
                self.edit_lock_pin,
                self.edit_rename_device,
                self.edit_host_pass,
                self.edit_proxy_url,
            ] {
                // SAFETY: Assigning DPI-scaled font to native EDIT control.
                unsafe {
                    let _ = SendMessageW(ctrl, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
                }
            }
            self.edit_font = font;
            self.edit_font_dpi = dpi;
            if !old.is_invalid() {
                // SAFETY: Free previous GDI font handle.
                unsafe {
                    let _ = DeleteObject(HGDIOBJ(old.0));
                }
            }
        }
    }

    fn apply_theme_to_window(&mut self, hwnd: HWND) {
        let dark: i32 = i32::from(self.shell.prefs.theme == ThemeMode::Dark);
        // SAFETY: Setting DWM dark mode attribute.
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&raw const dark).cast(),
                std::mem::size_of_val(&dark) as u32,
            );
        }
        for ctrl in [
            self.edit_server,
            self.edit_user,
            self.edit_pass,
            self.edit_old_pass,
            self.edit_new_pass,
            self.edit_confirm_pass,
            self.edit_search,
            self.edit_target_code,
            self.edit_target_pass,
            self.edit_lock_pin,
            self.edit_rename_device,
            self.edit_host_pass,
            self.edit_proxy_url,
        ] {
            // SAFETY: Repaint native EDIT controls when theme changes.
            unsafe {
                let _ = InvalidateRect(ctrl, None, true);
            }
        }
        let theme = self.shell.prefs.theme;
        self.session_windows.retain(|&raw| {
            let sh = HWND(raw as *mut c_void);
            if !unsafe { IsWindow(sh) }.as_bool() {
                return false;
            }
            unsafe {
                let _ = DwmSetWindowAttribute(
                    sh,
                    DWMWA_USE_IMMERSIVE_DARK_MODE,
                    (&raw const dark).cast(),
                    std::mem::size_of_val(&dark) as u32,
                );
                let ptr = GetWindowLongPtrW(sh, GWLP_USERDATA) as *mut SessionWindowState;
                if !ptr.is_null() {
                    (*ptr).theme = theme;
                    if let Some(sp) = (*ptr).security_popup_hwnd {
                        if IsWindow(sp).as_bool() {
                            invalidate(sp);
                        }
                    }
                    if let Some(dh) = (*ptr).tools_drawer_hwnd {
                        if IsWindow(dh).as_bool() {
                            let d_ptr = GetWindowLongPtrW(dh, GWLP_USERDATA) as *mut ToolWindowState;
                            if !d_ptr.is_null() {
                                (*d_ptr).theme = theme;
                            }
                            invalidate(dh);
                        }
                    }
                }
            }
            invalidate(sh);
            true
        });
        self.tool_windows.retain(|_, &mut raw| {
            let th = HWND(raw as *mut c_void);
            if !unsafe { IsWindow(th) }.as_bool() {
                return false;
            }
            unsafe {
                let _ = DwmSetWindowAttribute(
                    th,
                    DWMWA_USE_IMMERSIVE_DARK_MODE,
                    (&raw const dark).cast(),
                    std::mem::size_of_val(&dark) as u32,
                );
                let ptr = GetWindowLongPtrW(th, GWLP_USERDATA) as *mut ToolWindowState;
                if !ptr.is_null() {
                    (*ptr).theme = theme;
                }
            }
            invalidate(th);
            true
        });
    }

    fn render_ui(&mut self, hwnd: HWND) {
        self.ensure_edit_font(hwnd);
        let mut rect = RECT::default();
        // SAFETY: `hwnd` is valid on the UI thread.
        let _ = unsafe { GetClientRect(hwnd, &mut rect) };
        let is_logged_in = !matches!(self.shell.view, AppViewState::Login);
        let server_text = get_ctrl_text(self.edit_server);

        let focus = unsafe { GetFocus() };
        let focused_edit = if focus == self.edit_server {
            Some(EditField::Server)
        } else if focus == self.edit_user {
            Some(EditField::User)
        } else if focus == self.edit_pass {
            Some(EditField::Pass)
        } else if focus == self.edit_old_pass {
            Some(EditField::OldPass)
        } else if focus == self.edit_new_pass {
            Some(EditField::NewPass)
        } else if focus == self.edit_confirm_pass {
            Some(EditField::ConfirmPass)
        } else if focus == self.edit_search {
            Some(EditField::Search)
        } else if focus == self.edit_target_code {
            Some(EditField::TargetCode)
        } else if focus == self.edit_target_pass {
            Some(EditField::TargetPass)
        } else if focus == self.edit_lock_pin {
            Some(EditField::LockPin)
        } else if focus == self.edit_rename_device {
            Some(EditField::RenameDevice)
        } else if focus == self.edit_host_pass {
            Some(EditField::HostPass)
        } else if focus == self.edit_proxy_url {
            Some(EditField::ProxyUrl)
        } else {
            None
        };

        let is_maximized = unsafe { IsZoomed(hwnd) }.as_bool();
        let model = UiRenderModel {
            is_locked: self.shell.is_locked,
            is_logged_in,
            is_maximized,
            gate_step: self.gate_step,
            auth_tab: self.auth_tab,
            show_password: self.show_password,
            password_change_forced: self.password_change_forced,
            tab: self.tab,
            server: &server_text,
            account_email: &self.shell.account_email,
            status: &self.shell.status_message,
            error_msg: &self.error_msg,
            local_device_id: &self.shell.local_device_id,
            local_code: &self.shell.local_device_code,
            host_allow_remote: self.shell.host_allow_remote,
            strategy: self.shell.strategy,
            codec_pref: self.shell.codec_pref,
            filter: self.shell.filter,
            devices: &self.shell.devices,
            selected_device_id: self.shell.selected_device_id.as_deref(),
            prefs: &self.shell.prefs,
            hovered: self.hovered,
            pressed: self.pressed,
            focused_edit,
            signal_online: self.signal_online,
            busy: self.busy,
            scroll_devices: self.scroll_devices,
            scroll_settings: self.scroll_settings,
            cpu_info: &self.cpu_info,
            mem_mb: self.mem_mb,
            display_res: &self.display_res,
            hevc_ok: self.hevc_ok,
            active_controllers_count: self.active_controllers.len(),
            pending_approval: self.pending_approval.as_ref(),
            renaming_device_id: self.renaming_device_id.as_deref(),
            lan_peers: &self.lan_peers,
        };
        let _ = self.ui.render(hwnd, rect, &model);
        self.sync_edit_controls();
    }

    fn sync_edit_controls(&mut self) {
        let scale = self.ui.last_dpi / 96.0;
        let slots = [
            (self.edit_server, self.ui.edit_slots.server),
            (self.edit_user, self.ui.edit_slots.user),
            (self.edit_pass, self.ui.edit_slots.pass),
            (self.edit_old_pass, self.ui.edit_slots.old_pass),
            (self.edit_new_pass, self.ui.edit_slots.new_pass),
            (self.edit_confirm_pass, self.ui.edit_slots.confirm_pass),
            (self.edit_search, self.ui.edit_slots.search),
            (self.edit_target_code, self.ui.edit_slots.target_code),
            (self.edit_target_pass, self.ui.edit_slots.target_pass),
            (self.edit_lock_pin, self.ui.edit_slots.lock_pin),
            (self.edit_rename_device, self.ui.edit_slots.rename_device),
            (self.edit_host_pass, self.ui.edit_slots.host_pass),
            (self.edit_proxy_url, self.ui.edit_slots.proxy_url),
        ];
        for (idx, (ctrl, slot)) in slots.into_iter().enumerate() {
            place_edit(ctrl, slot, scale, &mut self.edit_cache[idx]);
        }
    }

    fn spawn_session_window(
        &mut self,
        raw_target: String,
        password: Option<String>,
        target_label: String,
        watch_only: bool,
    ) {
        let raw_digits: String = raw_target.chars().filter(|c| c.is_ascii_digit()).collect();
        if raw_digits.len() != 9 {
            self.shell.status_message = "请输入有效的 9 位数字设备码".to_string();
            return;
        }
        self.shell.prefs.record_recent(&raw_digits);
        self.spawn_session_window_inner(
            ConnectTarget::Signaling(raw_digits),
            password,
            target_label,
            watch_only,
        );
    }

    fn spawn_direct_session_window(
        &mut self,
        addr: std::net::SocketAddr,
        password: Option<String>,
        watch_only: bool,
    ) {
        let label = addr.to_string();
        self.spawn_session_window_inner(ConnectTarget::Direct(addr), password, label, watch_only);
    }

    fn spawn_session_window_inner(
        &mut self,
        target: ConnectTarget,
        password: Option<String>,
        target_label: String,
        watch_only: bool,
    ) {

        let session_id = self.backend.alloc_session_id();
        let title_str = format!("RabbitControl — {target_label}");
        let title_wide: Vec<u16> = title_str.encode_utf16().chain(std::iter::once(0)).collect();

        // SAFETY: Creating an independent top-level Win32 window for this remote desktop session.
        let Ok(hinstance) = (unsafe { GetModuleHandleW(None) }) else {
            return;
        };
        let Ok(session_hwnd) = (unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                SESSION_CLASS_NAME,
                PCWSTR(title_wide.as_ptr()),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                1180,
                740,
                None,
                None,
                hinstance,
                Some(ptr::null()),
            )
        }) else {
            self.shell.status_message = "创建独立远控窗口失败".to_string();
            return;
        };

        let round = DWMWCP_ROUND;
        let dark: i32 = i32::from(self.shell.prefs.theme == ThemeMode::Dark);
        unsafe {
            let _ = DwmSetWindowAttribute(
                session_hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&raw const round).cast(),
                std::mem::size_of_val(&round) as u32,
            );
            let _ = DwmSetWindowAttribute(
                session_hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&raw const dark).cast(),
                std::mem::size_of_val(&dark) as u32,
            );
        }

        let Ok(viewport_hwnd) = (unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!(""),
                WS_CHILD | WS_CLIPSIBLINGS,
                0,
                44,
                1160,
                660,
                session_hwnd,
                None,
                hinstance,
                None,
            )
        }) else {
            return;
        };

        // Detach local IME from the remote session window so typing in remote IME
        // never triggers local IME candidate windows.
        // SAFETY: `ImmAssociateContext(hwnd, 0)` is standard Win32 IME opt-out for `hwnd`.
        unsafe {
            ImmAssociateContext(session_hwnd, 0);
            ImmAssociateContext(viewport_hwnd, 0);
        }

        let Ok(ui) = FluentD2DRenderer::new() else {
            return;
        };

        let mut st = Box::new(SessionWindowState {
            session_id,
            backend: Arc::clone(&self.backend),
            ui,
            theme: self.shell.prefs.theme,
            target_label: target_label.clone(),
            status: "正在发起信令建连...".to_string(),
            hud: HudTelemetry::default(),
            watch_only,
            fullscreen: false,
            fullscreen_bar_expanded: false,
            hovered: None,
            pressed: None,
            viewport_hwnd,
            vp_rect_px: RECT::default(),
            remote_video_size: None,
            saved_placement: None,
            saved_style: None,
            initial_native_res: None,
            display_presets: Vec::new(),
            stream_res: (0, 0),
            stream_fps: 60,
            max_fps: 60,
            stream_bitrate_bps: 14_000_000,
            audio_muted: false,
            always_on_top: false,
            displays: Vec::new(),
            active_display_id: 0,
            host_muted: !watch_only,
            privacy_enabled: !watch_only,
            privacy_mode: if watch_only { "off".to_string() } else { "black".to_string() },
            privacy_custom_image_path: self.shell.prefs.privacy_custom_image_path.clone(),
            auto_lock_on_disconnect: !watch_only,
            defaults_applied: false,
            security_popup_hwnd: None,
            target: target.clone(),
            connect_password: password.clone(),
            strategy: self.shell.strategy,
            local_device_id: self.shell.local_device_id.clone(),
            terminal_font_size: self.shell.prefs.terminal_font_size,
            tools_drawer_hwnd: None,
            tools_drawer_open: false,
            tools_drawer_width_dp: None,
        });
        self.session_windows.push(session_hwnd.0 as isize);
        st.sync_viewport(session_hwnd);

        let st_ptr = Box::into_raw(st);
        unsafe {
            SetWindowLongPtrW(session_hwnd, GWLP_USERDATA, st_ptr as isize);
            let _ = SetTimer(session_hwnd, TIMER_HUD_ID, 250, None);
        }
        center_window_on_work_area(session_hwnd);
        unsafe {
            let _ = ShowWindow(session_hwnd, SW_SHOW);
        }

        match target {
            ConnectTarget::Signaling(raw_digits) => {
                self.backend.connect_remote(
                    session_hwnd,
                    session_id,
                    raw_digits,
                    password,
                    self.shell.strategy,
                    viewport_hwnd,
                    self.shell.local_device_id.clone(),
                    watch_only,
                );
            }
            ConnectTarget::Direct(addr) => {
                self.backend.connect_direct(
                    session_hwnd,
                    session_id,
                    addr,
                    password,
                    Some(viewport_hwnd),
                    self.shell.local_device_id.clone(),
                    false,
                    watch_only,
                );
            }
        }
        self.shell.status_message = format!("已在独立窗口发起连接: {target_label}");
    }

    fn handle_backend_event(&mut self, hwnd: HWND, ev: BackendEvent) {
        self.busy = false;
        match ev {
            BackendEvent::ProbeOk {
                config,
                latency_ms,
                allow_registration,
            } => {
                self.shell.server = config;
                self.error_msg.clear();
                let reg_hint = if allow_registration { "支持注册" } else { "仅限登录" };
                self.shell.status_message =
                    format!("服务器连接正常（延迟 {latency_ms} ms，{reg_hint}）");
                self.gate_step = GateStep::Auth;
                unsafe {
                    let _ = SetFocus(self.edit_user);
                }
            }
            BackendEvent::ProbeErr(err) => {
                self.error_msg = err;
            }
            BackendEvent::AuthOk {
                config,
                session,
                local_device_id,
                devices,
            } => {
                self.error_msg.clear();
                self.shell.local_device_id = local_device_id.clone();
                self.shell.local_device_code = if local_device_id.is_empty() {
                    String::new()
                } else {
                    format_device_id(&local_device_id)
                };
                self.shell.devices = devices.iter().map(DeviceItem::from).collect();
                self.shell.enter_workspace(config, &session.email);
                self.password_change_forced = false;
                set_ctrl_text(self.edit_old_pass, "");
                set_ctrl_text(self.edit_new_pass, "");
                set_ctrl_text(self.edit_confirm_pass, "");
                self.shell.status_message = format!(
                    "已连接 {} · 共 {} 台设备",
                    mask_server_host(&self.shell.server.server_host),
                    self.shell.devices.len()
                );
                if self.shell.host_allow_remote {
                    let ft_dir = (!self.shell.prefs.file_transfer_dir.trim().is_empty())
                        .then(|| std::path::PathBuf::from(&self.shell.prefs.file_transfer_dir));
                    if let Err(err) = self.backend.start_host(
                        true,
                        self.host_password.clone(),
                        self.shell.prefs.host_require_approval,
                        ft_dir,
                    ) {
                        tracing::error!(%err, "failed to start HostHandle on AuthOk");
                        self.error_msg = format!("开启被控服务失败: {err}");
                    }
                }
                self.backend.set_upnp_enabled(self.shell.prefs.upnp_enabled);
                if !self.shell.prefs.proxy_url.trim().is_empty() {
                    let _ = self.backend.set_proxy_url(&self.shell.prefs.proxy_url);
                }
                self.lan_peers = self.backend.list_lan_peers();
                self.tab = NavTab::Devices;
            }
            BackendEvent::AuthErr(err) => {
                if !matches!(self.shell.view, AppViewState::Login) {
                    self.shell.view = AppViewState::Login;
                    self.gate_step = GateStep::Auth;
                }
                self.error_msg = err;
            }
            BackendEvent::PasswordChangeRequired { config, session } => {
                self.shell.server = config;
                self.shell.account_email = session.email;
                self.shell.view = AppViewState::Login;
                self.gate_step = GateStep::ChangePassword;
                self.password_change_forced = true;
                self.error_msg.clear();
                self.shell.status_message = "首次登录需修改初始密码".to_string();
                let current_login_pass = get_ctrl_text(self.edit_pass);
                if get_ctrl_text(self.edit_old_pass).is_empty() && !current_login_pass.is_empty() {
                    set_ctrl_text(self.edit_old_pass, &current_login_pass);
                }
                set_ctrl_text(self.edit_new_pass, "");
                set_ctrl_text(self.edit_confirm_pass, "");
                let focus_target = if get_ctrl_text(self.edit_old_pass).is_empty() {
                    self.edit_old_pass
                } else {
                    self.edit_new_pass
                };
                unsafe {
                    let _ = SetFocus(focus_target);
                }
            }
            BackendEvent::PasswordChangeErr(err) => {
                self.error_msg = err;
            }
            BackendEvent::CertsCleared => {
                self.shell.devices.clear();
                self.shell.local_device_id.clear();
                self.shell.local_device_code.clear();
                self.signal_online = false;
                self.password_change_forced = false;
                self.shell.view = AppViewState::Login;
                self.gate_step = GateStep::Server;
                self.error_msg.clear();
                self.shell.status_message = "已清理本地旧证书与缓存，请重新检测服务器".to_string();
                unsafe {
                    let _ = SetFocus(self.edit_server);
                }
            }
            BackendEvent::DevicesRefreshed(devices) => {
                self.shell.devices = devices.iter().map(DeviceItem::from).collect();
                self.shell.status_message =
                    format!("设备列表已刷新 · 共 {} 台设备", self.shell.devices.len());
            }
            BackendEvent::DevicesErr(err) => {
                self.shell.status_message = format!("刷新失败: {err}");
            }
            BackendEvent::DeviceActionErr(err) => {
                self.error_msg = err.clone();
                self.shell.status_message = err;
            }
            BackendEvent::HostApprovalRequested(prompt) => {
                self.pending_approval = Some(prompt);
            }
            BackendEvent::HostApprovalCancelled(gen) => {
                if self.pending_approval.as_ref().is_some_and(|p| p.generation == gen) {
                    self.pending_approval = None;
                }
            }
            BackendEvent::ActiveControllersChanged(controllers) => {
                self.active_controllers = controllers;
            }
            BackendEvent::WolResult(res) => {
                self.shell.status_message = if res.ok {
                    format!("远程开机指令已发送 ({})", res.method)
                } else {
                    format!("远程开机失败: {}", res.message)
                };
            }
            BackendEvent::WolErr(err) => {
                self.shell.status_message = format!("远程开机失败: {err}");
            }
            BackendEvent::DeviceStatusChanged(ev) => {
                let norm_id: String = ev.device_id.chars().filter(|c| !c.is_whitespace()).collect();
                if let Some(dev) = self.shell.devices.iter_mut().find(|d| d.device_id == norm_id) {
                    dev.online = ev.online;
                    if !ev.os.trim().is_empty() {
                        dev.os = ev.os.clone();
                    }
                    if !ev.app_version.trim().is_empty() {
                        dev.app_version = ev.app_version.clone();
                    }
                    if !ev.cpu_model.trim().is_empty() {
                        dev.cpu_model = ev.cpu_model.clone();
                    }
                    if !ev.mac_address.trim().is_empty() {
                        dev.mac_address = ev.mac_address.clone();
                    }
                    if ev.total_memory_mb > 0 {
                        dev.total_memory_mb = ev.total_memory_mb;
                    }
                    if !ev.os_version.trim().is_empty() {
                        dev.os_version = ev.os_version.clone();
                    }
                    if !ev.gpu_model.trim().is_empty() {
                        dev.gpu_model = ev.gpu_model.clone();
                    }
                    if !ev.alias.trim().is_empty() {
                        dev.name = ev.alias.trim().to_string();
                    } else if !ev.hostname.trim().is_empty() {
                        dev.name = ev.hostname.trim().to_string();
                    }
                } else if !norm_id.is_empty() && !matches!(self.shell.view, AppViewState::Login) {
                    // New device registered on the account: fetch full device list automatically.
                    self.backend.refresh_devices(hwnd, self.shell.server.clone());
                }
            }
            BackendEvent::SignalStatus(snap) => {
                if let Some(id) = snap.device_id {
                    self.shell.local_device_id = id.clone();
                    self.shell.local_device_code = format_device_id(&id);
                }
                let was_online = self.signal_online;
                self.signal_online = matches!(snap.state, ServerConnectionState::Connected);
                if self.signal_online && !was_online && !matches!(self.shell.view, AppViewState::Login) {
                    self.backend.refresh_devices(hwnd, self.shell.server.clone());
                }
                match snap.state {
                    ServerConnectionState::Connected => {
                        self.shell.status_message = format!(
                            "信令已在线 ({}) · 共 {} 台设备",
                            mask_server_host(&snap.server_host),
                            self.shell.devices.len()
                        );
                    }
                    ServerConnectionState::Connecting => {
                        self.shell.status_message = "正在连接信令服务器...".to_string();
                    }
                    ServerConnectionState::Error => {
                        if let Some(err) = snap.error_message {
                            self.shell.status_message = format!("信令异常: {err}");
                        }
                    }
                    ServerConnectionState::Disabled => {}
                }
            }
            BackendEvent::SessionConnected { .. } | BackendEvent::SessionFailed { .. } => {}
        }
        invalidate(hwnd);
    }

    fn trigger_region(&mut self, hwnd: HWND, hit: HitRegion) {
        self.error_msg.clear();
        match hit {
            HitRegion::BtnUnlock => {
                let pin = get_ctrl_text(self.edit_lock_pin);
                if let Some(expected) = &self.shell.prefs.lock_pin_hash {
                    if &hash_lock_pin(&pin) == expected {
                        self.shell.is_locked = false;
                        set_ctrl_text(self.edit_lock_pin, "");
                    } else {
                        self.error_msg = "安全密钥错误，请重试".to_string();
                    }
                } else {
                    self.shell.is_locked = false;
                }
            }
            HitRegion::BtnUnlockLogout => {
                self.shell.prefs.lock_pin_hash = None;
                self.shell.prefs.save();
                self.shell.is_locked = false;
                self.backend.logout(None);
                self.shell.devices.clear();
                self.shell.view = AppViewState::Login;
                self.gate_step = GateStep::Auth;
            }
            HitRegion::BtnProbeServer | HitRegion::BtnConfirmServer => {
                let host = get_ctrl_text(self.edit_server);
                if host.trim().is_empty() {
                    self.error_msg = "请输入服务器地址（IP 或域名）".to_string();
                } else {
                    self.busy = true;
                    self.shell.status_message = "正在探测服务器与 TLS 证书...".to_string();
                    self.backend.probe_server(hwnd, host, self.shell.server.clone());
                }
            }
            HitRegion::LinkChangeServer => {
                self.gate_step = GateStep::Server;
            }
            HitRegion::BtnClearCerts => {
                self.shell.server = self.backend.clear_old_certs(hwnd, self.shell.server.clone());
            }
            HitRegion::BtnOpenChangePassword => {
                set_ctrl_text(self.edit_old_pass, "");
                set_ctrl_text(self.edit_new_pass, "");
                set_ctrl_text(self.edit_confirm_pass, "");
                self.password_change_forced = false;
                self.shell.view = AppViewState::Login;
                self.gate_step = GateStep::ChangePassword;
                self.shell.status_message = "请输入当前密码与新密码".to_string();
                unsafe {
                    let _ = SetFocus(self.edit_old_pass);
                }
            }
            HitRegion::BtnCancelChangePassword => {
                self.shell.view = AppViewState::MainWorkspace;
                self.tab = NavTab::Settings;
            }
            HitRegion::BtnChangePasswordLogout => {
                self.backend.logout(None);
                self.shell.devices.clear();
                self.shell.local_device_id.clear();
                self.shell.local_device_code.clear();
                self.password_change_forced = false;
                self.shell.view = AppViewState::Login;
                self.gate_step = GateStep::Auth;
                self.shell.status_message = String::new();
            }
            HitRegion::BtnSubmitChangePassword => {
                let old_p = get_ctrl_text(self.edit_old_pass);
                let new_p = get_ctrl_text(self.edit_new_pass);
                let confirm_p = get_ctrl_text(self.edit_confirm_pass);
                if old_p.is_empty() || new_p.is_empty() || confirm_p.is_empty() {
                    self.error_msg = "请填写当前密码、新密码与确认密码".to_string();
                } else if new_p.chars().count() < 8 {
                    self.error_msg = "新密码长度不能少于 8 位".to_string();
                } else if new_p != confirm_p {
                    self.error_msg = "两次输入的新密码不一致".to_string();
                } else if new_p == old_p {
                    self.error_msg = "新密码不能与当前密码相同".to_string();
                } else {
                    self.busy = true;
                    self.shell.status_message = "正在修改密码并同步设备...".to_string();
                    self.backend.change_password(
                        hwnd,
                        self.shell.server.clone(),
                        old_p,
                        new_p,
                    );
                }
            }
            HitRegion::TabLogin => self.auth_tab = AuthTab::Login,
            HitRegion::TabRegister => self.auth_tab = AuthTab::Register,
            HitRegion::BtnTogglePassEye => {
                self.show_password = !self.show_password;
                let ch: usize = if self.show_password { 0 } else { 0x25CF };
                unsafe {
                    let _ = SendMessageW(self.edit_pass, EM_SETPASSWORDCHAR, WPARAM(ch), LPARAM(0));
                    let _ = InvalidateRect(self.edit_pass, None, true);
                }
            }
            HitRegion::BtnLogin => {
                let email = get_ctrl_text(self.edit_user);
                let pass = get_ctrl_text(self.edit_pass);
                if email.trim().is_empty() || pass.is_empty() {
                    self.error_msg = "请输入邮箱和密码".to_string();
                } else {
                    self.busy = true;
                    self.shell.status_message = if self.auth_tab == AuthTab::Login {
                        "正在登录并注册设备...".to_string()
                    } else {
                        "正在注册账号并绑定设备...".to_string()
                    };
                    self.backend.authenticate(
                        hwnd,
                        self.shell.server.clone(),
                        email,
                        pass,
                        self.auth_tab == AuthTab::Register,
                    );
                }
            }
            HitRegion::NavDevices => {
                self.tab = NavTab::Devices;
                self.scroll_devices = 0.0;
            }
            HitRegion::NavConnect => {
                self.tab = NavTab::Connect;
            }
            HitRegion::NavSettings => {
                self.tab = if self.tab == NavTab::Settings || self.tab == NavTab::Connect {
                    NavTab::Devices
                } else {
                    NavTab::Settings
                };
                self.scroll_settings = 0.0;
            }
            HitRegion::ToggleOnlineOnly => {
                self.shell.filter = if self.shell.filter == DeviceFilter::OnlineOnly {
                    DeviceFilter::All
                } else {
                    DeviceFilter::OnlineOnly
                };
                self.scroll_devices = 0.0;
            }
            HitRegion::BtnRefreshDevices => {
                self.busy = true;
                self.shell.status_message = "正在刷新设备列表...".to_string();
                self.backend.refresh_devices(hwnd, self.shell.server.clone());
            }
            HitRegion::BtnDeviceStar(idx) => {
                if let Some(dev) = self.shell.devices.get(idx) {
                    self.shell.prefs.toggle_favorite(&dev.device_id);
                }
            }
            HitRegion::BtnDeviceSelect(idx) => {
                if let Some(dev) = self.shell.devices.get(idx) {
                    self.shell.selected_device_id = Some(dev.device_id.clone());
                }
            }
            HitRegion::BtnCopyDeviceCode(idx) => {
                if let Some(dev) = self.shell.devices.get(idx) {
                    let mut cb = WinClipboardBackend;
                    let _ = cb.write_text(&dev.formatted_id);
                    self.shell.status_message = format!("已复制识别码 {}", dev.formatted_id);
                }
            }
            HitRegion::BtnCloseDetail => {
                self.shell.selected_device_id = None;
            }
            HitRegion::BtnConnectDetail => {
                if let Some(sel_id) = self.shell.selected_device_id.clone() {
                    let label = self
                        .shell
                        .devices
                        .iter()
                        .find(|d| d.device_id == sel_id)
                        .map(|d| d.name.clone())
                        .unwrap_or_else(|| format_device_id(&sel_id));
                    self.spawn_session_window(sel_id, None, label, false);
                }
            }
            HitRegion::BtnDeviceWatchOnly(idx) => {
                if let Some(dev) = self.shell.devices.get(idx).cloned() {
                    if dev.online {
                        self.spawn_session_window(dev.device_id, None, dev.name, true);
                    }
                }
            }
            HitRegion::BtnDeviceConnect(idx) => {
                if let Some(dev) = self.shell.devices.get(idx).cloned() {
                    if dev.online {
                        self.spawn_session_window(dev.device_id, None, dev.name, false);
                    }
                }
            }
            HitRegion::BtnEnterDirectConnect => {
                self.error_msg.clear();
                self.shell.status_message.clear();
                self.gate_step = GateStep::DirectConnect;
                set_edit_cue(self.edit_target_code, "例如 100.64.1.2 或 100.64.1.2:9901");
            }
            HitRegion::BtnBackToServerAuth => {
                self.error_msg.clear();
                self.shell.status_message.clear();
                self.gate_step = GateStep::Server;
                set_edit_cue(self.edit_target_code, "");
            }
            HitRegion::BtnDirectConnect | HitRegion::BtnDirectConnectWatchOnly => {
                let raw = get_ctrl_text(self.edit_target_code);
                let pass = get_ctrl_text(self.edit_target_pass);
                if let Some(addr) = parse_direct_addr(&raw) {
                    self.error_msg.clear();
                    self.spawn_direct_session_window(
                        addr,
                        if pass.is_empty() { None } else { Some(pass) },
                        hit == HitRegion::BtnDirectConnectWatchOnly,
                    );
                } else {
                    self.error_msg = "请输入有效 IP 或 IP:端口（如 100.64.1.2:9901）".to_string();
                }
            }
            HitRegion::BtnDirectToolFiles
            | HitRegion::BtnDirectToolTerminal
            | HitRegion::BtnDirectToolPortForward => {
                let raw = get_ctrl_text(self.edit_target_code);
                let pass = get_ctrl_text(self.edit_target_pass);
                if let Some(addr) = parse_direct_addr(&raw) {
                    self.error_msg.clear();
                    let tab = match hit {
                        HitRegion::BtnDirectToolFiles => ToolTab::Files,
                        HitRegion::BtnDirectToolTerminal => ToolTab::Terminal,
                        _ => ToolTab::PortForward,
                    };
                    self.open_direct_tool_window(
                        addr,
                        if pass.is_empty() { None } else { Some(pass) },
                        tab,
                    );
                } else {
                    self.error_msg = "请输入有效 IP 或 IP:端口（如 100.64.1.2:9901）".to_string();
                }
            }
            HitRegion::BtnConnect => {
                let code = get_ctrl_text(self.edit_target_code);
                let pass = get_ctrl_text(self.edit_target_pass);
                let pass_opt = if pass.is_empty() { None } else { Some(pass) };
                if code.trim().is_empty() {
                    self.shell.status_message = "请输入 9 位识别码或 IP:端口".to_string();
                } else if let Some(addr) = parse_direct_addr(&code) {
                    self.spawn_direct_session_window(addr, pass_opt, false);
                } else {
                    let label = format_device_id(&code);
                    self.spawn_session_window(code, pass_opt, label, false);
                }
            }
            HitRegion::BtnQuickRecentCode(idx) => {
                if let Some(code) = self.shell.prefs.recent_codes.get(idx).cloned() {
                    set_ctrl_text(self.edit_target_code, &code);
                }
            }
            HitRegion::BtnCopyLocalCode => {
                if !self.shell.local_device_code.is_empty() {
                    let mut cb = WinClipboardBackend;
                    let _ = cb.write_text(&self.shell.local_device_code);
                    self.shell.status_message = "已复制本机 9 位识别码到剪贴板".to_string();
                }
            }
            HitRegion::ToggleHostAllow => {
                if !self.shell.host_allow_remote {
                    let ft_dir = (!self.shell.prefs.file_transfer_dir.trim().is_empty())
                        .then(|| std::path::PathBuf::from(&self.shell.prefs.file_transfer_dir));
                    match self.backend.start_host(
                        true,
                        self.host_password.clone(),
                        self.shell.prefs.host_require_approval,
                        ft_dir,
                    ) {
                        Ok(addr) => {
                            self.shell.host_allow_remote = true;
                            self.shell.status_message = format!("已开启被控服务（监听 {addr}）");
                        }
                        Err(err) => {
                            self.shell.host_allow_remote = false;
                            self.error_msg = format!("开启被控服务失败: {err}");
                        }
                    }
                } else {
                    self.backend.stop_host();
                    self.shell.host_allow_remote = false;
                    self.shell.status_message = "已关闭本机被控服务".to_string();
                }
            }
            HitRegion::BtnSaveHostPass => {
                let p = get_ctrl_text(self.edit_host_pass);
                if p.trim().is_empty() {
                    self.shell.status_message = "请输入被控访问密码".to_string();
                } else {
                    self.host_password = Some(p.clone());
                    self.backend.set_host_password(Some(p), false);
                    self.shell.status_message = "已设置本机被控访问密码".to_string();
                }
            }
            HitRegion::BtnClearHostPass => {
                self.host_password = None;
                set_ctrl_text(self.edit_host_pass, "");
                self.backend.set_host_password(None, false);
                self.shell.status_message = "已清空本机被控访问密码".to_string();
            }
            HitRegion::BtnToggleRequireApproval => {
                self.shell.prefs.host_require_approval = !self.shell.prefs.host_require_approval;
                self.shell.prefs.save();
                if self.shell.host_allow_remote {
                    self.backend.stop_host();
                    let ft_dir = (!self.shell.prefs.file_transfer_dir.trim().is_empty())
                        .then(|| std::path::PathBuf::from(&self.shell.prefs.file_transfer_dir));
                    let _ = self.backend.start_host(
                        true,
                        self.host_password.clone(),
                        self.shell.prefs.host_require_approval,
                        ft_dir,
                    );
                }
                self.shell.status_message = if self.shell.prefs.host_require_approval {
                    "协助连接将弹窗人工审批".to_string()
                } else {
                    "协助连接将自动放行".to_string()
                };
            }
            HitRegion::BtnDisconnectControllers => {
                self.backend.disconnect_active_controllers();
                self.active_controllers.clear();
                self.shell.status_message = "已断开当前所有控制端连接".to_string();
            }
            HitRegion::BtnApproveHost => {
                if let Some(prompt) = self.pending_approval.take() {
                    self.backend.respond_host_approval(prompt.generation, true);
                    self.shell.status_message = "已允许远程协助连接".to_string();
                }
            }
            HitRegion::BtnDenyHost => {
                if let Some(prompt) = self.pending_approval.take() {
                    self.backend.respond_host_approval(prompt.generation, false);
                    self.shell.status_message = "已拒绝远程协助请求".to_string();
                }
            }
            HitRegion::BtnRenameDevice => {
                if let Some(sel) = self.shell.selected_device() {
                    let id = sel.device_id.clone();
                    set_ctrl_text(self.edit_rename_device, &sel.name);
                    self.renaming_device_id = Some(id);
                    unsafe {
                        let _ = SetFocus(self.edit_rename_device);
                    }
                }
            }
            HitRegion::BtnSaveRename => {
                if let Some(id) = self.renaming_device_id.take() {
                    let alias = get_ctrl_text(self.edit_rename_device);
                    if !alias.trim().is_empty() {
                        self.backend.rename_device(hwnd, self.shell.server.clone(), id, alias);
                        self.shell.status_message = "正在重命名设备...".to_string();
                    }
                }
            }
            HitRegion::BtnCancelRename => {
                self.renaming_device_id = None;
            }
            HitRegion::BtnRemoveDevice => {
                if let Some(sel) = self.shell.selected_device() {
                    let id = sel.device_id.clone();
                    self.shell.selected_device_id = None;
                    self.renaming_device_id = None;
                    self.backend.remove_device(hwnd, self.shell.server.clone(), id);
                    self.shell.status_message = "正在移除设备...".to_string();
                }
            }
            HitRegion::BtnWolDevice => {
                if let Some(sel) = self.shell.selected_device() {
                    let id = sel.device_id.clone();
                    self.backend.request_wol(hwnd, id);
                    self.shell.status_message = "正在发送 Wake-on-LAN 唤醒包...".to_string();
                }
            }
            HitRegion::BtnRefreshLan => {
                self.lan_peers = self.backend.list_lan_peers();
                self.shell.status_message = format!("局域网发现已刷新 · {} 台设备", self.lan_peers.len());
            }
            HitRegion::BtnLanConnect(idx) => {
                if let Some(peer) = self.lan_peers.get(idx).cloned() {
                    if let Ok(sock) = peer.addr.parse::<std::net::SocketAddr>() {
                        self.spawn_direct_session_window(sock, None, false);
                    }
                }
            }
            HitRegion::BtnToggleAutostart => {
                let next = !self.shell.prefs.autostart;
                match backend::set_windows_autostart(next) {
                    Ok(()) => {
                        self.shell.prefs.autostart = next;
                        self.shell.prefs.save();
                        self.shell.status_message = if next {
                            "已开启开机自启".to_string()
                        } else {
                            "已关闭开机自启".to_string()
                        };
                    }
                    Err(e) => {
                        self.shell.status_message = format!("设置开机自启失败: {e}");
                    }
                }
            }
            HitRegion::BtnToggleUpnp => {
                let next = !self.shell.prefs.upnp_enabled;
                self.shell.prefs.upnp_enabled = next;
                self.shell.prefs.save();
                self.backend.set_upnp_enabled(next);
                self.shell.status_message = if next { "已开启 UPnP" } else { "已关闭 UPnP" }.to_string();
            }
            HitRegion::BtnSaveProxy => {
                let raw = get_ctrl_text(self.edit_proxy_url);
                match self.backend.set_proxy_url(&raw) {
                    Ok(()) => {
                        self.shell.prefs.proxy_url = raw.trim().to_string();
                        self.shell.prefs.save();
                        self.shell.status_message = if self.shell.prefs.proxy_url.is_empty() {
                            "已清除网络代理".to_string()
                        } else {
                            format!("已应用代理: {}", self.shell.prefs.proxy_url)
                        };
                    }
                    Err(e) => {
                        self.shell.status_message = format!("代理配置无效: {e}");
                    }
                }
            }
            HitRegion::BtnPickPrivacyImage => {
                if let Some(path) = pick_file_dialog("图片文件 (*.png;*.jpg;*.jpeg)|*.png;*.jpg;*.jpeg") {
                    self.shell.prefs.privacy_custom_image_path = path.clone();
                    self.shell.prefs.save();
                    self.shell.status_message = format!("已设置自定义隐私屏图片: {path}");
                }
            }
            HitRegion::BtnClearPrivacyImage => {
                self.shell.prefs.privacy_custom_image_path.clear();
                self.shell.prefs.save();
                self.shell.status_message = "已恢复默认隐私屏".to_string();
            }
            HitRegion::BtnPickTransferDir => {
                if let Some(dir) = pick_folder_dialog() {
                    self.shell.prefs.file_transfer_dir = dir.clone();
                    self.shell.prefs.save();
                    self.backend.set_host_file_transfer_dir(Some(std::path::PathBuf::from(&dir)));
                    self.shell.status_message = format!("已设置默认接收目录: {dir}");
                }
            }
            HitRegion::BtnToolFiles => {
                self.open_selected_device_tool(ToolTab::Files);
            }
            HitRegion::BtnToolTerminal => {
                self.open_selected_device_tool(ToolTab::Terminal);
            }
            HitRegion::BtnToolPortForward => {
                self.open_selected_device_tool(ToolTab::PortForward);
            }
            HitRegion::BtnToggleTheme => {
                self.shell.prefs.theme = self.shell.prefs.theme.toggle();
                self.shell.prefs.save();
                self.apply_theme_to_window(hwnd);
            }
            HitRegion::BtnCycleStrategy => {
                self.shell.strategy = self.shell.strategy.next();
            }
            HitRegion::BtnCycleCodec => {
                self.shell.codec_pref = self.shell.codec_pref.next();
            }
            HitRegion::BtnSetLockPin => {
                let pin = get_ctrl_text(self.edit_lock_pin);
                if pin.trim().len() < 4 {
                    self.shell.status_message = "安全密钥至少需要 4 位字符".to_string();
                } else {
                    self.shell.prefs.lock_pin_hash = Some(hash_lock_pin(pin.trim()));
                    self.shell.prefs.save();
                    set_ctrl_text(self.edit_lock_pin, "");
                    self.shell.status_message = "已保存安全锁屏密钥".to_string();
                }
            }
            HitRegion::BtnLockNow => {
                if self.shell.prefs.lock_pin_hash.is_some() {
                    self.shell.is_locked = true;
                }
            }
            HitRegion::BtnLogout => {
                let dev_id = if self.shell.local_device_id.is_empty() {
                    None
                } else {
                    Some(self.shell.local_device_id.as_str())
                };
                self.backend.logout(dev_id);
                self.shell.devices.clear();
                self.shell.local_device_id.clear();
                self.shell.local_device_code.clear();
                self.shell.view = AppViewState::Login;
                self.gate_step = GateStep::Auth;
                self.shell.status_message = String::new();
            }
            HitRegion::BtnWinMin => {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_MINIMIZE);
                }
            }
            HitRegion::BtnWinMax => {
                unsafe {
                    let cmd = if IsZoomed(hwnd).as_bool() {
                        SW_RESTORE
                    } else {
                        SW_MAXIMIZE
                    };
                    let _ = ShowWindow(hwnd, cmd);
                }
            }
            HitRegion::BtnWinClose => {
                unsafe {
                    let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            HitRegion::BtnSessionSecurity
            | HitRegion::BtnSessionTools
            | HitRegion::BtnSessionOptions
            | HitRegion::BtnToggleFullscreen
            | HitRegion::BtnSessionReconnect
            | HitRegion::BtnSessionDisplay(_)
            | HitRegion::BtnCreateVirtualDisplay => {}
        }
        invalidate(hwnd);
    }
}

fn main() {
    // SAFETY: Standard Windows 10 1703+ Per-Monitor V2 DPI awareness initialization.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    if std::env::args().any(|a| a == "--probe") {
        unsafe {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
        rc_win_platform::register_all();
        let hw = rc_client_core::platform::device_hardware_info();
        let primary_display = rc_client_core::platform::main_display_logical_resolution();
        run_probe(&hw, primary_display);
        return;
    }

    let log_dir = rc_client_core::server_config::default_config_path()
        .parent()
        .map(|p| p.join("logs"))
        .unwrap_or_else(|| std::path::PathBuf::from("logs"));
    let _ = std::fs::create_dir_all(&log_dir);
    let log_file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_dir.join("win-app.log"))
        .ok();
    if let Some(file) = log_file {
        tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(std::sync::Mutex::new(file))
            .with_env_filter(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
            )
            .init();
    } else {
        tracing_subscriber::fmt()
            .with_env_filter(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
            )
            .init();
    }

    rc_win_platform::register_all();
    let hw = rc_client_core::platform::device_hardware_info();
    let primary_display = rc_client_core::platform::main_display_logical_resolution();
    tracing::info!(?hw, ?primary_display, "RabbitControl Windows initialized");

    if let Err(err) = run_window_loop(&hw, primary_display) {
        tracing::error!(?err, "window loop exited with error");
        std::process::exit(1);
    }
}

fn base64_encode_bytes(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((triple >> 6) & 0x3F) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(triple & 0x3F) as usize] as char } else { '=' });
    }
    out
}

fn pick_file_dialog(filter: &str) -> Option<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    let script = format!(
        "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.OpenFileDialog; $d.Filter = '{}'; if ($d.ShowDialog() -eq 'OK') {{ $d.FileName }}",
        filter.replace('\'', "''")
    );
    let out = std::process::Command::new("powershell")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["-NoProfile", "-STA", "-Command", &script])
        .output()
        .ok()?;
    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!path.is_empty()).then_some(path)
}

fn pick_folder_dialog() -> Option<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    let script = "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.FolderBrowserDialog; if ($d.ShowDialog() -eq 'OK') { $d.SelectedPath }";
    let out = std::process::Command::new("powershell")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["-NoProfile", "-STA", "-Command", script])
        .output()
        .ok()?;
    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!path.is_empty()).then_some(path)
}

fn run_probe(
    hw: &rc_client_core::platform::DeviceHardwareInfo,
    primary_display: Option<rc_types::Resolution>,
) {
    let h264_enc = probe_mft_available(Codec::H264, true);
    let h264_dec = probe_mft_available(Codec::H264, false);
    let hevc_enc = probe_mft_available(Codec::Hevc, true);
    let hevc_dec = probe_mft_available(Codec::Hevc, false);
    let d3d11_ok =
        rc_client_core::platform::create_hardware_renderer(320, 240, Instant::now(), None).is_ok();
    let wasapi_cap_ok = rc_audio::create_system_audio_capture().is_ok();
    let clipboard_ok = rc_session::create_system_clipboard().is_ok();

    println!("RabbitControl Windows Probe OK");
    println!("CPU: {}", hw.cpu_model);
    println!("Memory: {} MB", hw.total_memory_mb);
    println!("OS: {}", hw.os_version);
    if let Some(res) = primary_display {
        println!("Primary Display: {}x{}", res.width, res.height);
    }
    println!("D3D11 Headless Renderer: {d3d11_ok}");
    println!("MF H.264 Encoder/Decoder: {h264_enc}/{h264_dec}");
    println!("MF HEVC Encoder/Decoder: {hevc_enc}/{hevc_dec}");
    println!("WASAPI Loopback Capture: {wasapi_cap_ok}");
    println!("Win32 Clipboard: {clipboard_ok}");
}

fn run_window_loop(
    hw: &rc_client_core::platform::DeviceHardwareInfo,
    primary_display: Option<rc_types::Resolution>,
) -> windows::core::Result<()> {
    unsafe { RoInitialize(RO_INIT_SINGLETHREADED)? };

    let result = (|| -> windows::core::Result<()> {
        let hinstance = unsafe { GetModuleHandleW(None)? };
        let class_name: PCWSTR = w!("RabbitControlFluentWindow");
        let app_icon: HICON =
            unsafe { LoadIconW(hinstance, PCWSTR(1 as *const u16)) }.unwrap_or_default();

        // Brushes match Light (#F2F5FA) and Dark (#0E131A) input_bg surfaces.
        let bg_brush = unsafe { CreateSolidBrush(COLORREF(0x00F9F6F4)) };
        let edit_bg_light = unsafe { CreateSolidBrush(COLORREF(0x00FAF5F2)) };
        let edit_bg_dark = unsafe { CreateSolidBrush(COLORREF(0x001A130E)) };
        let cursor_arrow = unsafe { LoadCursorW(None, IDC_ARROW)? };

        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance.into(),
            hIcon: app_icon,
            hCursor: cursor_arrow,
            hbrBackground: bg_brush,
            lpszClassName: class_name,
            ..Default::default()
        };
        if unsafe { RegisterClassW(&wc) } == 0 {
            return Err(windows::core::Error::from_win32());
        }

        // Register independent Remote Session window class.
        let session_bg = unsafe { CreateSolidBrush(COLORREF(0x000C0806)) };
        let session_wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(session_wndproc),
            hInstance: hinstance.into(),
            hIcon: app_icon,
            hCursor: cursor_arrow,
            hbrBackground: session_bg,
            lpszClassName: SESSION_CLASS_NAME,
            ..Default::default()
        };
        if unsafe { RegisterClassW(&session_wc) } == 0 {
            return Err(windows::core::Error::from_win32());
        }

        // Register independent Standalone Tools window class.
        let tool_wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(tool_wndproc),
            hInstance: hinstance.into(),
            hIcon: app_icon,
            hCursor: cursor_arrow,
            hbrBackground: HBRUSH::default(),
            lpszClassName: TOOL_CLASS_NAME,
            ..Default::default()
        };
        if unsafe { RegisterClassW(&tool_wc) } == 0 {
            return Err(windows::core::Error::from_win32());
        }

        let sec_wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(security_popup_wndproc),
            hInstance: hinstance.into(),
            hIcon: app_icon,
            hCursor: cursor_arrow,
            hbrBackground: HBRUSH::default(),
            lpszClassName: SECURITY_POPUP_CLASS_NAME,
            ..Default::default()
        };
        if unsafe { RegisterClassW(&sec_wc) } == 0 {
            return Err(windows::core::Error::from_win32());
        }

        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class_name,
                w!("RabbitControl"),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                1140,
                740,
                None,
                None,
                hinstance,
                Some(ptr::null()),
            )?
        };

        let round = DWMWCP_ROUND;
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&raw const round).cast(),
                std::mem::size_of_val(&round) as u32,
            );
        }

        let backend = Arc::new(ClientBackend::new());
        let saved_cfg = backend.load_saved_config();
        let initial_host = saved_cfg.server_host.clone();
        let initial_step = if saved_cfg.is_configured() {
            GateStep::Auth
        } else {
            GateStep::Server
        };

        let edit_server = create_native_edit(hwnd, hinstance, &initial_host, false)?;
        let edit_user = create_native_edit(hwnd, hinstance, "", false)?;
        let edit_pass = create_native_edit(hwnd, hinstance, "", true)?;
        let edit_old_pass = create_native_edit(hwnd, hinstance, "", true)?;
        let edit_new_pass = create_native_edit(hwnd, hinstance, "", true)?;
        let edit_confirm_pass = create_native_edit(hwnd, hinstance, "", true)?;
        let edit_search = create_native_edit(hwnd, hinstance, "", false)?;
        let edit_target_code = create_native_edit(hwnd, hinstance, "", false)?;
        let edit_target_pass = create_native_edit(hwnd, hinstance, "", true)?;
        let edit_lock_pin = create_native_edit(hwnd, hinstance, "", true)?;
        let edit_rename_device = create_native_edit(hwnd, hinstance, "", false)?;
        let edit_host_pass = create_native_edit(hwnd, hinstance, "", true)?;
        let edit_proxy_url = create_native_edit(hwnd, hinstance, "", false)?;

        set_edit_cue(edit_server, "例如: https://rc.example.com");
        set_edit_cue(edit_user, "name@example.com");
        set_edit_cue(edit_pass, "请输入密码");
        set_edit_cue(edit_old_pass, "请输入当前密码");
        set_edit_cue(edit_new_pass, "至少 8 位新密码");
        set_edit_cue(edit_confirm_pass, "请再次输入新密码");
        set_edit_cue(edit_search, "搜索设备...");
        set_edit_cue(edit_target_code, "伙伴 9 位识别码");
        set_edit_cue(edit_target_pass, "密码 (可选)");
        set_edit_cue(edit_lock_pin, "至少 4 位字符");
        set_edit_cue(edit_rename_device, "输入新设备名称");
        set_edit_cue(edit_host_pass, "被控访问密码");
        set_edit_cue(edit_proxy_url, "socks5://127.0.0.1:7890");

        let ui = FluentD2DRenderer::new()?;
        let display_res = primary_display
            .map(|r| format!("{}x{}", r.width, r.height))
            .unwrap_or_else(|| "未知".to_string());
        let hevc_ok =
            probe_mft_available(Codec::Hevc, true) && probe_mft_available(Codec::Hevc, false);

        let mut shell = ClientShellState::default();
        shell.server = saved_cfg.clone();
        if !shell.prefs.proxy_url.trim().is_empty() {
            set_ctrl_text(edit_proxy_url, &shell.prefs.proxy_url);
        }
        let mut initial_step = initial_step;
        let mut password_change_forced = false;
        if saved_cfg.is_configured() {
            if let Some(sess) = backend
                .ensure_auth_manager(&saved_cfg)
                .and_then(|m| m.current_session())
            {
                if sess.must_change_password {
                    shell.account_email = sess.email.clone();
                    shell.status_message = "首次登录需修改初始密码".to_string();
                    initial_step = GateStep::ChangePassword;
                    password_change_forced = true;
                } else {
                    shell.enter_workspace(saved_cfg.clone(), &sess.email);
                    shell.status_message = "正在恢复登录会话...".to_string();
                }
            }
        }

        let mut state = Box::new(AppWindowState {
            backend,
            shell,
            ui,
            gate_step: initial_step,
            auth_tab: AuthTab::Login,
            show_password: false,
            password_change_forced,
            busy: false,
            tab: NavTab::Devices,
            error_msg: String::new(),
            hovered: None,
            pressed: None,
            signal_online: false,
            scroll_devices: 0.0,
            scroll_settings: 0.0,
            cpu_info: hw.cpu_model.clone(),
            mem_mb: hw.total_memory_mb,
            display_res,
            hevc_ok,
            edit_bg_light,
            edit_bg_dark,
            edit_font: HFONT::default(),
            edit_font_dpi: 0,
            edit_server,
            edit_user,
            edit_pass,
            edit_old_pass,
            edit_new_pass,
            edit_confirm_pass,
            edit_search,
            edit_target_code,
            edit_target_pass,
            edit_lock_pin,
            edit_rename_device,
            edit_host_pass,
            edit_proxy_url,
            edit_cache: [None; 13],
            active_controllers: Vec::new(),
            pending_approval: None,
            renaming_device_id: None,
            lan_peers: Vec::new(),
            host_password: None,
            tool_windows: std::collections::HashMap::new(),
            session_windows: Vec::new(),
            force_exit: false,
        });
        state.apply_theme_to_window(hwnd);
        state.backend.try_restore_session(hwnd, &saved_cfg);
        install_tray_icon(hwnd, app_icon);

        let state_ptr = Box::into_raw(state);
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
        }
        center_window_on_work_area(hwnd);
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }

        let mut msg = MSG::default();
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
            let mut handled = false;
            if msg.message == WM_KEYDOWN {
                let focus = unsafe { GetFocus() };
                if focus != hwnd && !focus.0.is_null() {
                    if msg.wParam.0 == 0x0D {
                        let st_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) }
                            as *mut AppWindowState;
                        if !st_ptr.is_null() {
                            let st = unsafe { &mut *st_ptr };
                            let hit = if focus == st.edit_server {
                                Some(HitRegion::BtnConfirmServer)
                            } else if focus == st.edit_user || focus == st.edit_pass {
                                Some(HitRegion::BtnLogin)
                            } else if focus == st.edit_old_pass
                                || focus == st.edit_new_pass
                                || focus == st.edit_confirm_pass
                            {
                                Some(HitRegion::BtnSubmitChangePassword)
                            } else if focus == st.edit_target_code || focus == st.edit_target_pass
                            {
                                if st.shell.view == AppViewState::Login
                                    && st.gate_step == GateStep::DirectConnect
                                {
                                    Some(HitRegion::BtnDirectConnect)
                                } else {
                                    Some(HitRegion::BtnConnect)
                                }
                            } else if focus == st.edit_lock_pin {
                                if st.shell.is_locked {
                                    Some(HitRegion::BtnUnlock)
                                } else {
                                    Some(HitRegion::BtnSetLockPin)
                                }
                            } else if focus == st.edit_rename_device {
                                Some(HitRegion::BtnSaveRename)
                            } else if focus == st.edit_host_pass {
                                Some(HitRegion::BtnSaveHostPass)
                            } else if focus == st.edit_proxy_url {
                                Some(HitRegion::BtnSaveProxy)
                            } else {
                                None
                            };
                            if let Some(h) = hit {
                                st.trigger_region(hwnd, h);
                                handled = true;
                            } else if let Ok(parent) = unsafe { GetParent(focus) } {
                                if !parent.0.is_null() && parent != hwnd {
                                    unsafe {
                                        let _ = PostMessageW(
                                            parent,
                                            WM_APP_TOOL_ENTER,
                                            WPARAM(focus.0 as usize),
                                            LPARAM(0),
                                        );
                                    }
                                    handled = true;
                                }
                            }
                        }
                    } else if unsafe { IsDialogMessageW(hwnd, &msg) }.as_bool() {
                        handled = true;
                    }
                }
            }
            if !handled {
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        Ok(())
    })();

    unsafe { RoUninitialize() };
    result
}

fn create_native_edit(
    parent: HWND,
    hinstance: windows::Win32::Foundation::HMODULE,
    initial: &str,
    password: bool,
) -> windows::core::Result<HWND> {
    let wide: Vec<u16> = initial.encode_utf16().chain(std::iter::once(0)).collect();
    let mut style = WS_CHILD | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32);
    if password {
        style |= WINDOW_STYLE(ES_PASSWORD as u32);
    }
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("EDIT"),
            PCWSTR(wide.as_ptr()),
            style,
            0,
            0,
            200,
            24,
            parent,
            HMENU(ptr::null_mut()),
            hinstance,
            None,
        )
    }
}

fn place_edit(hwnd: HWND, slot: Option<EditSlot>, scale: f32, cache: &mut Option<CachedRect>) {
    let next = match slot {
        Some(s) => CachedRect {
            visible: true,
            x: (s.x as f32 * scale).round() as i32,
            y: (s.y as f32 * scale).round() as i32,
            w: (s.w as f32 * scale).round() as i32,
            h: (s.h as f32 * scale).round() as i32,
        },
        None => CachedRect {
            visible: false,
            x: 0,
            y: 0,
            w: 0,
            h: 0,
        },
    };
    if *cache == Some(next) {
        return;
    }
    let prev = *cache;
    let prev_vis = prev.map(|c| c.visible);
    *cache = Some(next);
    if let Some(old) = prev {
        if old.visible {
            if let Ok(parent) = unsafe { GetParent(hwnd) } {
                if !parent.0.is_null() {
                    let old_rc = RECT {
                        left: old.x - 2,
                        top: old.y - 2,
                        right: old.x + old.w + 2,
                        bottom: old.y + old.h + 2,
                    };
                    unsafe {
                        let _ = InvalidateRect(parent, Some(&old_rc), false);
                    }
                }
            }
        }
    }
    if next.visible {
        unsafe {
            let _ = MoveWindow(hwnd, next.x, next.y, next.w, next.h, true);
            if prev_vis != Some(true) {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
            let _ = InvalidateRect(hwnd, None, true);
        }
    } else if prev_vis != Some(false) {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

fn set_edit_cue(hwnd: HWND, cue: &str) {
    let wide: Vec<u16> = cue.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = SendMessageW(hwnd, EM_SETCUEBANNER, WPARAM(1), LPARAM(wide.as_ptr() as isize));
    }
}

fn get_ctrl_text(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..len])
}

fn set_ctrl_text(hwnd: HWND, text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
    }
}

fn invalidate(hwnd: HWND) {
    unsafe {
        let _ = InvalidateRect(hwnd, None, false);
    }
}

/// Main Console Window Procedure.
extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_NCCALCSIZE => {
            if wparam.0 != 0 {
                // Remove standard Windows title bar while keeping native resize/Aero Snap.
                if unsafe { IsZoomed(hwnd) }.as_bool() && lparam.0 != 0 {
                    let params = unsafe { &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS) };
                    let pad = unsafe {
                        GetSystemMetrics(SM_CXFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER)
                    };
                    let pady = unsafe {
                        GetSystemMetrics(SM_CYFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER)
                    };
                    params.rgrc[0].left += pad;
                    params.rgrc[0].right -= pad;
                    params.rgrc[0].top += pady;
                    params.rgrc[0].bottom -= pady;
                }
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_NCHITTEST => {
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let mut rc = RECT::default();
            unsafe {
                let _ = ScreenToClient(hwnd, &mut pt);
                let _ = GetClientRect(hwnd, &mut rc);
            }
            let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;
            let scale = dpi / 96.0;
            let zoomed = unsafe { IsZoomed(hwnd) }.as_bool();
            if !zoomed {
                let b = (6.0 * scale).round() as i32;
                let left = pt.x < rc.left + b;
                let right = pt.x >= rc.right - b;
                let top = pt.y < rc.top + b;
                let bottom = pt.y >= rc.bottom - b;
                if top && left {
                    return LRESULT(HTTOPLEFT as isize);
                }
                if top && right {
                    return LRESULT(HTTOPRIGHT as isize);
                }
                if bottom && left {
                    return LRESULT(HTBOTTOMLEFT as isize);
                }
                if bottom && right {
                    return LRESULT(HTBOTTOMRIGHT as isize);
                }
                if left {
                    return LRESULT(HTLEFT as isize);
                }
                if right {
                    return LRESULT(HTRIGHT as isize);
                }
                if top {
                    return LRESULT(HTTOP as isize);
                }
                if bottom {
                    return LRESULT(HTBOTTOM as isize);
                }
            }
            let title_h = (58.0 * scale).round() as i32;
            if pt.y >= 0 && pt.y < title_h {
                let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut AppWindowState;
                if !ptr.is_null() {
                    let state = unsafe { &*ptr };
                    if state.ui.hit_test(pt.x as f32, pt.y as f32).is_none() {
                        return LRESULT(HTCAPTION as isize);
                    }
                }
            }
            LRESULT(HTCLIENT as isize)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_CTLCOLOREDIT => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut AppWindowState;
            if !ptr.is_null() {
                unsafe {
                    let state = &*ptr;
                    let hdc = HDC(wparam.0 as *mut c_void);
                    if state.shell.prefs.theme == ThemeMode::Dark {
                        let _ = SetTextColor(hdc, COLORREF(0x00F6F4F3));
                        let _ = SetBkColor(hdc, COLORREF(0x001A130E));
                        return LRESULT(state.edit_bg_dark.0 as isize);
                    } else {
                        let _ = SetTextColor(hdc, COLORREF(0x00271811));
                        let _ = SetBkColor(hdc, COLORREF(0x00FAF5F2));
                        return LRESULT(state.edit_bg_light.0 as isize);
                    }
                }
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            let ctrl_hwnd = HWND(lparam.0 as *mut c_void);
            if code == EN_SETFOCUS || code == EN_KILLFOCUS {
                invalidate(hwnd);
            } else if code == EN_CHANGE {
                let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut AppWindowState;
                if !ptr.is_null() {
                    let state = unsafe { &mut *ptr };
                    if ctrl_hwnd == state.edit_search {
                        state.shell.search_query = get_ctrl_text(state.edit_search);
                        state.scroll_devices = 0.0;
                        invalidate(hwnd);
                    }
                }
            }
            LRESULT(0)
        }
        WM_APP_BACKEND_EVENT => {
            let ev_ptr = lparam.0 as *mut BackendEvent;
            if !ev_ptr.is_null() {
                let ev = unsafe { Box::from_raw(ev_ptr) };
                let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut AppWindowState;
                if !ptr.is_null() {
                    unsafe { (*ptr).handle_backend_event(hwnd, *ev) };
                }
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let suggested = lparam.0 as *const RECT;
            if !suggested.is_null() {
                unsafe {
                    let suggested = &*suggested;
                    let _ = MoveWindow(
                        hwnd,
                        suggested.left,
                        suggested.top,
                        suggested.right - suggested.left,
                        suggested.bottom - suggested.top,
                        true,
                    );
                }
            }
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            unsafe {
                let _ = BeginPaint(hwnd, &mut ps);
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppWindowState;
                if !ptr.is_null() {
                    (*ptr).render_ui(hwnd);
                }
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_SIZE => {
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16;
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut AppWindowState;
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                let new_hover = state.ui.hit_test(f32::from(x), f32::from(y));
                if new_hover != state.hovered {
                    state.hovered = new_hover;
                    invalidate(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;
            let scale = dpi / 96.0;
            if lparam.0 != 0 {
                let mmi = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
                mmi.ptMinTrackSize.x = (880.0 * scale).round() as i32;
                mmi.ptMinTrackSize.y = (580.0 * scale).round() as i32;
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u32 == HTCLIENT {
                let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut AppWindowState;
                if !ptr.is_null() {
                    let state = unsafe { &*ptr };
                    if state.hovered.is_some() {
                        if let Ok(hand) = unsafe { LoadCursorW(None, IDC_HAND) } {
                            unsafe {
                                let _ = SetCursor(hand);
                            }
                            return LRESULT(1);
                        }
                    }
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16;
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut AppWindowState;
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                let hit = state.ui.hit_test(f32::from(x), f32::from(y));
                if state.pressed != hit {
                    state.pressed = hit;
                    invalidate(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16;
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut AppWindowState;
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                if let Some(p) = state.pressed.take() {
                    if state.ui.hit_test(f32::from(x), f32::from(y)) == Some(p) {
                        state.trigger_region(hwnd, p);
                    } else {
                        invalidate(hwnd);
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) / 120;
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut AppWindowState;
            if !ptr.is_null() && delta != 0 {
                let state = unsafe { &mut *ptr };
                let step = -f32::from(delta) * 44.0;
                let max_s = state.ui.max_scroll.max(0.0);
                match state.tab {
                    NavTab::Devices => {
                        let next = (state.scroll_devices + step).clamp(0.0, max_s);
                        if (next - state.scroll_devices).abs() > 0.5 {
                            state.scroll_devices = next;
                            invalidate(hwnd);
                        }
                    }
                    NavTab::Settings => {
                        let next = (state.scroll_settings + step).clamp(0.0, max_s);
                        if (next - state.scroll_settings).abs() > 0.5 {
                            state.scroll_settings = next;
                            invalidate(hwnd);
                        }
                    }
                    NavTab::Connect => {}
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u32;
            if vk == 0x1B {
                let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut AppWindowState;
                if !ptr.is_null() {
                    let state = unsafe { &mut *ptr };
                    if state.shell.selected_device_id.is_some() {
                        state.shell.selected_device_id = None;
                        invalidate(hwnd);
                    }
                }
            }
            LRESULT(0)
        }
        WM_CHAR => LRESULT(0),
        WM_APP_TRAY_ICON => {
            let ev = lparam.0 as u32;
            if ev == WM_LBUTTONUP || ev == 0x0203 {
                // Restore and foreground main window on tray click/double-click
                unsafe {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                    let _ = SetForegroundWindow(hwnd);
                }
            } else if ev == WM_RBUTTONUP {
                let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut AppWindowState;
                if !ptr.is_null() {
                    let state = unsafe { &mut *ptr };
                    let host_on = state.shell.host_allow_remote;
                    unsafe {
                        if let Ok(menu) = CreatePopupMenu() {
                            let host_lbl = if host_on {
                                "允许被控 (已开启)"
                            } else {
                                "允许被控 (已关闭)"
                            };
                            append_menu_items(
                                menu,
                                &[
                                    (1, "打开主界面".to_string(), false),
                                    (0, String::new(), false),
                                    (2, host_lbl.to_string(), host_on),
                                    (0, String::new(), false),
                                    (3, "退出程序".to_string(), false),
                                ],
                            );
                            let mut pt = POINT::default();
                            let _ = GetCursorPos(&mut pt);
                            let _ = SetForegroundWindow(hwnd);
                            let cmd = TrackPopupMenu(
                                menu,
                                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                                pt.x,
                                pt.y,
                                0,
                                hwnd,
                                None,
                            );
                            let _ = DestroyMenu(menu);
                            match cmd.0 as u32 {
                                1 => {
                                    let _ = ShowWindow(hwnd, SW_RESTORE);
                                    let _ = SetForegroundWindow(hwnd);
                                }
                                2 => {
                                    state.trigger_region(hwnd, HitRegion::ToggleHostAllow);
                                    invalidate(hwnd);
                                }
                                3 => {
                                    state.force_exit = true;
                                    let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut AppWindowState;
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                if !state.force_exit {
                    unsafe {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                    return LRESULT(0);
                }
            }
            remove_tray_icon(hwnd);
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            remove_tray_icon(hwnd);
            let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut AppWindowState;
            if !ptr.is_null() {
                unsafe {
                    let state = Box::from_raw(ptr);
                    state.backend.disconnect_all();
                    if !state.edit_font.is_invalid() {
                        let _ = DeleteObject(HGDIOBJ(state.edit_font.0));
                    }
                    if !state.edit_bg_light.is_invalid() {
                        let _ = DeleteObject(HGDIOBJ(state.edit_bg_light.0));
                    }
                    if !state.edit_bg_dark.is_invalid() {
                        let _ = DeleteObject(HGDIOBJ(state.edit_bg_dark.0));
                    }
                    drop(state);
                }
            }
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Independent Remote Session Window Procedure (multi-instance).
extern "system" fn session_wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_NCCALCSIZE => {
            if wparam.0 != 0 {
                if unsafe { IsZoomed(hwnd) }.as_bool() && lparam.0 != 0 {
                    let params = unsafe { &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS) };
                    let pad = unsafe {
                        GetSystemMetrics(SM_CXFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER)
                    };
                    let pady = unsafe {
                        GetSystemMetrics(SM_CYFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER)
                    };
                    params.rgrc[0].left += pad;
                    params.rgrc[0].right -= pad;
                    params.rgrc[0].top += pady;
                    params.rgrc[0].bottom -= pady;
                }
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_NCHITTEST => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SessionWindowState;
            let (is_fs, has_hit) = if !ptr.is_null() {
                let state = unsafe { &*ptr };
                let mut pt = POINT {
                    x: (lparam.0 & 0xFFFF) as i16 as i32,
                    y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                };
                unsafe {
                    let _ = ScreenToClient(hwnd, &mut pt);
                }
                (state.fullscreen, state.ui.hit_test(pt.x as f32, pt.y as f32).is_some())
            } else {
                (false, false)
            };
            if is_fs {
                return LRESULT(HTCLIENT as isize);
            }
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let mut rc = RECT::default();
            unsafe {
                let _ = ScreenToClient(hwnd, &mut pt);
                let _ = GetClientRect(hwnd, &mut rc);
            }
            let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;
            let scale = dpi / 96.0;
            if !unsafe { IsZoomed(hwnd) }.as_bool() {
                let b = (6.0 * scale).round() as i32;
                let left = pt.x < rc.left + b;
                let right = pt.x >= rc.right - b;
                let top = pt.y < rc.top + b;
                let bottom = pt.y >= rc.bottom - b;
                if top && left {
                    return LRESULT(HTTOPLEFT as isize);
                }
                if top && right {
                    return LRESULT(HTTOPRIGHT as isize);
                }
                if bottom && left {
                    return LRESULT(HTBOTTOMLEFT as isize);
                }
                if bottom && right {
                    return LRESULT(HTBOTTOMRIGHT as isize);
                }
                if left {
                    return LRESULT(HTLEFT as isize);
                }
                if right {
                    return LRESULT(HTRIGHT as isize);
                }
                if top {
                    return LRESULT(HTTOP as isize);
                }
                if bottom {
                    return LRESULT(HTBOTTOM as isize);
                }
            }
            let bar_h = (44.0 * scale).round() as i32;
            if pt.y >= 0 && pt.y < bar_h && !has_hit {
                return LRESULT(HTCAPTION as isize);
            }
            LRESULT(HTCLIENT as isize)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_TIMER => {
            if wparam.0 == TIMER_HUD_ID {
                let ptr =
                    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SessionWindowState;
                if !ptr.is_null() {
                    unsafe { (*ptr).poll_hud(hwnd) };
                }
            }
            LRESULT(0)
        }
        WM_APP_BACKEND_EVENT => {
            let ev_ptr = lparam.0 as *mut BackendEvent;
            if !ev_ptr.is_null() {
                let ev = unsafe { Box::from_raw(ev_ptr) };
                let ptr =
                    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SessionWindowState;
                if !ptr.is_null() {
                    let state = unsafe { &mut *ptr };
                    match *ev {
                        BackendEvent::SessionConnected {
                            session_id,
                            target_id,
                        } if session_id == state.session_id => {
                            state.status = format!("信令已就绪 ({target_id})，等待首帧...");
                            invalidate(hwnd);
                        }
                        BackendEvent::SessionFailed { session_id, error }
                            if session_id == state.session_id =>
                        {
                            state.status = format!("连接失败: {error}");
                            state.remote_video_size = None;
                            unsafe {
                                let _ = ShowWindow(state.viewport_hwnd, SW_HIDE);
                            }
                            invalidate(hwnd);
                        }
                        _ => {}
                    }
                }
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            unsafe {
                let _ = BeginPaint(hwnd, &mut ps);
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SessionWindowState;
                if !ptr.is_null() {
                    (*ptr).render(hwnd);
                }
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_SIZE => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SessionWindowState;
            if !ptr.is_null() {
                unsafe {
                    (*ptr).sync_viewport(hwnd);
                }
                invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;
            let scale = dpi / 96.0;
            if lparam.0 != 0 {
                let mmi = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
                mmi.ptMinTrackSize.x = (640.0 * scale).round() as i32;
                mmi.ptMinTrackSize.y = (420.0 * scale).round() as i32;
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u32 == HTCLIENT {
                let ptr =
                    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SessionWindowState;
                if !ptr.is_null() {
                    let state = unsafe { &*ptr };
                    if state.hovered.is_some() {
                        if let Ok(hand) = unsafe { LoadCursorW(None, IDC_HAND) } {
                            unsafe {
                                let _ = SetCursor(hand);
                            }
                            return LRESULT(1);
                        }
                    }
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16;
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SessionWindowState;
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                if state.fullscreen {
                    let scale = state.ui.last_dpi / 96.0;
                    let y_dp = f32::from(y) / scale.max(1.0);
                    let want_expand = if state.fullscreen_bar_expanded {
                        y_dp <= 52.0
                    } else {
                        y_dp <= 12.0
                    };
                    if want_expand != state.fullscreen_bar_expanded {
                        state.fullscreen_bar_expanded = want_expand;
                        state.sync_viewport(hwnd);
                        invalidate(hwnd);
                    }
                }
                state.try_forward_mouse_move(i32::from(x), i32::from(y));
                let new_hover = state.ui.hit_test(f32::from(x), f32::from(y));
                if new_hover != state.hovered {
                    state.hovered = new_hover;
                    invalidate(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16;
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SessionWindowState;
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                if !state.try_forward_mouse_button(i32::from(x), i32::from(y), MouseButton::Left, true) {
                    let hit = state.ui.hit_test(f32::from(x), f32::from(y));
                    if state.pressed != hit {
                        state.pressed = hit;
                        invalidate(hwnd);
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16;
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SessionWindowState;
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                if !state.try_forward_mouse_button(i32::from(x), i32::from(y), MouseButton::Left, false) {
                    if let Some(p) = state.pressed.take() {
                        if state.ui.hit_test(f32::from(x), f32::from(y)) == Some(p) {
                            state.trigger_region(hwnd, p);
                        } else {
                            invalidate(hwnd);
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONDOWN | WM_RBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16;
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SessionWindowState;
            if !ptr.is_null() {
                unsafe {
                    (*ptr).try_forward_mouse_button(
                        i32::from(x),
                        i32::from(y),
                        MouseButton::Right,
                        msg == WM_RBUTTONDOWN,
                    );
                }
            }
            LRESULT(0)
        }
        WM_MBUTTONDOWN | WM_MBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16;
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SessionWindowState;
            if !ptr.is_null() {
                unsafe {
                    (*ptr).try_forward_mouse_button(
                        i32::from(x),
                        i32::from(y),
                        MouseButton::Middle,
                        msg == WM_MBUTTONDOWN,
                    );
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) / 120;
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SessionWindowState;
            if !ptr.is_null() && delta != 0 {
                let state = unsafe { &*ptr };
                if !state.watch_only {
                    state.backend.send_input(
                        state.session_id,
                        InputEvent::MouseWheel {
                            delta,
                            horizontal: false,
                        },
                    );
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP => {
            let vk = wparam.0 as u32;
            let pressed = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            let scancode = ((lparam.0 >> 16) & 0xFF) as u16;
            let extended = ((lparam.0 >> 24) & 1) != 0;
            let wire_scan = if extended { 0xE000 | scancode } else { scancode };
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SessionWindowState;
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                if pressed && vk == 0x1B && state.fullscreen {
                    state.set_fullscreen(hwnd, false);
                    return LRESULT(0);
                }
                if pressed && vk == 0x7A {
                    let next = !state.fullscreen;
                    state.set_fullscreen(hwnd, next);
                    return LRESULT(0);
                }
                if pressed && (vk == VK_RIGHT.0 as u32 || vk == VK_LEFT.0 as u32) && !state.watch_only {
                    let ctrl = (unsafe { GetKeyState(VK_CONTROL.0 as i32) } as u16 & 0x8000) != 0;
                    let alt = (unsafe { GetKeyState(VK_LMENU.0 as i32) } as u16 & 0x8000) != 0
                        || (unsafe { GetKeyState(VK_RMENU.0 as i32) } as u16 & 0x8000) != 0;
                    let shift = (unsafe { GetKeyState(VK_SHIFT.0 as i32) } as u16 & 0x8000) != 0;
                    if ctrl && alt && !shift {
                        if state.displays.len() > 1 {
                            let cur = state
                                .displays
                                .iter()
                                .position(|d| d.id == state.active_display_id)
                                .unwrap_or(0);
                            let next_idx = if vk == VK_RIGHT.0 as u32 {
                                (cur + 1) % state.displays.len()
                            } else {
                                (cur + state.displays.len() - 1) % state.displays.len()
                            };
                            let next_id = state.displays[next_idx].id;
                            state.active_display_id = next_id;
                            state.backend.send_session_display_ctrl(
                                state.session_id,
                                rc_client_core::display_ctrl::DisplayControlMsg::SwitchDisplay {
                                    display_id: next_id,
                                },
                            );
                            invalidate(hwnd);
                        } else if vk == VK_RIGHT.0 as u32 {
                            state.backend.send_session_display_ctrl(
                                state.session_id,
                                rc_client_core::display_ctrl::DisplayControlMsg::CreateVirtualDisplay {
                                    width: 1920,
                                    height: 1080,
                                    hidpi: false,
                                },
                            );
                        }
                        return LRESULT(0);
                    }
                }
                if !state.watch_only && wire_scan != 0 {
                    let modifiers = current_modifier_bits();
                    state.backend.send_input(
                        state.session_id,
                        InputEvent::Key {
                            scancode: wire_scan,
                            pressed,
                            modifiers,
                        },
                    );
                }
            }
            LRESULT(0)
        }
        WM_CREATE => {
            install_session_key_hook();
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_SETFOCUS => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SessionWindowState;
            if !ptr.is_null() && unsafe { !(*ptr).watch_only } {
                ACTIVE_SESSION_HWND.store(hwnd.0 as isize, std::sync::atomic::Ordering::SeqCst);
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SessionWindowState;
            let active = ((wparam.0 & 0xFFFF) as u32) != WA_INACTIVE;
            if active {
                if !ptr.is_null() && unsafe { !(*ptr).watch_only } {
                    ACTIVE_SESSION_HWND.store(hwnd.0 as isize, std::sync::atomic::Ordering::SeqCst);
                }
            } else {
                release_session_win_keys(hwnd, ptr);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_KILLFOCUS => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SessionWindowState;
            release_session_win_keys(hwnd, ptr);
            LRESULT(0)
        }
        WM_APP_TOOLS_DRAWER_CLOSED => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SessionWindowState;
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                state.tools_drawer_open = false;
                unsafe {
                    let _ = SetFocus(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_APP_LL_KEY => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SessionWindowState;
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                let wire_scan = wparam.0 as u16;
                let pressed = lparam.0 != 0;
                if !state.watch_only && wire_scan != 0 {
                    state.backend.send_input(
                        state.session_id,
                        InputEvent::Key {
                            scancode: wire_scan,
                            pressed,
                            modifiers: current_modifier_bits(),
                        },
                    );
                }
            }
            LRESULT(0)
        }
        WM_CHAR | WM_SYSCHAR => LRESULT(0),
        WM_DESTROY => {
            unsafe {
                let _ = KillTimer(hwnd, TIMER_HUD_ID);
            }
            let ptr =
                unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut SessionWindowState;
            release_session_win_keys(hwnd, ptr);
            uninstall_session_key_hook();
            if !ptr.is_null() {
                unsafe {
                    let state = Box::from_raw(ptr);
                    state.backend.disconnect_session_with_lock(
                        state.session_id,
                        state.auto_lock_on_disconnect && !state.watch_only,
                    );
                    drop(state);
                }
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

impl AppWindowState {
    fn open_selected_device_tool(&mut self, tab: ToolTab) {
        let Some(sel_id) = self.shell.selected_device_id.clone() else {
            self.shell.status_message = "请先在设备列表中选择一台在线设备".to_string();
            return;
        };
        let Some(dev) = self
            .shell
            .devices
            .iter()
            .find(|d| d.device_id == sel_id)
            .cloned()
        else {
            self.shell.status_message = "未找到所选设备".to_string();
            return;
        };
        if !dev.online {
            self.shell.status_message = format!("{} 当前离线，无法建立工具通道", dev.name);
            return;
        }
        let sub = format!("{} · 正在连接...", format_device_id(&dev.device_id));
        self.open_tool_window_inner(
            ConnectTarget::Signaling(dev.device_id.clone()),
            None,
            dev.device_id,
            dev.name,
            sub,
            tab,
        );
    }

    fn open_direct_tool_window(
        &mut self,
        addr: std::net::SocketAddr,
        password: Option<String>,
        tab: ToolTab,
    ) {
        let key = addr.to_string();
        self.open_tool_window_inner(
            ConnectTarget::Direct(addr),
            password,
            key.clone(),
            key,
            "直连工具通道连接中...".to_string(),
            tab,
        );
    }

    fn open_tool_window_inner(
        &mut self,
        target: ConnectTarget,
        password: Option<String>,
        window_key: String,
        target_name: String,
        initial_status: String,
        tab: ToolTab,
    ) {
        // Reuse existing tool window for this device/address if still open.
        if let Some(&raw_hwnd) = self.tool_windows.get(&window_key) {
            let existing = HWND(raw_hwnd as *mut c_void);
            if unsafe { IsWindow(existing) }.as_bool() {
                let tab_code = match tab {
                    ToolTab::Files => 0usize,
                    ToolTab::Terminal => 1usize,
                    ToolTab::PortForward => 2usize,
                };
                unsafe {
                    let _ = PostMessageW(existing, WM_APP_TOOL_SWITCH_TAB, WPARAM(tab_code), LPARAM(0));
                    let _ = ShowWindow(existing, SW_RESTORE);
                    let _ = SetForegroundWindow(existing);
                }
                return;
            }
            self.tool_windows.remove(&window_key);
        }

        let session_id = self.backend.alloc_session_id();
        let direct_addr = match &target {
            ConnectTarget::Direct(a) => Some(*a),
            ConnectTarget::Signaling(_) => None,
        };
        let Some(tool_hwnd) = create_tool_hwnd(
            None,
            Arc::clone(&self.backend),
            session_id,
            true,
            false,
            window_key.clone(),
            direct_addr,
            password.clone(),
            self.shell.local_device_id.clone(),
            self.shell.strategy,
            self.shell.prefs.theme,
            target_name.clone(),
            initial_status,
            tab,
            self.shell.prefs.terminal_font_size,
        ) else {
            self.shell.status_message = "创建独立工具窗口失败".to_string();
            return;
        };

        self.tool_windows
            .insert(window_key, tool_hwnd.0 as isize);

        match target {
            ConnectTarget::Signaling(dev_id) => {
                self.backend.connect_tools_session(
                    tool_hwnd,
                    session_id,
                    dev_id,
                    password,
                    self.shell.strategy,
                    self.shell.local_device_id.clone(),
                );
            }
            ConnectTarget::Direct(addr) => {
                self.backend.connect_direct(
                    tool_hwnd,
                    session_id,
                    addr,
                    password,
                    None,
                    self.shell.local_device_id.clone(),
                    true,
                    false,
                );
            }
        }
        self.shell.status_message = format!("已在独立工具窗口打开: {target_name}");
    }
}

#[allow(clippy::too_many_arguments)]
fn create_tool_hwnd(
    parent_hwnd: Option<HWND>,
    backend: Arc<ClientBackend>,
    session_id: u64,
    owns_session: bool,
    drawer_mode: bool,
    device_id: String,
    direct_addr: Option<std::net::SocketAddr>,
    direct_password: Option<String>,
    self_device_id: String,
    strategy: session_shell::ConnectionStrategy,
    theme: ThemeMode,
    target_label: String,
    initial_status: String,
    active_tab: ToolTab,
    terminal_font_size: f32,
) -> Option<HWND> {
    let title_str = format!("RabbitControl 工具 — {target_label}");
    let title_wide: Vec<u16> = title_str.encode_utf16().chain(std::iter::once(0)).collect();
    let hinstance = unsafe { GetModuleHandleW(None) }.ok()?;
    let style = if drawer_mode {
        WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS
    } else {
        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN
    };
    let tool_hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            TOOL_CLASS_NAME,
            PCWSTR(title_wide.as_ptr()),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            if drawer_mode { 540 } else { 1040 },
            if drawer_mode { 620 } else { 700 },
            parent_hwnd.unwrap_or_default(),
            None,
            hinstance,
            Some(ptr::null()),
        )
    }
    .ok()?;

    if !drawer_mode {
        let round = DWMWCP_ROUND;
        let dark: i32 = if theme == ThemeMode::Dark { 1 } else { 0 };
        unsafe {
            let _ = DwmSetWindowAttribute(
                tool_hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&raw const round).cast(),
                std::mem::size_of_val(&round) as u32,
            );
            let _ = DwmSetWindowAttribute(
                tool_hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&raw const dark).cast(),
                std::mem::size_of_val(&dark) as u32,
            );
        }
    }

    let Ok(ui) = FluentD2DRenderer::new() else {
        unsafe {
            let _ = DestroyWindow(tool_hwnd);
        }
        return None;
    };
    let dpi = unsafe { GetDpiForWindow(tool_hwnd) }.max(96);
    let edit_font = create_tool_edit_font(dpi);
    let edit_bg_light = unsafe { CreateSolidBrush(COLORREF(0x00FAF5F2)) };
    let edit_bg_dark = unsafe { CreateSolidBrush(COLORREF(0x001A130E)) };
    let home_dir = default_home_dir().to_string_lossy().to_string();
    let (local_dir, local_entries) = list_local_dir(&home_dir).unwrap_or((home_dir, Vec::new()));
    let display_local = local_dir.strip_prefix(r"\\?\").unwrap_or(&local_dir);

    let edit_local_path =
        create_native_edit(tool_hwnd, hinstance, display_local, false).unwrap_or_default();
    let edit_remote_path =
        create_native_edit(tool_hwnd, hinstance, "", false).unwrap_or_default();
    let edit_port_name = create_native_edit(tool_hwnd, hinstance, "", false).unwrap_or_default();
    let edit_port_local = create_native_edit(tool_hwnd, hinstance, "", false).unwrap_or_default();
    let edit_port_target_addr =
        create_native_edit(tool_hwnd, hinstance, "127.0.0.1", false).unwrap_or_default();
    let edit_port_target_port =
        create_native_edit(tool_hwnd, hinstance, "", false).unwrap_or_default();
    let edit_term_unlock =
        create_native_edit(tool_hwnd, hinstance, "", true).unwrap_or_default();
    for h in [
        edit_local_path,
        edit_remote_path,
        edit_port_name,
        edit_port_local,
        edit_port_target_addr,
        edit_port_target_port,
        edit_term_unlock,
    ] {
        unsafe {
            SendMessageW(h, WM_SETFONT, WPARAM(edit_font.0 as usize), LPARAM(0));
        }
    }
    set_edit_cue(edit_local_path, "输入本机路径后回车");
    set_edit_cue(edit_remote_path, "输入远端路径后回车");
    set_edit_cue(edit_port_name, "名称 (如 RDP)");
    set_edit_cue(edit_port_local, "本地端口");
    set_edit_cue(edit_port_target_addr, "远端地址");
    set_edit_cue(edit_port_target_port, "远端端口");
    set_edit_cue(edit_term_unlock, "输入远端系统登录密码");

    let state = Box::new(ToolWindowState {
        backend,
        session_id,
        owns_session,
        drawer_mode,
        device_id,
        direct_addr,
        direct_password,
        self_device_id,
        strategy,
        theme,
        target_label,
        active_tab,
        connected: false,
        can_reconnect: false,
        status_text: initial_status,
        ui,
        zones: Vec::new(),
        hovered: None,
        pressed: None,
        local_dir,
        local_entries,
        local_selected: None,
        local_scroll: 0,
        last_local_click: None,
        local_dropdown_open: false,
        remote_home_dir: String::new(),
        remote_dir: String::new(),
        remote_entries: Vec::new(),
        remote_selected: None,
        remote_scroll: 0,
        last_remote_click: None,
        remote_dropdown_open: false,
        transfers: Vec::new(),
        terminals: Vec::new(),
        active_term_idx: 0,
        terminal_font_size,
        terminal_locked: false,
        terminal_lock_user: String::new(),
        terminal_lock_error: String::new(),
        term_selecting: false,
        term_sel: None,
        hover_left_edge: false,
        resizing_left: false,
        resize_start_x: 0,
        resize_start_w_dp: 540.0,
        port_rules: Vec::new(),
        edit_bg_light,
        edit_bg_dark,
        edit_font,
        edit_font_dpi: dpi,
        edit_local_path,
        edit_remote_path,
        edit_port_name,
        edit_port_local,
        edit_port_target_addr,
        edit_port_target_port,
        edit_term_unlock,
        edit_slots: ToolsEditSlots::default(),
        edit_cache: [None; 7],
    });
    unsafe {
        SetWindowLongPtrW(tool_hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
        let _ = SetTimer(tool_hwnd, TIMER_HUD_ID, 33, None);
    }
    if !drawer_mode {
        let init_w = ((1040 * dpi) / 96).max(960) as i32;
        let init_h = ((700 * dpi) / 96).max(640) as i32;
        unsafe {
            let _ = SetWindowPos(
                tool_hwnd,
                HWND::default(),
                0,
                0,
                init_w,
                init_h,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
            );
            let _ = ShowWindow(tool_hwnd, SW_SHOW);
            let _ = InvalidateRect(tool_hwnd, None, false);
        }
    }
    Some(tool_hwnd)
}

fn append_menu_items(menu: HMENU, items: &[(u32, String, bool)]) {
    unsafe {
        for (id, label, checked) in items {
            if *id == 0 {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            } else {
                let wide: Vec<u16> = label.encode_utf16().chain(std::iter::once(0)).collect();
                let flags = MF_STRING | if *checked { MF_CHECKED } else { MF_UNCHECKED };
                let _ = AppendMenuW(menu, flags, *id as usize, PCWSTR(wide.as_ptr()));
            }
        }
    }
}

fn show_session_options_menu(
    hwnd: HWND,
    res_items: &[(u32, String, bool)],
    qual_items: &[(u32, &str, bool)],
    disp_items: &[(u32, String, bool)],
    audio_muted: bool,
    host_muted: bool,
    privacy_enabled: bool,
    always_on_top: bool,
) -> u32 {
    unsafe {
        let Ok(root) = CreatePopupMenu() else {
            return 0;
        };
        let Ok(res_sub) = CreatePopupMenu() else {
            let _ = DestroyMenu(root);
            return 0;
        };
        let Ok(qual_sub) = CreatePopupMenu() else {
            let _ = DestroyMenu(res_sub);
            let _ = DestroyMenu(root);
            return 0;
        };
        let Ok(disp_sub) = CreatePopupMenu() else {
            let _ = DestroyMenu(qual_sub);
            let _ = DestroyMenu(res_sub);
            let _ = DestroyMenu(root);
            return 0;
        };
        append_menu_items(res_sub, res_items);
        let qual_owned: Vec<(u32, String, bool)> = qual_items
            .iter()
            .map(|&(id, s, c)| (id, s.to_string(), c))
            .collect();
        append_menu_items(qual_sub, &qual_owned);
        if disp_items.is_empty() {
            append_menu_items(disp_sub, &[(307, "刷新显示器列表".to_string(), false)]);
        } else {
            append_menu_items(disp_sub, disp_items);
            append_menu_items(
                disp_sub,
                &[
                    (0, String::new(), false),
                    (490, "新建虚拟显示器 (1920×1080)".to_string(), false),
                    (307, "刷新显示器列表".to_string(), false),
                ],
            );
        }

        let res_title: Vec<u16> = "分辨率与帧率\0".encode_utf16().collect();
        let qual_title: Vec<u16> = "画质与码率\0".encode_utf16().collect();
        let disp_title: Vec<u16> = "显示器切换\0".encode_utf16().collect();
        let _ = AppendMenuW(root, MF_POPUP, res_sub.0 as usize, PCWSTR(res_title.as_ptr()));
        let _ = AppendMenuW(root, MF_POPUP, qual_sub.0 as usize, PCWSTR(qual_title.as_ptr()));
        let _ = AppendMenuW(root, MF_POPUP, disp_sub.0 as usize, PCWSTR(disp_title.as_ptr()));
        append_menu_items(
            root,
            &[
                (0, String::new(), false),
                (301, "静音远端声音".to_string(), audio_muted),
                (304, "静音被控端扬声器".to_string(), host_muted),
                (305, "隐私屏 (防窥遮罩)".to_string(), privacy_enabled),
                (306, "锁定远端屏幕".to_string(), false),
                (302, "窗口置顶".to_string(), always_on_top),
                (0, String::new(), false),
                (303, "刷新关键帧 (IDR)".to_string(), false),
            ],
        );

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            root,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            hwnd,
            None,
        );
        let _ = DestroyMenu(root);
        cmd.0 as u32
    }
}

fn create_tool_edit_font(dpi: u32) -> HFONT {
    let height = -((14 * dpi as i32 + 48) / 96);
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            w!("Segoe UI"),
        )
    }
}

struct ToolWindowState {
    backend: Arc<ClientBackend>,
    session_id: u64,
    owns_session: bool,
    drawer_mode: bool,
    device_id: String,
    direct_addr: Option<std::net::SocketAddr>,
    direct_password: Option<String>,
    self_device_id: String,
    strategy: session_shell::ConnectionStrategy,
    theme: ThemeMode,
    target_label: String,
    active_tab: ToolTab,
    connected: bool,
    can_reconnect: bool,
    status_text: String,
    ui: FluentD2DRenderer,
    zones: Vec<ToolsHitZone>,
    hovered: Option<ToolsHitRegion>,
    pressed: Option<ToolsHitRegion>,
    // Files
    local_dir: String,
    local_entries: Vec<FileEntry>,
    local_selected: Option<usize>,
    local_scroll: usize,
    last_local_click: Option<(usize, Instant)>,
    local_dropdown_open: bool,
    remote_home_dir: String,
    remote_dir: String,
    remote_entries: Vec<FileEntry>,
    remote_selected: Option<usize>,
    remote_scroll: usize,
    last_remote_click: Option<(usize, Instant)>,
    remote_dropdown_open: bool,
    transfers: Vec<TransferItem>,
    // Terminal
    terminals: Vec<TerminalTabInfo>,
    active_term_idx: usize,
    terminal_font_size: f32,
    terminal_locked: bool,
    terminal_lock_user: String,
    terminal_lock_error: String,
    term_selecting: bool,
    term_sel: Option<((usize, usize), (usize, usize))>,
    hover_left_edge: bool,
    resizing_left: bool,
    resize_start_x: i32,
    resize_start_w_dp: f32,
    // PortForward
    port_rules: Vec<PortMapRuleSnapshot>,
    edit_bg_light: HBRUSH,
    edit_bg_dark: HBRUSH,
    edit_font: HFONT,
    edit_font_dpi: u32,
    edit_local_path: HWND,
    edit_remote_path: HWND,
    edit_port_name: HWND,
    edit_port_local: HWND,
    edit_port_target_addr: HWND,
    edit_port_target_port: HWND,
    edit_term_unlock: HWND,
    edit_slots: ToolsEditSlots,
    edit_cache: [Option<CachedRect>; 7],
}

impl ToolWindowState {
    fn term_cell_at(&self, x_px: f32, y_px: f32) -> Option<(usize, usize)> {
        let r = self.edit_slots.term_hit_rect?;
        let (cw, lh) = self.edit_slots.term_cell_size;
        if cw <= 0.0 || lh <= 0.0 {
            return None;
        }
        let scale = (self.ui.last_dpi / 96.0).max(1.0);
        let x = x_px / scale;
        let y = y_px / scale;
        if x < r.left || x > r.right || y < r.top || y > r.bottom {
            return None;
        }
        let row = ((y - r.top) / lh).floor().max(0.0) as usize;
        let col = ((x - r.left) / cw).round().max(0.0) as usize;
        Some((row, col))
    }

    fn hit_test(&self, x_px: f32, y_px: f32) -> Option<ToolsHitRegion> {
        let scale = (self.ui.last_dpi / 96.0).max(1.0);
        let x = x_px / scale;
        let y = y_px / scale;
        self.zones
            .iter()
            .rev()
            .find(|z| x >= z.rect.left && x <= z.rect.right && y >= z.rect.top && y <= z.rect.bottom)
            .map(|z| z.id)
    }

    fn reload_local_dir(&mut self, dir: &str) {
        match list_local_dir(dir) {
            Ok((norm_dir, entries)) => {
                self.local_dir = norm_dir;
                self.local_entries = entries;
                self.local_selected = None;
                self.local_scroll = 0;
                let disp = self.local_dir.strip_prefix(r"\\?\").unwrap_or(&self.local_dir);
                let w: Vec<u16> = disp.encode_utf16().chain(std::iter::once(0)).collect();
                unsafe {
                    let _ = SetWindowTextW(self.edit_local_path, PCWSTR(w.as_ptr()));
                }
            }
            Err(e) => {
                self.status_text = format!("读取本机目录失败: {e}");
            }
        }
    }

    fn sync_edits(&mut self, hwnd: HWND) {
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        if dpi != self.edit_font_dpi {
            let old = self.edit_font;
            let new_f = create_tool_edit_font(dpi);
            self.edit_font = new_f;
            self.edit_font_dpi = dpi;
            for h in [
                self.edit_local_path,
                self.edit_remote_path,
                self.edit_port_name,
                self.edit_port_local,
                self.edit_port_target_addr,
                self.edit_port_target_port,
                self.edit_term_unlock,
            ] {
                unsafe {
                    SendMessageW(h, WM_SETFONT, WPARAM(new_f.0 as usize), LPARAM(1));
                }
            }
            unsafe {
                let _ = DeleteObject(HGDIOBJ(old.0));
            }
        }
        let scale = dpi as f32 / 96.0;
        let slots = match self.active_tab {
            ToolTab::Files => [
                self.edit_slots.local_path,
                self.edit_slots.remote_path,
                None,
                None,
                None,
                None,
                None,
            ],
            ToolTab::PortForward => [
                None,
                None,
                self.edit_slots.port_name,
                self.edit_slots.port_local,
                self.edit_slots.port_target_addr,
                self.edit_slots.port_target_port,
                None,
            ],
            ToolTab::Terminal => [
                None,
                None,
                None,
                None,
                None,
                None,
                self.edit_slots.term_unlock_pass,
            ],
        };
        let edits = [
            self.edit_local_path,
            self.edit_remote_path,
            self.edit_port_name,
            self.edit_port_local,
            self.edit_port_target_addr,
            self.edit_port_target_port,
            self.edit_term_unlock,
        ];
        for (i, (&edit, slot)) in edits.iter().zip(slots.iter()).enumerate() {
            place_edit(edit, *slot, scale, &mut self.edit_cache[i]);
        }
    }

    fn on_connected_ready(&mut self) {
        self.connected = true;
        self.can_reconnect = false;
        self.status_text = "工具通道已就绪".to_string();
        let _ = self.backend.with_tools(self.session_id, |t| t.file_list_remote(None));
        if let Ok(rules) = self.backend.with_tools(self.session_id, |t| Ok(t.portmap_list())) {
            self.port_rules = rules;
        }
        if self.active_tab == ToolTab::Terminal && self.terminals.is_empty() {
            self.open_new_terminal();
        }
    }

    fn open_new_terminal(&mut self) {
        if !self.connected {
            self.status_text = "通道正在连接中，请稍候...".to_string();
            return;
        }
        match self.backend.with_tools(self.session_id, |t| t.terminal_open(90, 28)) {
            Ok(term_id) => {
                let title = format!("终端 #{term_id}");
                self.terminals.push(TerminalTabInfo {
                    term_id,
                    title,
                    exited: None,
                    screen: TerminalScreen::default(),
                });
                self.active_term_idx = self.terminals.len().saturating_sub(1);
            }
            Err(e) => {
                self.status_text = format!("打开远程终端失败: {e}");
            }
        }
    }

    fn trigger_region(&mut self, hwnd: HWND, reg: ToolsHitRegion) {
        match reg {
            ToolsHitRegion::BtnWinMin => unsafe {
                let _ = ShowWindow(hwnd, SW_MINIMIZE);
            },
            ToolsHitRegion::BtnWinMax => unsafe {
                let cmd = if IsZoomed(hwnd).as_bool() { SW_RESTORE } else { SW_MAXIMIZE };
                let _ = ShowWindow(hwnd, cmd);
            },
            ToolsHitRegion::BtnWinClose => unsafe {
                if self.drawer_mode {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                    if let Ok(parent) = GetParent(hwnd) {
                        if !parent.0.is_null() {
                            let _ = PostMessageW(parent, WM_APP_TOOLS_DRAWER_CLOSED, WPARAM(0), LPARAM(0));
                        }
                    }
                } else {
                    let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            },
            ToolsHitRegion::TabFiles => {
                self.active_tab = ToolTab::Files;
            }
            ToolsHitRegion::TabTerminal => {
                self.active_tab = ToolTab::Terminal;
                if self.connected && self.terminals.is_empty() {
                    self.open_new_terminal();
                }
            }
            ToolsHitRegion::TabPortForward => {
                self.active_tab = ToolTab::PortForward;
            }
            ToolsHitRegion::Reconnect => {
                self.backend.disconnect_session(self.session_id);
                self.session_id = self.backend.alloc_session_id();
                self.connected = false;
                self.can_reconnect = false;
                self.status_text = "正在重新连接...".to_string();
                if let Some(addr) = self.direct_addr {
                    self.backend.connect_direct(
                        hwnd,
                        self.session_id,
                        addr,
                        self.direct_password.clone(),
                        None,
                        self.self_device_id.clone(),
                        true,
                        false,
                    );
                } else {
                    self.backend.connect_tools_session(
                        hwnd,
                        self.session_id,
                        self.device_id.clone(),
                        None,
                        self.strategy,
                        self.self_device_id.clone(),
                    );
                }
            }
            ToolsHitRegion::FilesLocalUp => {
                if let Some(parent) = std::path::Path::new(&self.local_dir).parent() {
                    let p = parent.to_string_lossy().to_string();
                    self.reload_local_dir(&p);
                }
            }
            ToolsHitRegion::FilesLocalRefresh => {
                let d = self.local_dir.clone();
                self.reload_local_dir(&d);
            }
            ToolsHitRegion::FilesLocalDropdown => {
                self.local_dropdown_open = !self.local_dropdown_open;
                self.remote_dropdown_open = false;
            }
            ToolsHitRegion::FilesLocalGo => {
                self.local_dropdown_open = false;
                let target = get_ctrl_text(self.edit_local_path);
                let trimmed = target.trim();
                if !trimmed.is_empty() {
                    self.reload_local_dir(trimmed);
                }
            }
            ToolsHitRegion::FilesLocalQuick(idx) => {
                self.local_dropdown_open = false;
                let home = default_home_dir();
                let target = match idx {
                    1 => home.join("Desktop"),
                    2 => home.join("Downloads"),
                    3 => home.join("Documents"),
                    _ => home,
                };
                self.reload_local_dir(&target.to_string_lossy());
            }
            ToolsHitRegion::FilesLocalRow(idx) => {
                let now = Instant::now();
                let is_dbl = self
                    .last_local_click
                    .is_some_and(|(prev, t)| prev == idx && now.duration_since(t).as_millis() < 450);
                self.last_local_click = Some((idx, now));
                self.local_selected = Some(idx);
                if is_dbl {
                    if let Some(entry) = self.local_entries.get(idx).cloned() {
                        if entry.is_dir {
                            self.reload_local_dir(&entry.path);
                        }
                    }
                }
            }
            ToolsHitRegion::FilesUploadSelected => {
                if let Some(idx) = self.local_selected {
                    if let Some(entry) = self.local_entries.get(idx).cloned() {
                        if !entry.is_dir && !self.remote_dir.is_empty() {
                            match self.backend.with_tools(self.session_id, |t| {
                                t.file_upload(&entry.path, &self.remote_dir)
                            }) {
                                Ok(_) => {
                                    self.status_text = format!("开始上传: {}", entry.name);
                                }
                                Err(e) => {
                                    self.status_text = format!("上传失败: {e}");
                                }
                            }
                        }
                    }
                }
            }
            ToolsHitRegion::FilesRemoteUp => {
                if let Some(parent) = std::path::Path::new(&self.remote_dir).parent() {
                    let p = parent.to_string_lossy().to_string();
                    if !p.is_empty() {
                        let _ = self.backend.with_tools(self.session_id, |t| t.file_list_remote(Some(p)));
                    }
                }
            }
            ToolsHitRegion::FilesRemoteRefresh => {
                let target = if self.remote_dir.is_empty() {
                    None
                } else {
                    Some(self.remote_dir.clone())
                };
                let _ = self.backend.with_tools(self.session_id, |t| t.file_list_remote(target));
            }
            ToolsHitRegion::FilesRemoteDropdown => {
                self.remote_dropdown_open = !self.remote_dropdown_open;
                self.local_dropdown_open = false;
            }
            ToolsHitRegion::FilesRemoteGo => {
                self.remote_dropdown_open = false;
                let target = get_ctrl_text(self.edit_remote_path);
                let trimmed = target.trim().to_string();
                if !trimmed.is_empty() {
                    match self
                        .backend
                        .with_tools(self.session_id, |t| t.file_list_remote(Some(trimmed.clone())))
                    {
                        Ok(()) => self.status_text = format!("正在打开远端目录: {trimmed}"),
                        Err(e) => self.status_text = format!("远端目录请求失败: {e}"),
                    }
                }
            }
            ToolsHitRegion::FilesRemoteQuick(idx) => {
                self.remote_dropdown_open = false;
                let base = if !self.remote_home_dir.is_empty() {
                    self.remote_home_dir.clone()
                } else {
                    self.remote_dir.clone()
                };
                let is_win = base.contains(":\\");
                let sep = if is_win { '\\' } else { '/' };
                let join = |sub: &str| {
                    if base.is_empty() {
                        String::new()
                    } else if base.ends_with(sep) {
                        format!("{base}{sub}")
                    } else {
                        format!("{base}{sep}{sub}")
                    }
                };
                let target_opt = match idx {
                    0 => {
                        if base.is_empty() { None } else { Some(base) }
                    }
                    1 => {
                        let p = join("Desktop");
                        if p.is_empty() { None } else { Some(p) }
                    }
                    2 => {
                        let p = join("Downloads");
                        if p.is_empty() { None } else { Some(p) }
                    }
                    3 => {
                        let p = join("Documents");
                        if p.is_empty() { None } else { Some(p) }
                    }
                    _ => Some(if is_win {
                        base.get(..3).unwrap_or("C:\\").to_string()
                    } else {
                        "/".to_string()
                    }),
                };
                match self
                    .backend
                    .with_tools(self.session_id, |t| t.file_list_remote(target_opt.clone()))
                {
                    Ok(()) => {
                        if let Some(t) = target_opt {
                            self.status_text = format!("正在打开远端目录: {t}");
                        }
                    }
                    Err(e) => {
                        self.status_text = format!("远端目录请求失败: {e}");
                    }
                }
            }
            ToolsHitRegion::FilesRemoteRow(idx) => {
                let now = Instant::now();
                let is_dbl = self
                    .last_remote_click
                    .is_some_and(|(prev, t)| prev == idx && now.duration_since(t).as_millis() < 450);
                self.last_remote_click = Some((idx, now));
                self.remote_selected = Some(idx);
                if is_dbl {
                    if let Some(entry) = self.remote_entries.get(idx).cloned() {
                        if entry.is_dir {
                            let _ = self
                                .backend
                                .with_tools(self.session_id, |t| t.file_list_remote(Some(entry.path)));
                        }
                    }
                }
            }
            ToolsHitRegion::FilesDownloadSelected => {
                if let Some(idx) = self.remote_selected {
                    if let Some(entry) = self.remote_entries.get(idx).cloned() {
                        if !entry.is_dir {
                            match self.backend.with_tools(self.session_id, |t| {
                                t.file_download(&entry.path, &self.local_dir)
                            }) {
                                Ok(_) => {
                                    self.status_text = format!("开始下载: {}", entry.name);
                                }
                                Err(e) => {
                                    self.status_text = format!("下载失败: {e}");
                                }
                            }
                        }
                    }
                }
            }
            ToolsHitRegion::FilesRemoteDelete => {
                if let Some(idx) = self.remote_selected {
                    if let Some(entry) = self.remote_entries.get(idx).cloned() {
                        match self
                            .backend
                            .with_tools(self.session_id, |t| t.file_delete_remote(entry.path))
                        {
                            Ok(()) => self.status_text = format!("正在删除远端: {}", entry.name),
                            Err(e) => self.status_text = format!("删除失败: {e}"),
                        }
                    }
                }
            }
            ToolsHitRegion::FilesCancelTransfer(id) => {
                let _ = self.backend.with_tools(self.session_id, |t| t.file_cancel(id));
            }
            ToolsHitRegion::FilesClearFinished => {
                let _ = self.backend.with_tools(self.session_id, |t| t.file_clear_finished());
                if let Ok(list) = self.backend.with_tools(self.session_id, |t| Ok(t.file_list_transfers())) {
                    self.transfers = list;
                }
            }
            ToolsHitRegion::TermNewSession => {
                self.open_new_terminal();
            }
            ToolsHitRegion::TermSelectSession(idx) => {
                if idx < self.terminals.len() {
                    self.active_term_idx = idx;
                }
            }
            ToolsHitRegion::TermCloseSession(idx) => {
                if idx < self.terminals.len() {
                    let term_id = self.terminals[idx].term_id;
                    let _ = self.backend.with_tools(self.session_id, |t| t.terminal_close(term_id));
                    self.terminals.remove(idx);
                    if self.active_term_idx >= self.terminals.len() {
                        self.active_term_idx = self.terminals.len().saturating_sub(1);
                    }
                }
            }
            ToolsHitRegion::TermFontSmaller => {
                self.terminal_font_size = (self.terminal_font_size - 1.5).clamp(10.0, 24.0);
                self.ui.set_terminal_font_size(self.terminal_font_size);
                let mut prefs = WinLocalPrefs::load();
                prefs.terminal_font_size = self.terminal_font_size;
                prefs.save();
            }
            ToolsHitRegion::TermFontLarger => {
                self.terminal_font_size = (self.terminal_font_size + 1.5).clamp(10.0, 24.0);
                self.ui.set_terminal_font_size(self.terminal_font_size);
                let mut prefs = WinLocalPrefs::load();
                prefs.terminal_font_size = self.terminal_font_size;
                prefs.save();
            }
            ToolsHitRegion::TermUnlockSubmit => {
                let pass = get_ctrl_text(self.edit_term_unlock);
                if pass.is_empty() {
                    self.terminal_lock_error = "请输入密码".to_string();
                } else {
                    self.terminal_lock_error.clear();
                    self.backend.submit_terminal_unlock(self.session_id, pass);
                    set_ctrl_text(self.edit_term_unlock, "");
                }
            }
            ToolsHitRegion::PortAddRule => {
                let name = get_ctrl_text(self.edit_port_name);
                let lport = get_ctrl_text(self.edit_port_local).trim().parse::<u16>();
                let taddr = get_ctrl_text(self.edit_port_target_addr);
                let tport = get_ctrl_text(self.edit_port_target_port).trim().parse::<u16>();
                match (lport, tport) {
                    (Ok(lp), Ok(tp)) => {
                        let rule_name = if name.trim().is_empty() {
                            format!("Port-{lp}")
                        } else {
                            name.trim().to_string()
                        };
                        match self.backend.with_tools(self.session_id, |t| {
                            t.portmap_add(rule_name, lp, taddr, tp)
                        }) {
                            Ok((_, all)) => {
                                self.port_rules = all;
                                self.status_text = format!("已添加端口映射 127.0.0.1:{lp}");
                            }
                            Err(e) => {
                                self.status_text = format!("添加映射失败: {e}");
                            }
                        }
                    }
                    _ => {
                        self.status_text = "请输入有效的本地端口与远端端口 (1-65535)".to_string();
                    }
                }
            }
            ToolsHitRegion::PortToggleRule(id) => {
                if let Some(rule) = self.port_rules.iter().find(|r| r.id == id) {
                    let next = !rule.enabled;
                    if let Ok((_, all)) = self
                        .backend
                        .with_tools(self.session_id, |t| t.portmap_toggle(id, next))
                    {
                        self.port_rules = all;
                    }
                }
            }
            ToolsHitRegion::PortDeleteRule(id) => {
                if let Ok(all) = self
                    .backend
                    .with_tools(self.session_id, |t| t.portmap_delete(id))
                {
                    self.port_rules = all;
                }
            }
        }
    }

    fn poll_backend(&mut self) -> bool {
        let mut dirty = false;
        if !self.drawer_mode {
            for upd in self.backend.poll_session_updates(self.session_id) {
                dirty = true;
                match upd {
                    SessionUpdate::Negotiated { .. } => {
                        if !self.connected {
                            self.on_connected_ready();
                        }
                    }
                    SessionUpdate::Disconnected { reason, .. }
                    | SessionUpdate::Ended { reason, .. } => {
                        self.connected = false;
                        self.can_reconnect = true;
                        self.status_text = format!("已断开: {reason}");
                    }
                    SessionUpdate::TerminalLockState {
                        required,
                        unlocked,
                        username,
                        ..
                    } => {
                        self.terminal_locked = required && !unlocked;
                        self.terminal_lock_user = username.unwrap_or_default();
                        if !self.terminal_locked {
                            self.terminal_lock_error.clear();
                        }
                    }
                    SessionUpdate::TerminalUnlockResult { ok, error, .. } => {
                        if ok {
                            self.terminal_locked = false;
                            self.terminal_lock_error.clear();
                            if self.active_tab == ToolTab::Terminal && self.terminals.is_empty() {
                                self.open_new_terminal();
                            }
                        } else {
                            self.terminal_lock_error = error.unwrap_or_else(|| "密码验证失败".to_string());
                        }
                    }
                    _ => {}
                }
            }
        }
        let (file_evs, term_evs, portmap_upd) = self.backend.poll_tools_events(self.session_id);
        for ev in file_evs {
            dirty = true;
            match ev {
                FileEvent::RemoteDir { path, entries, error } => {
                    if let Some(err) = error {
                        self.status_text = format!("远端目录错误: {err}");
                    } else {
                        if self.remote_home_dir.is_empty() {
                            self.remote_home_dir = path.clone();
                        }
                        self.remote_dir = path;
                        self.remote_entries = entries;
                        self.remote_selected = None;
                        self.remote_scroll = 0;
                        let w: Vec<u16> = self.remote_dir.encode_utf16().chain(std::iter::once(0)).collect();
                        unsafe {
                            let _ = SetWindowTextW(self.edit_remote_path, PCWSTR(w.as_ptr()));
                        }
                    }
                }
                FileEvent::DeleteResult { ok, error, .. } => {
                    if !ok {
                        self.status_text = error.unwrap_or_else(|| "删除失败".to_string());
                    } else if !self.remote_dir.is_empty() {
                        let d = self.remote_dir.clone();
                        let _ = self.backend.with_tools(self.session_id, |t| t.file_list_remote(Some(d)));
                    }
                }
                FileEvent::TransferUpdated(item) => {
                    let completed = matches!(item.status, TransferStatus::Done);
                    if let Some(existing) = self.transfers.iter_mut().find(|x| x.id == item.id) {
                        *existing = item;
                    } else {
                        self.transfers.push(item);
                    }
                    if completed {
                        let ld = self.local_dir.clone();
                        self.reload_local_dir(&ld);
                        if !self.remote_dir.is_empty() {
                            let rd = self.remote_dir.clone();
                            let _ = self.backend.with_tools(self.session_id, |t| t.file_list_remote(Some(rd)));
                        }
                    }
                }
                _ => {}
            }
        }
        for ev in term_evs {
            dirty = true;
            match ev {
                TerminalEvent::Opened { term_id, title, ok, error, .. } => {
                    if ok {
                        if let Some(t) = self.terminals.iter_mut().find(|x| x.term_id == term_id) {
                            if !title.is_empty() {
                                t.title = title;
                            }
                        } else {
                            self.terminals.push(TerminalTabInfo {
                                term_id,
                                title: if title.is_empty() { format!("终端 #{term_id}") } else { title },
                                exited: None,
                                screen: TerminalScreen::default(),
                            });
                            self.active_term_idx = self.terminals.len().saturating_sub(1);
                        }
                    } else {
                        let msg = error.unwrap_or_else(|| "未知错误".to_string());
                        self.status_text = format!("终端打开失败: {msg}");
                        if let Some(t) = self.terminals.iter_mut().find(|x| x.term_id == term_id) {
                            t.screen.push_text(&format!("\r\n[终端打开失败: {msg}]\r\n"));
                        }
                    }
                }
                TerminalEvent::Output { term_id, text_utf8_lossy, bytes } => {
                    let chunk = if text_utf8_lossy.is_empty() && !bytes.is_empty() {
                        String::from_utf8_lossy(&bytes).into_owned()
                    } else {
                        text_utf8_lossy
                    };
                    if let Some(t) = self.terminals.iter_mut().find(|x| x.term_id == term_id) {
                        t.screen.push_text(&chunk);
                    } else {
                        let mut screen = TerminalScreen::default();
                        screen.push_text(&chunk);
                        self.terminals.push(TerminalTabInfo {
                            term_id,
                            title: format!("终端 #{term_id}"),
                            exited: None,
                            screen,
                        });
                        self.active_term_idx = self.terminals.len().saturating_sub(1);
                    }
                }
                TerminalEvent::Exited { term_id, code } => {
                    if let Some(t) = self.terminals.iter_mut().find(|x| x.term_id == term_id) {
                        t.exited = Some(code);
                    }
                }
                _ => {}
            }
        }
        if let Some(rules) = portmap_upd {
            self.port_rules = rules;
            dirty = true;
        }
        dirty
    }
}

extern "system" fn tool_wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_NCCALCSIZE => {
            if wparam.0 != 0 {
                if unsafe { IsZoomed(hwnd) }.as_bool() && lparam.0 != 0 {
                    let params = unsafe { &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS) };
                    let pad = unsafe {
                        GetSystemMetrics(SM_CXFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER)
                    };
                    let pady = unsafe {
                        GetSystemMetrics(SM_CYFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER)
                    };
                    params.rgrc[0].left += pad;
                    params.rgrc[0].right -= pad;
                    params.rgrc[0].top += pady;
                    params.rgrc[0].bottom -= pady;
                }
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_NCHITTEST => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ToolWindowState;
            if !ptr.is_null() && unsafe { (*ptr).drawer_mode } {
                return LRESULT(HTCLIENT as isize);
            }
            let has_hit = if !ptr.is_null() {
                let state = unsafe { &*ptr };
                let mut pt = POINT {
                    x: (lparam.0 & 0xFFFF) as i16 as i32,
                    y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                };
                unsafe {
                    let _ = ScreenToClient(hwnd, &mut pt);
                }
                state.hit_test(pt.x as f32, pt.y as f32).is_some()
            } else {
                false
            };
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let mut rc = RECT::default();
            unsafe {
                let _ = ScreenToClient(hwnd, &mut pt);
                let _ = GetClientRect(hwnd, &mut rc);
            }
            let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;
            let scale = dpi / 96.0;
            if !unsafe { IsZoomed(hwnd) }.as_bool() {
                let b = (6.0 * scale).round() as i32;
                let left = pt.x < rc.left + b;
                let right = pt.x >= rc.right - b;
                let top = pt.y < rc.top + b;
                let bottom = pt.y >= rc.bottom - b;
                if top && left { return LRESULT(HTTOPLEFT as isize); }
                if top && right { return LRESULT(HTTOPRIGHT as isize); }
                if bottom && left { return LRESULT(HTBOTTOMLEFT as isize); }
                if bottom && right { return LRESULT(HTBOTTOMRIGHT as isize); }
                if left { return LRESULT(HTLEFT as isize); }
                if right { return LRESULT(HTRIGHT as isize); }
                if top { return LRESULT(HTTOP as isize); }
                if bottom { return LRESULT(HTBOTTOM as isize); }
            }
            if pt.y >= 0 && pt.y < (54.0 * scale).round() as i32 && !has_hit {
                return LRESULT(HTCAPTION as isize);
            }
            LRESULT(HTCLIENT as isize)
        }
        WM_GETMINMAXINFO => {
            let mmi = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
            mmi.ptMinTrackSize = POINT { x: 520, y: 440 };
            let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if unsafe { GetMonitorInfoW(monitor, &mut mi) }.as_bool() {
                let work = mi.rcWork;
                let mon = mi.rcMonitor;
                mmi.ptMaxPosition = POINT {
                    x: (work.left - mon.left).abs(),
                    y: (work.top - mon.top).abs(),
                };
                mmi.ptMaxSize = POINT {
                    x: work.right - work.left,
                    y: work.bottom - work.top,
                };
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_APP_TOOL_SWITCH_TAB => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ToolWindowState;
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                let tab = match wparam.0 {
                    1 => ToolTab::Terminal,
                    2 => ToolTab::PortForward,
                    _ => ToolTab::Files,
                };
                state.active_tab = tab;
                if tab == ToolTab::Terminal && state.connected && state.terminals.is_empty() {
                    state.open_new_terminal();
                }
                unsafe {
                    let _ = InvalidateRect(hwnd, None, false);
                }
            }
            LRESULT(0)
        }
        WM_APP_TOOL_ENTER => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ToolWindowState;
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                let focus = HWND(wparam.0 as *mut c_void);
                if focus == state.edit_local_path {
                    state.trigger_region(hwnd, ToolsHitRegion::FilesLocalGo);
                } else if focus == state.edit_remote_path {
                    state.trigger_region(hwnd, ToolsHitRegion::FilesRemoteGo);
                } else if focus == state.edit_port_name
                    || focus == state.edit_port_local
                    || focus == state.edit_port_target_addr
                    || focus == state.edit_port_target_port
                {
                    state.trigger_region(hwnd, ToolsHitRegion::PortAddRule);
                }
                unsafe {
                    let _ = InvalidateRect(hwnd, None, false);
                }
            }
            LRESULT(0)
        }
        WM_APP_BACKEND_EVENT => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ToolWindowState;
            let event = unsafe { Box::from_raw(lparam.0 as *mut BackendEvent) };
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                match *event {
                    BackendEvent::SessionConnected { session_id, .. }
                        if session_id == state.session_id =>
                    {
                        if !state.connected {
                            state.status_text = "正在安全握手...".to_string();
                        }
                    }
                    BackendEvent::SessionFailed { session_id, error }
                        if session_id == state.session_id =>
                    {
                        state.connected = false;
                        state.can_reconnect = true;
                        state.status_text = format!("连接失败: {error}");
                    }
                    _ => {}
                }
                unsafe {
                    let _ = InvalidateRect(hwnd, None, false);
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ToolWindowState;
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                if state.poll_backend() {
                    unsafe {
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
            }
            LRESULT(0)
        }
        WM_SIZE | WM_DPICHANGED => {
            unsafe {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            unsafe {
                let _ = BeginPaint(hwnd, &mut ps);
            }
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ToolWindowState;
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                let mut rc = RECT::default();
                unsafe {
                    let _ = GetClientRect(hwnd, &mut rc);
                }
                let is_maximized = unsafe { IsZoomed(hwnd) }.as_bool();
                let model = ToolsWindowModel {
                    theme: state.theme,
                    is_maximized,
                    drawer_mode: state.drawer_mode,
                    target_label: &state.target_label,
                    connected: state.connected,
                    can_reconnect: state.can_reconnect,
                    status_text: &state.status_text,
                    active_tab: state.active_tab,
                    hovered: state.hovered,
                    pressed: state.pressed,
                    local_dir: &state.local_dir,
                    local_entries: &state.local_entries,
                    local_selected: state.local_selected,
                    local_scroll: state.local_scroll,
                    local_dropdown_open: state.local_dropdown_open,
                    remote_dir: &state.remote_dir,
                    remote_entries: &state.remote_entries,
                    remote_selected: state.remote_selected,
                    remote_scroll: state.remote_scroll,
                    remote_dropdown_open: state.remote_dropdown_open,
                    transfers: &state.transfers,
                    terminals: &state.terminals,
                    active_term_idx: state.active_term_idx,
                    terminal_font_size: state.terminal_font_size,
                    terminal_locked: state.terminal_locked,
                    terminal_lock_user: &state.terminal_lock_user,
                    terminal_lock_error: &state.terminal_lock_error,
                    term_sel: state.term_sel,
                    port_rules: &state.port_rules,
                };
                if let Ok((zones, slots)) = state.ui.render_tools_window(hwnd, rc, &model) {
                    state.zones = zones;
                    state.edit_slots = slots;
                }
                state.sync_edits(hwnd);
            }
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_CTLCOLOREDIT => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ToolWindowState;
            if !ptr.is_null() {
                let state = unsafe { &*ptr };
                let hdc = HDC(wparam.0 as *mut c_void);
                unsafe {
                    if state.theme == ThemeMode::Dark {
                        SetTextColor(hdc, COLORREF(0x00F6F3F2));
                        SetBkColor(hdc, COLORREF(0x001A130E));
                        return LRESULT(state.edit_bg_dark.0 as isize);
                    } else {
                        SetTextColor(hdc, COLORREF(0x0024170F));
                        SetBkColor(hdc, COLORREF(0x00FAF5F2));
                        return LRESULT(state.edit_bg_light.0 as isize);
                    }
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u32 == HTCLIENT {
                let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ToolWindowState;
                if !ptr.is_null() {
                    let state = unsafe { &*ptr };
                    let cur = if state.resizing_left || (state.drawer_mode && state.hover_left_edge) {
                        IDC_SIZEWE
                    } else if state.hovered.is_some() {
                        IDC_HAND
                    } else {
                        IDC_ARROW
                    };
                    unsafe {
                        if let Ok(h) = LoadCursorW(None, cur) {
                            SetCursor(h);
                            return LRESULT(1);
                        }
                    }
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MOUSEMOVE => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ToolWindowState;
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                if state.resizing_left {
                    let mut pt = POINT::default();
                    unsafe {
                        let _ = GetCursorPos(&mut pt);
                    }
                    let scale = (state.ui.last_dpi / 96.0).max(1.0);
                    let delta_dp = (state.resize_start_x - pt.x) as f32 / scale;
                    let new_w_dp = (state.resize_start_w_dp + delta_dp).max(380.0);
                    if let Ok(parent) = unsafe { GetParent(hwnd) } {
                        if !parent.0.is_null() {
                            let sess_ptr = unsafe { GetWindowLongPtrW(parent, GWLP_USERDATA) }
                                as *mut SessionWindowState;
                            if !sess_ptr.is_null() {
                                unsafe {
                                    (*sess_ptr).tools_drawer_width_dp = Some(new_w_dp);
                                    (*sess_ptr).sync_tools_drawer(parent);
                                }
                            }
                        }
                    }
                    return LRESULT(0);
                }
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let scale = (state.ui.last_dpi / 96.0).max(1.0);
                state.hover_left_edge = state.drawer_mode && x <= 10.0 * scale;
                if state.term_selecting && state.active_tab == ToolTab::Terminal {
                    if let Some(pos) = state.term_cell_at(x, y) {
                        if let Some((anchor, _)) = state.term_sel {
                            state.term_sel = Some((anchor, pos));
                            unsafe {
                                let _ = InvalidateRect(hwnd, None, false);
                            }
                        }
                    }
                    return LRESULT(0);
                }
                let hit = state.hit_test(x, y);
                if hit != state.hovered {
                    state.hovered = hit;
                    unsafe {
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ToolWindowState;
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let scale = (state.ui.last_dpi / 96.0).max(1.0);
                if state.drawer_mode && x <= 10.0 * scale {
                    let mut pt = POINT::default();
                    let mut rc = RECT::default();
                    unsafe {
                        let _ = GetCursorPos(&mut pt);
                        let _ = GetClientRect(hwnd, &mut rc);
                        let _ = SetCapture(hwnd);
                    }
                    state.resizing_left = true;
                    state.resize_start_x = pt.x;
                    state.resize_start_w_dp = ((rc.right - rc.left).max(1) as f32) / scale;
                    return LRESULT(0);
                }
                let hit = state.hit_test(x, y);
                state.pressed = hit;
                if hit.is_none() && state.active_tab == ToolTab::Terminal {
                    if let Some(pos) = state.term_cell_at(x, y) {
                        state.term_selecting = true;
                        state.term_sel = Some((pos, pos));
                        unsafe {
                            let _ = SetCapture(hwnd);
                        }
                    } else {
                        state.term_sel = None;
                    }
                } else {
                    state.term_sel = None;
                }
                unsafe {
                    let _ = SetFocus(hwnd);
                    let _ = InvalidateRect(hwnd, None, false);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ToolWindowState;
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                if state.resizing_left {
                    state.resizing_left = false;
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    return LRESULT(0);
                }
                if state.term_selecting {
                    state.term_selecting = false;
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    if let Some((a, b)) = state.term_sel {
                        if a == b {
                            state.term_sel = None;
                        }
                    }
                    unsafe {
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                    return LRESULT(0);
                }
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let hit = state.hit_test(x, y);
                let pressed = state.pressed.take();
                if let Some(reg) = hit {
                    if pressed == Some(reg) {
                        if !matches!(
                            reg,
                            ToolsHitRegion::FilesLocalDropdown
                                | ToolsHitRegion::FilesRemoteDropdown
                                | ToolsHitRegion::FilesLocalQuick(_)
                                | ToolsHitRegion::FilesRemoteQuick(_)
                        ) {
                            state.local_dropdown_open = false;
                            state.remote_dropdown_open = false;
                        }
                        state.trigger_region(hwnd, reg);
                    }
                } else {
                    state.local_dropdown_open = false;
                    state.remote_dropdown_open = false;
                }
                unsafe {
                    let _ = InvalidateRect(hwnd, None, false);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ToolWindowState;
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                if state.active_tab == ToolTab::Files {
                    let delta = ((wparam.0 >> 16) as i16) as i32;
                    let step = if delta > 0 { -2isize } else { 2isize };
                    let mut pt = POINT {
                        x: (lparam.0 & 0xFFFF) as i16 as i32,
                        y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                    };
                    let mut rc = RECT::default();
                    unsafe {
                        let _ = ScreenToClient(hwnd, &mut pt);
                        let _ = GetClientRect(hwnd, &mut rc);
                    }
                    let mid = (rc.right - rc.left) / 2;
                    if pt.x < mid {
                        let max_s = state.local_entries.len().saturating_sub(1);
                        state.local_scroll = (state.local_scroll as isize + step).clamp(0, max_s as isize) as usize;
                    } else {
                        let max_s = state.remote_entries.len().saturating_sub(1);
                        state.remote_scroll = (state.remote_scroll as isize + step).clamp(0, max_s as isize) as usize;
                    }
                    unsafe {
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ToolWindowState;
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                if state.active_tab == ToolTab::Terminal {
                    if let Some(term) = state.terminals.get(state.active_term_idx) {
                        let term_id = term.term_id;
                        let ctrl_down = (unsafe { GetKeyState(VK_CONTROL.0 as i32) } as u16 & 0x8000) != 0;
                        let shift_down = (unsafe { GetKeyState(VK_SHIFT.0 as i32) } as u16 & 0x8000) != 0;
                        let vk = wparam.0 as u16;
                        if (vk == 0x56 && ctrl_down) || (vk == VK_INSERT.0 && shift_down && !ctrl_down) {
                            let mut cb = WinClipboardBackend;
                            if let Ok(Some(text)) = cb.read_text() {
                                if !text.is_empty() {
                                    let normalized = text.replace("\r\n", "\r");
                                    let _ = state.backend.with_tools(state.session_id, |t| {
                                        t.terminal_input(term_id, normalized.as_bytes())
                                    });
                                }
                            }
                            return LRESULT(0);
                        }
                        if vk == 0x43 && ctrl_down && (shift_down || state.term_sel.is_some()) {
                            if let Some((a, b)) = state.term_sel {
                                let max_lines = state
                                    .edit_slots
                                    .term_hit_rect
                                    .map(|r| {
                                        let lh = state.edit_slots.term_cell_size.1.max(14.0);
                                        ((r.bottom - r.top) / lh).floor().max(5.0) as usize
                                    })
                                    .unwrap_or(28);
                                let sel_txt = term.screen.extract_selection(max_lines, a, b);
                                if !sel_txt.is_empty() {
                                    let mut cb = WinClipboardBackend;
                                    let _ = cb.write_text(&sel_txt);
                                    state.status_text = "已复制选中内容到剪贴板".to_string();
                                }
                                state.term_sel = None;
                                unsafe {
                                    let _ = InvalidateRect(hwnd, None, false);
                                }
                            }
                            return LRESULT(0);
                        }
                        let seq: Option<&[u8]> = match vk {
                            x if x == VK_RETURN.0 => Some(b"\r"),
                            x if x == VK_BACK.0 => Some(b"\x7f"),
                            x if x == VK_TAB.0 => Some(b"\t"),
                            x if x == VK_UP.0 => Some(b"\x1b[A"),
                            x if x == VK_DOWN.0 => Some(b"\x1b[B"),
                            x if x == VK_RIGHT.0 => Some(b"\x1b[C"),
                            x if x == VK_LEFT.0 => Some(b"\x1b[D"),
                            0x43 if ctrl_down => Some(b"\x03"),
                            0x44 if ctrl_down => Some(b"\x04"),
                            _ => None,
                        };
                        if let Some(bytes) = seq {
                            let _ = state.backend.with_tools(state.session_id, |t| {
                                t.terminal_input(term_id, bytes)
                            });
                            return LRESULT(0);
                        }
                    }
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CHAR => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ToolWindowState;
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                if state.active_tab == ToolTab::Terminal {
                    if let Some(term) = state.terminals.get(state.active_term_idx) {
                        let ch_u32 = wparam.0 as u32;
                        if ch_u32 >= 0x20 && ch_u32 != 0x7f {
                            if let Some(ch) = char::from_u32(ch_u32) {
                                let mut buf = [0u8; 4];
                                let s = ch.encode_utf8(&mut buf);
                                let _ = state.backend.with_tools(state.session_id, |t| {
                                    t.terminal_input(term.term_id, s.as_bytes())
                                });
                            }
                        }
                    }
                    return LRESULT(0);
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_DESTROY => {
            unsafe {
                let _ = KillTimer(hwnd, TIMER_HUD_ID);
            }
            let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut ToolWindowState;
            if !ptr.is_null() {
                unsafe {
                    let state = Box::from_raw(ptr);
                    if state.owns_session {
                        state.backend.disconnect_session(state.session_id);
                    }
                    let _ = DeleteObject(HGDIOBJ(state.edit_bg_light.0));
                    let _ = DeleteObject(HGDIOBJ(state.edit_bg_dark.0));
                    let _ = DeleteObject(HGDIOBJ(state.edit_font.0));
                    drop(state);
                }
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

struct SecurityPopupState {
    ui: FluentD2DRenderer,
    zones: Vec<SecurityHitZone>,
    hovered: Option<SecurityHitRegion>,
    pressed: Option<SecurityHitRegion>,
}

impl SecurityPopupState {
    fn hit_test(&self, x_px: f32, y_px: f32) -> Option<SecurityHitRegion> {
        let scale = (self.ui.last_dpi / 96.0).max(1.0);
        let x = x_px / scale;
        let y = y_px / scale;
        self.zones
            .iter()
            .rev()
            .find(|z| x >= z.rect.left && x <= z.rect.right && y >= z.rect.top && y <= z.rect.bottom)
            .map(|z| z.id)
    }
}

extern "system" fn security_popup_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            unsafe {
                let _ = BeginPaint(hwnd, &mut ps);
            }
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SecurityPopupState;
            let parent = unsafe { GetParent(hwnd) }.unwrap_or_default();
            let sess_ptr = if !parent.0.is_null() {
                (unsafe { GetWindowLongPtrW(parent, GWLP_USERDATA) }) as *const SessionWindowState
            } else {
                ptr::null()
            };
            if !ptr.is_null() && !sess_ptr.is_null() {
                let st = unsafe { &mut *ptr };
                let sess = unsafe { &*sess_ptr };
                let mut rc = RECT::default();
                unsafe {
                    let _ = GetClientRect(hwnd, &mut rc);
                }
                let model = SecurityPopupModel {
                    theme: sess.theme,
                    privacy_mode: &sess.privacy_mode,
                    host_muted: sess.host_muted,
                    auto_lock: sess.auto_lock_on_disconnect,
                    hovered: st.hovered,
                    pressed: st.pressed,
                };
                if let Ok(zones) = st.ui.render_security_popup(hwnd, rc, &model) {
                    st.zones = zones;
                }
            }
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u32 == HTCLIENT {
                let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SecurityPopupState;
                if !ptr.is_null() && unsafe { (*ptr).hovered.is_some() } {
                    if let Ok(h) = unsafe { LoadCursorW(None, IDC_HAND) } {
                        unsafe {
                            SetCursor(h);
                        }
                        return LRESULT(1);
                    }
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MOUSEMOVE => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SecurityPopupState;
            if !ptr.is_null() {
                let st = unsafe { &mut *ptr };
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let hit = st.hit_test(x, y);
                if hit != st.hovered {
                    st.hovered = hit;
                    invalidate(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SecurityPopupState;
            if !ptr.is_null() {
                let st = unsafe { &mut *ptr };
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                st.pressed = st.hit_test(x, y);
                invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SecurityPopupState;
            let parent = unsafe { GetParent(hwnd) }.unwrap_or_default();
            let sess_ptr = if !parent.0.is_null() {
                (unsafe { GetWindowLongPtrW(parent, GWLP_USERDATA) }) as *mut SessionWindowState
            } else {
                ptr::null_mut()
            };
            if !ptr.is_null() && !sess_ptr.is_null() {
                let st = unsafe { &mut *ptr };
                let sess = unsafe { &mut *sess_ptr };
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let hit = st.hit_test(x, y);
                let pressed = st.pressed.take();
                if let Some(reg) = hit {
                    if pressed == Some(reg) {
                        match reg {
                            SecurityHitRegion::PrivacyModeBtn => unsafe {
                                if let Ok(menu) = CreatePopupMenu() {
                                    append_menu_items(
                                        menu,
                                        &[
                                            (1, "未开启".to_string(), sess.privacy_mode == "off"),
                                            (2, "隐私屏保".to_string(), sess.privacy_mode == "privacy"),
                                            (3, "纯黑遮挡".to_string(), sess.privacy_mode == "black"),
                                        ],
                                    );
                                    let mut pt = POINT::default();
                                    let _ = GetCursorPos(&mut pt);
                                    let cmd = TrackPopupMenu(
                                        menu,
                                        TPM_RETURNCMD | TPM_RIGHTBUTTON,
                                        pt.x,
                                        pt.y,
                                        0,
                                        hwnd,
                                        None,
                                    );
                                    let _ = DestroyMenu(menu);
                                    let next_mode = match cmd.0 as u32 {
                                        1 => Some("off"),
                                        2 => Some("privacy"),
                                        3 => Some("black"),
                                        _ => None,
                                    };
                                    if let Some(m) = next_mode {
                                        sess.privacy_mode = m.to_string();
                                        sess.privacy_enabled = m != "off";
                                        let custom_b64 = if m == "privacy"
                                            && !sess.privacy_custom_image_path.trim().is_empty()
                                        {
                                            std::fs::read(&sess.privacy_custom_image_path)
                                                .ok()
                                                .map(|b| rc_client_core::display_ctrl::base64_encode(&b))
                                        } else {
                                            None
                                        };
                                        let preset = if custom_b64.is_some() {
                                            "custom".to_string()
                                        } else {
                                            "preset-1".to_string()
                                        };
                                        sess.backend.send_session_display_ctrl(
                                            sess.session_id,
                                            rc_client_core::display_ctrl::DisplayControlMsg::SetPrivacyMode {
                                                mode: m.to_string(),
                                                preset,
                                                custom_image_base64: custom_b64,
                                            },
                                        );
                                        invalidate(parent);
                                    }
                                }
                            },
                            SecurityHitRegion::ToggleHostMute => {
                                let next = !sess.host_muted;
                                sess.host_muted = next;
                                sess.backend.send_session_display_ctrl(
                                    sess.session_id,
                                    rc_client_core::display_ctrl::DisplayControlMsg::SetHostMute {
                                        muted: next,
                                        restore_on_exit: true,
                                    },
                                );
                                invalidate(parent);
                            }
                            SecurityHitRegion::ToggleAutoLock => {
                                sess.auto_lock_on_disconnect = !sess.auto_lock_on_disconnect;
                            }
                        }
                    }
                }
                invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            let parent = unsafe { GetParent(hwnd) }.unwrap_or_default();
            // Keep open if focus moved to popup menu owned by hwnd; hide if focus went elsewhere
            if let Ok(fg) = std::panic::catch_unwind(|| unsafe { GetFocus() }) {
                if fg != hwnd && fg != parent {
                    unsafe {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let ptr =
                unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut SecurityPopupState;
            if !ptr.is_null() {
                unsafe {
                    drop(Box::from_raw(ptr));
                }
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
