//! Brand-harmonized (Azure/Cobalt Blue) modern Direct2D + DirectWrite UI renderer
//! for both the Main Console window and independent Remote Session windows.

use rc_client_core::host_bridge::HostApprovalPrompt;
use rc_client_core::lan_discovery::LanPeer;
use windows::core::Interface;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F,
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
    D2D_SIZE_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1LinearGradientBrush,
    ID2D1RenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_PROPERTIES, D2D1_CAP_STYLE_ROUND, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_EXTEND_MODE_CLAMP, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_GAMMA_2_2,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_LINE_JOIN_ROUND,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
    D2D1_SWEEP_DIRECTION_CLOCKWISE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeMedianCut, WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::HiDpi::GetDpiForWindow;

use crate::session_shell::{
    CodecPreference, ConnectionStrategy, DeviceFilter, DeviceItem, HudTelemetry, ThemeMode,
    WinLocalPrefs,
};

const APP_ICON_PNG: &[u8] = include_bytes!("../assets/app-icon.png");

/// Interactive hit-testable UI regions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitRegion {
    // Lock screen
    BtnUnlock,
    BtnUnlockLogout,
    // Login Gate
    BtnProbeServer,
    BtnConfirmServer,
    BtnClearCerts,
    LinkChangeServer,
    TabLogin,
    TabRegister,
    BtnTogglePassEye,
    BtnLogin,
    BtnSubmitChangePassword,
    BtnCancelChangePassword,
    BtnChangePasswordLogout,
    BtnEnterDirectConnect,
    BtnBackToServerAuth,
    BtnDirectConnect,
    BtnDirectConnectWatchOnly,
    BtnDirectToolFiles,
    BtnDirectToolTerminal,
    BtnDirectToolPortForward,
    // Top floating navigation (3 non-overlapping tabs)
    NavDevices,
    NavConnect,
    NavSettings,
    // Devices tab
    ToggleOnlineOnly,
    BtnRefreshDevices,
    BtnDeviceStar(usize),
    BtnDeviceSelect(usize),
    BtnDeviceWatchOnly(usize),
    BtnDeviceConnect(usize),
    BtnCopyDeviceCode(usize),
    BtnCloseDetail,
    BtnConnectDetail,
    BtnRenameDevice,
    BtnSaveRename,
    BtnCancelRename,
    BtnRemoveDevice,
    BtnWolDevice,
    BtnToolFiles,
    BtnToolTerminal,
    BtnToolPortForward,
    // Code Connect tab
    BtnCopyLocalCode,
    ToggleHostAllow,
    BtnToggleRequireApproval,
    BtnSaveHostPass,
    BtnClearHostPass,
    BtnDisconnectControllers,
    BtnConnect,
    BtnQuickRecentCode(usize),
    BtnLanConnect(usize),
    BtnRefreshLan,
    // Approval Modal
    BtnApproveHost,
    BtnDenyHost,
    // Settings tab
    BtnToggleTheme,
    BtnCycleStrategy,
    BtnCycleCodec,
    BtnToggleAutostart,
    BtnToggleUpnp,
    BtnSaveProxy,
    BtnPickPrivacyImage,
    BtnClearPrivacyImage,
    BtnPickTransferDir,
    BtnSetLockPin,
    BtnOpenChangePassword,
    BtnLockNow,
    BtnLogout,
    // Custom borderless window controls
    BtnWinMin,
    BtnWinMax,
    BtnWinClose,
    // Independent Session Window toolbar
    BtnSessionSecurity,
    BtnSessionTools,
    BtnSessionOptions,
    BtnToggleFullscreen,
    BtnSessionReconnect,
    BtnSessionDisplay(usize),
    BtnCreateVirtualDisplay,
}

#[derive(Debug, Clone, Copy)]
pub struct RectZone {
    pub id: HitRegion,
    pub rect: D2D_RECT_F,
}

#[derive(Debug, Clone, Copy)]
pub struct EditSlot {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditField {
    Server,
    User,
    Pass,
    OldPass,
    NewPass,
    ConfirmPass,
    Search,
    TargetCode,
    TargetPass,
    LockPin,
    RenameDevice,
    HostPass,
    ProxyUrl,
}

#[derive(Debug, Clone, Default)]
pub struct UiEditSlots {
    pub server: Option<EditSlot>,
    pub user: Option<EditSlot>,
    pub pass: Option<EditSlot>,
    pub old_pass: Option<EditSlot>,
    pub new_pass: Option<EditSlot>,
    pub confirm_pass: Option<EditSlot>,
    pub search: Option<EditSlot>,
    pub target_code: Option<EditSlot>,
    pub target_pass: Option<EditSlot>,
    pub lock_pin: Option<EditSlot>,
    pub rename_device: Option<EditSlot>,
    pub host_pass: Option<EditSlot>,
    pub proxy_url: Option<EditSlot>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateStep {
    Server,
    Auth,
    ChangePassword,
    DirectConnect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthTab {
    Login,
    Register,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavTab {
    Devices,
    Connect,
    Settings,
}

#[derive(Clone, Copy)]
enum ButtonVariant {
    Primary,
    Secondary,
    Muted,
    Ghost,
    Danger,
    Success,
}

#[derive(Clone, Copy)]
pub(crate) struct Palette {
    pub(crate) canvas: D2D1_COLOR_F,
    pub(crate) panel: D2D1_COLOR_F,
    pub(crate) card: D2D1_COLOR_F,
    pub(crate) card_hover: D2D1_COLOR_F,
    pub(crate) input_bg: D2D1_COLOR_F,
    pub(crate) hover: D2D1_COLOR_F,
    pub(crate) stroke: D2D1_COLOR_F,
    pub(crate) stroke_hi: D2D1_COLOR_F,
    pub(crate) divider: D2D1_COLOR_F,
    pub(crate) text_primary: D2D1_COLOR_F,
    pub(crate) text_secondary: D2D1_COLOR_F,
    pub(crate) brand: D2D1_COLOR_F,
    pub(crate) brand_hover: D2D1_COLOR_F,
    pub(crate) brand_soft: D2D1_COLOR_F,
    pub(crate) brand_soft_fg: D2D1_COLOR_F,
    pub(crate) gate_grad_top: D2D1_COLOR_F,
    pub(crate) gate_grad_bot: D2D1_COLOR_F,
    pub(crate) danger: D2D1_COLOR_F,
    pub(crate) danger_hover: D2D1_COLOR_F,
    pub(crate) online: D2D1_COLOR_F,
    pub(crate) offline: D2D1_COLOR_F,
    pub(crate) pill_ok_bg: D2D1_COLOR_F,
    pub(crate) pill_ok_fg: D2D1_COLOR_F,
    pub(crate) shadow: D2D1_COLOR_F,
}

impl Palette {
    pub(crate) fn for_theme(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Light => Self {
                canvas: rgb(0xF4, 0xF6, 0xF9),
                panel: rgb(0xEA, 0xEE, 0xF5),
                card: rgb(0xFF, 0xFF, 0xFF),
                card_hover: rgb(0xF9, 0xFB, 0xFE),
                input_bg: rgb(0xF2, 0xF5, 0xFA),
                hover: rgba(15, 23, 42, 0.045),
                stroke: rgba(15, 23, 42, 0.085),
                stroke_hi: rgba(15, 111, 255, 0.35),
                divider: rgba(15, 23, 42, 0.07),
                text_primary: rgb(0x11, 0x18, 0x27),
                text_secondary: rgb(0x64, 0x74, 0x8B),
                brand: rgb(0x0F, 0x6F, 0xFF),
                brand_hover: rgb(0x00, 0x5C, 0xE6),
                brand_soft: rgb(0xE8, 0xF2, 0xFF),
                brand_soft_fg: rgb(0x00, 0x52, 0xCC),
                gate_grad_top: rgb(0x0D, 0x8B, 0xFF),
                gate_grad_bot: rgb(0x00, 0x46, 0xD5),
                danger: rgb(0xDC, 0x26, 0x26),
                danger_hover: rgb(0xB9, 0x1C, 0x1C),
                online: rgb(0x16, 0xA3, 0x4A),
                offline: rgb(0x94, 0xA3, 0xB8),
                pill_ok_bg: rgb(0xDC, 0xFC, 0xE7),
                pill_ok_fg: rgb(0x15, 0x80, 0x3D),
                shadow: rgba(15, 23, 42, 0.06),
            },
            ThemeMode::Dark => Self {
                canvas: rgb(0x0D, 0x11, 0x17),
                panel: rgb(0x13, 0x18, 0x20),
                card: rgb(0x16, 0x1C, 0x26),
                card_hover: rgb(0x1B, 0x22, 0x2E),
                input_bg: rgb(0x0E, 0x13, 0x1A),
                hover: rgba(255, 255, 255, 0.06),
                stroke: rgba(255, 255, 255, 0.085),
                stroke_hi: rgba(30, 128, 255, 0.45),
                divider: rgba(255, 255, 255, 0.07),
                text_primary: rgb(0xF3, 0xF4, 0xF6),
                text_secondary: rgb(0x9C, 0xA3, 0xAF),
                brand: rgb(0x1E, 0x80, 0xFF),
                brand_hover: rgb(0x3B, 0x93, 0xFF),
                brand_soft: rgba(30, 128, 255, 0.16),
                brand_soft_fg: rgb(0x60, 0xA5, 0xFA),
                gate_grad_top: rgb(0x0C, 0x6F, 0xE8),
                gate_grad_bot: rgb(0x00, 0x39, 0xB3),
                danger: rgb(0xEF, 0x44, 0x44),
                danger_hover: rgb(0xDC, 0x26, 0x26),
                online: rgb(0x22, 0xC5, 0x5E),
                offline: rgb(0x6B, 0x72, 0x80),
                pill_ok_bg: rgba(34, 197, 94, 0.18),
                pill_ok_fg: rgb(0x4A, 0xDE, 0x80),
                shadow: rgba(0, 0, 0, 0.30),
            },
        }
    }
}

/// UI data snapshot passed to the Main Console Direct2D renderer.
pub struct UiRenderModel<'a> {
    pub is_locked: bool,
    pub is_logged_in: bool,
    pub is_maximized: bool,
    pub gate_step: GateStep,
    pub auth_tab: AuthTab,
    pub show_password: bool,
    pub password_change_forced: bool,
    pub tab: NavTab,
    pub server: &'a str,
    pub account_email: &'a str,
    pub status: &'a str,
    pub error_msg: &'a str,
    pub local_device_id: &'a str,
    pub local_code: &'a str,
    pub host_allow_remote: bool,
    pub strategy: ConnectionStrategy,
    pub codec_pref: CodecPreference,
    pub filter: DeviceFilter,
    pub devices: &'a [DeviceItem],
    pub selected_device_id: Option<&'a str>,
    pub prefs: &'a WinLocalPrefs,
    pub hovered: Option<HitRegion>,
    pub pressed: Option<HitRegion>,
    pub focused_edit: Option<EditField>,
    pub signal_online: bool,
    pub busy: bool,
    pub scroll_devices: f32,
    pub scroll_settings: f32,
    pub cpu_info: &'a str,
    pub mem_mb: u64,
    pub display_res: &'a str,
    pub hevc_ok: bool,
    pub active_controllers_count: usize,
    pub pending_approval: Option<&'a HostApprovalPrompt>,
    pub renaming_device_id: Option<&'a str>,
    pub lan_peers: &'a [LanPeer],
}

/// UI data snapshot passed to an independent Remote Session window.
pub struct SessionWindowModel<'a> {
    pub theme: ThemeMode,
    pub target_label: &'a str,
    pub status: &'a str,
    pub hud: &'a HudTelemetry,
    pub has_video: bool,
    pub watch_only: bool,
    pub fullscreen: bool,
    pub is_maximized: bool,
    pub fullscreen_bar_expanded: bool,
    pub displays: &'a [rc_client_core::display_ctrl::DisplayDescriptor],
    pub active_display_id: u32,
    pub privacy_enabled: bool,
    pub hovered: Option<HitRegion>,
    pub pressed: Option<HitRegion>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecurityHitRegion {
    PrivacyModeBtn,
    ToggleHostMute,
    ToggleAutoLock,
}

#[derive(Debug, Clone, Copy)]
pub struct SecurityHitZone {
    pub id: SecurityHitRegion,
    pub rect: D2D_RECT_F,
}

pub struct SecurityPopupModel<'a> {
    pub theme: ThemeMode,
    pub privacy_mode: &'a str,
    pub host_muted: bool,
    pub auto_lock: bool,
    pub hovered: Option<SecurityHitRegion>,
    pub pressed: Option<SecurityHitRegion>,
}

pub struct FluentD2DRenderer {
    factory: ID2D1Factory,
    pub(crate) dwrite: IDWriteFactory,
    pub(crate) target: Option<ID2D1HwndRenderTarget>,
    pub(crate) icon_bmp: Option<ID2D1Bitmap>,
    pub(crate) fmt_title: IDWriteTextFormat,
    pub(crate) fmt_title_center: IDWriteTextFormat,
    pub(crate) fmt_h2: IDWriteTextFormat,
    pub(crate) fmt_body: IDWriteTextFormat,
    pub(crate) fmt_small: IDWriteTextFormat,
    pub(crate) fmt_small_ellipsis: IDWriteTextFormat,
    pub(crate) fmt_small_center: IDWriteTextFormat,
    pub(crate) fmt_btn: IDWriteTextFormat,
    pub(crate) fmt_mono: IDWriteTextFormat,
    pub(crate) fmt_term: IDWriteTextFormat,
    pub zones: Vec<RectZone>,
    pub edit_slots: UiEditSlots,
    pub last_dpi: f32,
    pub max_scroll: f32,
}

impl FluentD2DRenderer {
    pub fn set_terminal_font_size(&mut self, size: f32) {
        if let Ok(fmt) = create_term_text_format(&self.dwrite, size.clamp(10.0, 24.0)) {
            self.fmt_term = fmt;
        }
    }

    pub fn new() -> windows::core::Result<Self> {
        // SAFETY: Creating single-threaded D2D1 factory and shared DirectWrite factory.
        let factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };

        let fmt_title = create_text_format(&dwrite, 22.0, DWRITE_FONT_WEIGHT_BOLD, false)?;
        let fmt_title_center = create_text_format(&dwrite, 20.0, DWRITE_FONT_WEIGHT_BOLD, true)?;
        let fmt_h2 = create_text_format(&dwrite, 15.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, false)?;
        let fmt_body = create_text_format(&dwrite, 13.5, DWRITE_FONT_WEIGHT_NORMAL, false)?;
        let fmt_small = create_text_format(&dwrite, 12.0, DWRITE_FONT_WEIGHT_NORMAL, false)?;
        let fmt_small_ellipsis = create_ellipsis_text_format(&dwrite, 12.0)?;
        let fmt_small_center = create_text_format(&dwrite, 11.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, true)?;
        let fmt_btn = create_text_format(&dwrite, 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, true)?;
        let fmt_mono = create_text_format(&dwrite, 24.0, DWRITE_FONT_WEIGHT_BOLD, false)?;
        let fmt_term = create_term_text_format(&dwrite, 13.0)?;

        Ok(Self {
            factory,
            dwrite,
            target: None,
            icon_bmp: None,
            fmt_title,
            fmt_title_center,
            fmt_h2,
            fmt_body,
            fmt_small,
            fmt_small_ellipsis,
            fmt_small_center,
            fmt_btn,
            fmt_mono,
            fmt_term,
            zones: Vec::new(),
            edit_slots: UiEditSlots::default(),
            last_dpi: 96.0,
            max_scroll: 0.0,
        })
    }

    pub fn ensure_target(&mut self, hwnd: HWND, width_px: u32, height_px: u32) -> windows::core::Result<()> {
        // SAFETY: `GetDpiForWindow` returns the monitor DPI for `hwnd`.
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;
        self.last_dpi = dpi;
        let size = D2D_SIZE_U {
            width: width_px.max(1),
            height: height_px.max(1),
        };
        if let Some(rt) = &self.target {
            // SAFETY: Keep render target pixel size and DPI synced with the monitor.
            unsafe {
                rt.SetDpi(dpi, dpi);
                let _ = rt.Resize(&size);
            }
            return Ok(());
        }
        let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: dpi,
            dpiY: dpi,
            ..Default::default()
        };
        let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: size,
            presentOptions: D2D1_PRESENT_OPTIONS_NONE,
        };
        // SAFETY: `hwnd` is valid on the UI thread.
        let rt = unsafe { self.factory.CreateHwndRenderTarget(&rt_props, &hwnd_props)? };
        self.icon_bmp = load_png_bitmap(&rt, APP_ICON_PNG).ok();
        self.target = Some(rt);
        Ok(())
    }

    pub fn hit_test(&self, x_px: f32, y_px: f32) -> Option<HitRegion> {
        let scale = self.last_dpi / 96.0;
        let x = x_px / scale;
        let y = y_px / scale;
        self.zones
            .iter()
            .rev()
            .find(|z| x >= z.rect.left && x <= z.rect.right && y >= z.rect.top && y <= z.rect.bottom)
            .map(|z| z.id)
    }

    pub fn render(&mut self, hwnd: HWND, rect_px: RECT, model: &UiRenderModel<'_>) -> windows::core::Result<()> {
        let w_px = (rect_px.right - rect_px.left).max(1) as u32;
        let h_px = (rect_px.bottom - rect_px.top).max(1) as u32;
        self.ensure_target(hwnd, w_px, h_px)?;
        let Some(rt) = self.target.clone() else {
            return Ok(());
        };
        let _ = &self.dwrite;

        self.zones.clear();
        self.edit_slots = UiEditSlots::default();
        self.max_scroll = 0.0;
        let scale = self.last_dpi / 96.0;
        let fw = (w_px as f32) / scale;
        let fh = (h_px as f32) / scale;
        let p = Palette::for_theme(model.prefs.theme);

        // SAFETY: Standard Direct2D BeginDraw / EndDraw block.
        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&p.canvas));

            if model.is_locked {
                self.render_lock_screen(&rt, fw, fh, model, &p)?;
            } else if !model.is_logged_in {
                self.render_login_gate(&rt, fw, fh, model, &p)?;
            } else {
                self.render_main_console(&rt, fw, fh, model, &p)?;
            }
            if let Some(prompt) = model.pending_approval {
                self.render_approval_modal(&rt, fw, fh, prompt, model, &p)?;
            }

            let hr = rt.EndDraw(None, None);
            if hr.is_err() {
                self.target = None;
                self.icon_bmp = None;
            }
        }
        Ok(())
    }

    /// Renders an independent Remote Session window (windowed bar or fullscreen hover island).
    pub fn render_session_window(
        &mut self,
        hwnd: HWND,
        rect_px: RECT,
        model: &SessionWindowModel<'_>,
    ) -> windows::core::Result<()> {
        let w_px = (rect_px.right - rect_px.left).max(1) as u32;
        let h_px = (rect_px.bottom - rect_px.top).max(1) as u32;
        self.ensure_target(hwnd, w_px, h_px)?;
        let Some(rt) = self.target.clone() else {
            return Ok(());
        };

        self.zones.clear();
        self.edit_slots = UiEditSlots::default();
        let scale = self.last_dpi / 96.0;
        let fw = (w_px as f32) / scale;
        let fh = (h_px as f32) / scale;
        let p = Palette::for_theme(model.theme);

        unsafe {
            rt.BeginDraw();
            let clear_col = if model.has_video {
                rgb(0x06, 0x08, 0x0C)
            } else {
                p.canvas
            };
            rt.Clear(Some(&clear_col));

            if !model.fullscreen || model.fullscreen_bar_expanded {
                let bar_h = 44.0_f32;
                fill_rect(&rt, d2d_rect(0.0, 0.0, fw, bar_h), p.card)?;
                fill_rect(&rt, d2d_rect(0.0, bar_h - 1.0, fw, bar_h), p.divider)?;

                let right_end = if !model.fullscreen {
                    let cap_left = self.draw_caption_btns(&rt, fw, 6.0, 32.0, model.is_maximized, model.hovered, model.pressed, false, &p)?;
                    cap_left - 10.0
                } else {
                    fw - 12.0
                };

                // Right Toolbar Island: [Toolbox] [Settings] [Fullscreen]
                let tb_pad = 3.0_f32;
                let btn_sz = 26.0_f32;
                let btn_gap = 2.0_f32;
                let tb_w = tb_pad * 2.0 + btn_sz * 3.0 + btn_gap * 2.0; // 88dp
                let tb_r = d2d_rect(right_end - tb_w, 7.0, right_end, 37.0);
                fill_rounded(&rt, tb_r, 8.0, p.panel)?;
                stroke_rounded(&rt, tb_r, 8.0, 1.0, p.stroke)?;

                let tools_r = d2d_rect(tb_r.left + tb_pad, 9.0, tb_r.left + tb_pad + btn_sz, 35.0);
                self.draw_session_tools_icon_btn(&rt, tools_r, model.hovered, model.pressed, &p)?;

                let opt_r = d2d_rect(tools_r.right + btn_gap, 9.0, tools_r.right + btn_gap + btn_sz, 35.0);
                self.draw_session_options_icon_btn(&rt, opt_r, model.hovered, model.pressed, &p)?;

                let fs_r = d2d_rect(opt_r.right + btn_gap, 9.0, opt_r.right + btn_gap + btn_sz, 35.0);
                self.draw_fullscreen_icon_btn(&rt, fs_r, model.fullscreen, model.hovered, model.pressed, &p)?;

                // Left: [Shield Icon Only] + [Device Title]
                let sec_r = d2d_rect(12.0, 8.0, 38.0, 36.0);
                self.zones.push(RectZone { id: HitRegion::BtnSessionSecurity, rect: sec_r });
                let sec_hov = model.hovered == Some(HitRegion::BtnSessionSecurity);
                let (sec_bg, sec_fg) = if model.privacy_enabled {
                    (
                        if sec_hov { p.brand_soft } else { p.pill_ok_bg },
                        p.pill_ok_fg,
                    )
                } else {
                    (
                        if sec_hov {
                            rgba(0xF5, 0x9E, 0x0B, 0.26)
                        } else {
                            rgba(0xF5, 0x9E, 0x0B, 0.16)
                        },
                        rgb(0xD9, 0x77, 0x06),
                    )
                };
                fill_rounded(&rt, sec_r, 7.0, sec_bg)?;
                self.draw_shield_icon(&rt, (sec_r.left + sec_r.right) * 0.5, 22.0, sec_fg)?;

                let mode_tag = if model.watch_only { " · 仅观看" } else { "" };
                let title_str = format!("{}{mode_tag}", model.target_label);
                let title_left = sec_r.right + 8.0;
                let wide_title: Vec<u16> = title_str.encode_utf16().collect();
                let measured_title_w = self
                    .dwrite
                    .CreateTextLayout(&wide_title, &self.fmt_small_ellipsis, 240.0, 24.0)
                    .ok()
                    .and_then(|layout| {
                        let mut m = std::mem::zeroed();
                        layout.GetMetrics(&mut m).ok().map(|_| m.widthIncludingTrailingWhitespace)
                    })
                    .unwrap_or(140.0)
                    .min(220.0);

                // Middle Segmented Island: [Display Segments | + 虚拟屏 | Telemetry]
                let telem_str = if model.has_video && !model.hud.resolution.is_empty() {
                    match model.hud.rtt_ms {
                        Some(rtt) => format!("{} · {:.0} ms", model.hud.resolution, rtt),
                        None => model.hud.resolution.clone(),
                    }
                } else if model.status.starts_with("已断开") {
                    "已断开".to_string()
                } else {
                    model.status.to_string()
                };
                let wide_telem: Vec<u16> = telem_str.encode_utf16().collect();
                let telem_w = self
                    .dwrite
                    .CreateTextLayout(&wide_telem, &self.fmt_small_ellipsis, 220.0, 24.0)
                    .ok()
                    .and_then(|layout| {
                        let mut m = std::mem::zeroed();
                        layout.GetMetrics(&mut m).ok().map(|_| m.widthIncludingTrailingWhitespace)
                    })
                    .unwrap_or(96.0)
                    .clamp(56.0, 190.0)
                    + 16.0;

                let show_disp_ctrls = model.has_video && !model.watch_only;
                let v_w = 60.0_f32;
                let mut disp_specs: Vec<(usize, String, f32, bool)> = if show_disp_ctrls {
                    model
                        .displays
                        .iter()
                        .enumerate()
                        .take(4)
                        .map(|(idx, d)| {
                            let lbl = if d.is_virtual {
                                format!("虚拟{}", idx + 1)
                            } else if d.is_main {
                                "主屏".to_string()
                            } else {
                                format!("屏{}", idx + 1)
                            };
                            let pw = if d.is_virtual { 46.0_f32 } else { 40.0_f32 };
                            (idx, lbl, pw, d.id == model.active_display_id)
                        })
                        .collect()
                } else {
                    Vec::new()
                };

                let min_title_reserve = title_left + 84.0;
                let max_island_avail = (tb_r.left - 10.0 - min_title_reserve).max(90.0);
                let calc_island_w = |specs: &[(usize, String, f32, bool)]| -> f32 {
                    if !show_disp_ctrls {
                        8.0 + telem_w
                    } else {
                        let seg_w: f32 = specs.iter().map(|s| s.2 + 3.0).sum();
                        6.0 + seg_w + v_w + 8.0 + telem_w
                    }
                };
                while !disp_specs.is_empty() && calc_island_w(&disp_specs) > max_island_avail {
                    disp_specs.pop();
                }

                let island_w = calc_island_w(&disp_specs).min(max_island_avail);
                let ideal_left = (fw - island_w) * 0.5;
                let min_left_pref = title_left + measured_title_w + 14.0;
                let max_left = (tb_r.left - 10.0 - island_w).max(min_title_reserve);
                let island_left = if min_left_pref <= max_left {
                    ideal_left.clamp(min_left_pref, max_left)
                } else {
                    max_left
                };
                let island_r = d2d_rect(island_left, 7.0, island_left + island_w, 37.0);
                fill_rounded(&rt, island_r, 8.0, p.panel)?;
                stroke_rounded(&rt, island_r, 8.0, 1.0, p.stroke)?;

                let mut cx_cur = island_r.left + 4.0;
                if show_disp_ctrls {
                    for (idx, lbl, pw, active) in &disp_specs {
                        let pr = d2d_rect(cx_cur, 10.0, cx_cur + *pw, 34.0);
                        let reg = HitRegion::BtnSessionDisplay(*idx);
                        self.zones.push(RectZone { id: reg, rect: pr });
                        let hov = model.hovered == Some(reg);
                        if *active {
                            fill_rounded(&rt, pr, 6.0, p.card)?;
                            stroke_rounded(&rt, pr, 6.0, 1.0, p.stroke)?;
                        } else if hov {
                            fill_rounded(&rt, pr, 6.0, p.hover)?;
                        }
                        draw_text(
                            &rt,
                            lbl,
                            &self.fmt_small_center,
                            pr,
                            if *active { p.text_primary } else { p.text_secondary },
                        )?;
                        cx_cur += *pw + 3.0;
                    }

                    let v_r = d2d_rect(cx_cur, 10.0, cx_cur + v_w, 34.0);
                    self.zones.push(RectZone { id: HitRegion::BtnCreateVirtualDisplay, rect: v_r });
                    let v_hov = model.hovered == Some(HitRegion::BtnCreateVirtualDisplay);
                    fill_rounded(&rt, v_r, 6.0, if v_hov { p.brand } else { p.brand_soft })?;
                    draw_text(
                        &rt,
                        "+ 虚拟屏",
                        &self.fmt_small_center,
                        v_r,
                        if v_hov { rgb(255, 255, 255) } else { p.brand_soft_fg },
                    )?;
                    cx_cur = v_r.right + 5.0;
                    fill_rect(&rt, d2d_rect(cx_cur, 13.0, cx_cur + 1.0, 31.0), p.divider)?;
                    cx_cur += 3.0;
                }

                let telem_r = d2d_rect(cx_cur, 7.0, (island_r.right - 4.0).max(cx_cur + 24.0), 37.0);
                draw_text(&rt, &telem_str, &self.fmt_small_center, telem_r, p.text_secondary)?;

                let title_right = (island_r.left - 10.0).max(title_left + 40.0);
                draw_text(&rt, &title_str, &self.fmt_small_ellipsis, d2d_rect(title_left, 7.0, title_right, 37.0), p.text_primary)?;
            }
            if !model.has_video {
                let disconnected = model.status.starts_with("已断开");
                let cw = 400.0_f32.min((fw - 48.0).max(280.0));
                let ch = if disconnected { 166.0_f32 } else { 128.0_f32 };
                let cx = (fw - cw) * 0.5;
                let cy = (fh - ch) * 0.5;
                let card = d2d_rect(cx, cy, cx + cw, cy + ch);
                draw_card_surface(&rt, card, 12.0, &p)?;
                draw_text(&rt, model.target_label, &self.fmt_title_center, d2d_rect(cx + 20.0, cy + 20.0, cx + cw - 20.0, cy + 52.0), p.text_primary)?;
                draw_text(&rt, model.status, &self.fmt_small_center, d2d_rect(cx + 20.0, cy + 60.0, cx + cw - 20.0, cy + 94.0), p.text_secondary)?;
                if disconnected {
                    self.draw_btn(&rt, HitRegion::BtnSessionReconnect, "重新连接", d2d_rect(cx + cw * 0.5 - 64.0, cy + 108.0, cx + cw * 0.5 + 64.0, cy + 144.0), ButtonVariant::Primary, model.hovered, model.pressed, &p)?;
                }
            }

            let hr = rt.EndDraw(None, None);
            if hr.is_err() {
                self.target = None;
                self.icon_bmp = None;
            }
        }
        Ok(())
    }

    fn render_lock_screen(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        fw: f32,
        fh: f32,
        model: &UiRenderModel<'_>,
        p: &Palette,
    ) -> windows::core::Result<()> {
        self.draw_window_controls(rt, fw, model, p)?;
        let card_w = 372.0_f32;
        let card_h = 342.0_f32;
        let cx = (fw - card_w) * 0.5;
        let cy = ((fh - card_h) * 0.5).max(24.0);
        let card = d2d_rect(cx, cy, cx + card_w, cy + card_h);
        draw_card_surface(rt, card, 14.0, p)?;

        self.draw_app_icon(rt, cx + (card_w - 50.0) * 0.5, cy + 28.0, 50.0, p)?;
        draw_text(rt, "安全锁定", &self.fmt_title_center, d2d_rect(cx + 24.0, cy + 88.0, cx + card_w - 24.0, cy + 116.0), p.text_primary)?;
        draw_text(rt, model.account_email, &self.fmt_small_center, d2d_rect(cx + 24.0, cy + 118.0, cx + card_w - 24.0, cy + 138.0), p.text_secondary)?;

        let ix = cx + 28.0;
        let iw = card_w - 56.0;
        self.edit_slots.lock_pin = Some(self.draw_edit_frame(rt, "安全密钥", ix, cy + 150.0, iw, model.focused_edit == Some(EditField::LockPin), p)?);
        if !model.error_msg.is_empty() {
            draw_text(rt, model.error_msg, &self.fmt_small, d2d_rect(ix, cy + 214.0, ix + iw, cy + 234.0), p.danger)?;
        }
        self.draw_btn(rt, HitRegion::BtnUnlock, if model.busy { "解锁中..." } else { "解锁进入" }, d2d_rect(ix, cy + 242.0, ix + iw, cy + 280.0), ButtonVariant::Primary, model.hovered, model.pressed, p)?;
        self.draw_btn(rt, HitRegion::BtnUnlockLogout, "忘记密钥？退出登录", d2d_rect(ix, cy + 288.0, ix + iw, cy + 322.0), ButtonVariant::Ghost, model.hovered, model.pressed, p)
    }

    fn render_login_gate(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        fw: f32,
        fh: f32,
        model: &UiRenderModel<'_>,
        p: &Palette,
    ) -> windows::core::Result<()> {
        let wc_start = self.draw_window_controls(rt, fw, model, p)?;
        self.draw_theme_icon_btn(rt, d2d_rect(wc_start - 44.0, 12.0, wc_start - 10.0, 44.0), model, p)?;

        // Split-view card: left brand-blue showcase + right form
        let card_w = 780.0_f32.min((fw - 48.0).max(560.0));
        let card_h = 460.0_f32;
        let cx = (fw - card_w) * 0.5;
        let cy = ((fh - card_h) * 0.5).max(28.0);
        let card = d2d_rect(cx, cy, cx + card_w, cy + card_h);
        draw_card_surface(rt, card, 14.0, p)?;

        let left_w = (card_w * 0.45).round();
        let left_r = d2d_rect(cx, cy, cx + left_w, cy + card_h);
        // Clip left showcase panel to card rounded corners
        unsafe {
            rt.PushAxisAlignedClip(&left_r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
        draw_linear_gradient_rounded(rt, d2d_rect(cx, cy, cx + left_w + 14.0, cy + card_h), 14.0, p.gate_grad_top, p.gate_grad_bot)?;
        unsafe {
            rt.PopAxisAlignedClip();
        }

        self.draw_app_icon(rt, cx + 30.0, cy + 32.0, 48.0, p)?;
        draw_text(rt, "RabbitControl\n桌面远控客户端", &self.fmt_title, d2d_rect(cx + 30.0, cy + 96.0, cx + left_w - 24.0, cy + 166.0), rgb(0xFF, 0xFF, 0xFF))?;
        draw_text(rt, "Direct3D 11 硬件渲染\nMedia Foundation 硬解", &self.fmt_small, d2d_rect(cx + 30.0, cy + 174.0, cx + left_w - 24.0, cy + 220.0), rgba(255, 255, 255, 0.84))?;

        let highlights = [
            "· mTLS 双向设备证书认证",
            "· P2P 直连与中继智能切换",
            "· 独立多窗口 · 原始比例视口",
        ];
        for (i, line) in highlights.iter().enumerate() {
            let hy = cy + 334.0 + (i as f32) * 28.0;
            draw_text(rt, line, &self.fmt_small, d2d_rect(cx + 30.0, hy, cx + left_w - 20.0, hy + 24.0), rgba(255, 255, 255, 0.90))?;
        }

        // Right form column
        let rx = cx + left_w + 32.0;
        let rw = card_w - left_w - 64.0;
        match model.gate_step {
            GateStep::Server => {
                draw_text(rt, "配置控制中心", &self.fmt_h2, d2d_rect(rx, cy + 44.0, rx + rw, cy + 72.0), p.text_primary)?;
                self.edit_slots.server = Some(self.draw_edit_frame(rt, "服务器地址", rx, cy + 90.0, rw, model.focused_edit == Some(EditField::Server), p)?);
                if !model.error_msg.is_empty() {
                    draw_text(rt, model.error_msg, &self.fmt_small, d2d_rect(rx, cy + 162.0, rx + rw, cy + 188.0), p.danger)?;
                } else if !model.status.is_empty() {
                    draw_text(rt, model.status, &self.fmt_small, d2d_rect(rx, cy + 162.0, rx + rw, cy + 188.0), p.online)?;
                }
                let pw = (rw - 12.0) * 0.42;
                self.draw_btn(rt, HitRegion::BtnProbeServer, if model.busy { "检测中..." } else { "检测连接" }, d2d_rect(rx, cy + 210.0, rx + pw, cy + 248.0), ButtonVariant::Secondary, model.hovered, model.pressed, p)?;
                self.draw_btn(rt, HitRegion::BtnConfirmServer, "下一步", d2d_rect(rx + pw + 12.0, cy + 210.0, rx + rw, cy + 248.0), ButtonVariant::Primary, model.hovered, model.pressed, p)?;
                self.draw_btn(rt, HitRegion::BtnClearCerts, "清理旧证书缓存", d2d_rect(rx, cy + 266.0, rx + rw, cy + 300.0), ButtonVariant::Ghost, model.hovered, model.pressed, p)?;
                self.draw_btn(rt, HitRegion::BtnEnterDirectConnect, "无服务器 · Tailscale / IP 直连 →", d2d_rect(rx, cy + 382.0, rx + rw, cy + 414.0), ButtonVariant::Ghost, model.hovered, model.pressed, p)?;
            }
            GateStep::Auth => {
                let bar = d2d_rect(rx, cy + 32.0, rx + rw, cy + 66.0);
                fill_rounded(rt, bar, 8.0, p.input_bg)?;
                stroke_rounded(rt, bar, 8.0, 1.0, p.divider)?;
                draw_text(rt, &format!("服务器：{}", model.server), &self.fmt_small, d2d_rect(bar.left + 12.0, bar.top, bar.right - 66.0, bar.bottom), p.text_primary)?;
                self.draw_btn(rt, HitRegion::LinkChangeServer, "修改", d2d_rect(bar.right - 60.0, bar.top + 3.0, bar.right - 4.0, bar.bottom - 3.0), ButtonVariant::Ghost, model.hovered, model.pressed, p)?;

                let tabs_bg = d2d_rect(rx, cy + 80.0, rx + rw, cy + 114.0);
                fill_rounded(rt, tabs_bg, 8.0, p.panel)?;
                let hw = (rw - 6.0) * 0.5;
                let t1 = d2d_rect(tabs_bg.left + 3.0, tabs_bg.top + 3.0, tabs_bg.left + 3.0 + hw, tabs_bg.bottom - 3.0);
                let t2 = d2d_rect(t1.right, tabs_bg.top + 3.0, tabs_bg.right - 3.0, tabs_bg.bottom - 3.0);
                self.draw_seg_tab(rt, HitRegion::TabLogin, "账号登录", t1, model.auth_tab == AuthTab::Login, p)?;
                self.draw_seg_tab(rt, HitRegion::TabRegister, "注册新账号", t2, model.auth_tab == AuthTab::Register, p)?;

                self.edit_slots.user = Some(self.draw_edit_frame(rt, "邮箱", rx, cy + 130.0, rw, model.focused_edit == Some(EditField::User), p)?);

                // Password field with embedded "显示/隐藏" toggle inside the right edge of the frame
                draw_text(rt, "密码", &self.fmt_small, d2d_rect(rx, cy + 202.0, rx + rw, cy + 220.0), p.text_secondary)?;
                let pass_box = d2d_rect(rx, cy + 224.0, rx + rw, cy + 260.0);
                let pass_focused = model.focused_edit == Some(EditField::Pass);
                fill_rounded(rt, pass_box, 8.0, p.input_bg)?;
                stroke_rounded(rt, pass_box, 8.0, if pass_focused { 1.5 } else { 1.0 }, if pass_focused { p.brand } else { p.stroke })?;
                self.edit_slots.pass = Some(EditSlot {
                    x: (pass_box.left + 10.0).round() as i32,
                    y: (pass_box.top + 6.0).round() as i32,
                    w: (rw - 72.0).max(40.0).round() as i32,
                    h: 24,
                });
                self.draw_btn(rt, HitRegion::BtnTogglePassEye, if model.show_password { "隐藏" } else { "显示" }, d2d_rect(pass_box.right - 56.0, pass_box.top + 4.0, pass_box.right - 4.0, pass_box.bottom - 4.0), ButtonVariant::Ghost, model.hovered, model.pressed, p)?;

                let msg_r = d2d_rect(rx, cy + 272.0, rx + rw, cy + 300.0);
                if !model.error_msg.is_empty() {
                    fill_rounded(rt, msg_r, 6.0, rgba(220, 38, 38, 0.12))?;
                    draw_text(rt, model.error_msg, &self.fmt_small, d2d_rect(msg_r.left + 10.0, msg_r.top, msg_r.right - 10.0, msg_r.bottom), p.danger)?;
                } else if !model.status.is_empty() {
                    fill_rounded(rt, msg_r, 6.0, p.brand_soft)?;
                    draw_text(rt, model.status, &self.fmt_small, d2d_rect(msg_r.left + 10.0, msg_r.top, msg_r.right - 10.0, msg_r.bottom), p.brand_soft_fg)?;
                }
                let submit_label = if model.busy {
                    if model.auth_tab == AuthTab::Login { "正在登录..." } else { "正在注册..." }
                } else if model.auth_tab == AuthTab::Login {
                    "登录工作区"
                } else {
                    "注册并登录"
                };
                self.draw_btn(rt, HitRegion::BtnLogin, submit_label, d2d_rect(rx, cy + 312.0, rx + rw, cy + 354.0), ButtonVariant::Primary, model.hovered, model.pressed, p)?;
                self.draw_btn(rt, HitRegion::BtnEnterDirectConnect, "无服务器 · Tailscale / IP 直连 →", d2d_rect(rx, cy + 382.0, rx + rw, cy + 414.0), ButtonVariant::Ghost, model.hovered, model.pressed, p)?;
            }
            GateStep::ChangePassword => {
                if !model.password_change_forced {
                    self.draw_btn(rt, HitRegion::BtnCancelChangePassword, "← 返回设置", d2d_rect(rx, cy + 22.0, rx + 106.0, cy + 48.0), ButtonVariant::Ghost, model.hovered, model.pressed, p)?;
                }
                let title_y = if model.password_change_forced { cy + 28.0 } else { cy + 52.0 };
                let title = if model.password_change_forced { "首次登录请修改密码" } else { "修改账号密码" };
                draw_text(rt, title, &self.fmt_h2, d2d_rect(rx, title_y, rx + rw, title_y + 28.0), p.text_primary)?;

                let f0 = title_y + 36.0;
                self.edit_slots.old_pass = Some(self.draw_edit_frame(rt, "当前密码", rx, f0, rw, model.focused_edit == Some(EditField::OldPass), p)?);
                self.edit_slots.new_pass = Some(self.draw_edit_frame(rt, "新密码", rx, f0 + 68.0, rw, model.focused_edit == Some(EditField::NewPass), p)?);
                self.edit_slots.confirm_pass = Some(self.draw_edit_frame(rt, "确认新密码", rx, f0 + 136.0, rw, model.focused_edit == Some(EditField::ConfirmPass), p)?);

                let msg_y = f0 + 206.0;
                let msg_r = d2d_rect(rx, msg_y, rx + rw, msg_y + 28.0);
                if !model.error_msg.is_empty() {
                    fill_rounded(rt, msg_r, 6.0, rgba(220, 38, 38, 0.12))?;
                    draw_text(rt, model.error_msg, &self.fmt_small, d2d_rect(msg_r.left + 10.0, msg_r.top, msg_r.right - 10.0, msg_r.bottom), p.danger)?;
                } else if !model.status.is_empty() {
                    fill_rounded(rt, msg_r, 6.0, p.brand_soft)?;
                    draw_text(rt, model.status, &self.fmt_small, d2d_rect(msg_r.left + 10.0, msg_r.top, msg_r.right - 10.0, msg_r.bottom), p.brand_soft_fg)?;
                }

                let btn_y = msg_y + 38.0;
                self.draw_btn(rt, HitRegion::BtnSubmitChangePassword, if model.busy { "正在修改..." } else { "确认修改密码" }, d2d_rect(rx, btn_y, rx + rw, btn_y + 40.0), ButtonVariant::Primary, model.hovered, model.pressed, p)?;
                if model.password_change_forced {
                    self.draw_btn(rt, HitRegion::BtnChangePasswordLogout, "切换账号 · 退出登录", d2d_rect(rx, cy + 394.0, rx + rw, cy + 424.0), ButtonVariant::Ghost, model.hovered, model.pressed, p)?;
                }
            }
            GateStep::DirectConnect => {
                self.draw_btn(rt, HitRegion::BtnBackToServerAuth, "← 返回服务器登录", d2d_rect(rx, cy + 26.0, rx + 132.0, cy + 54.0), ButtonVariant::Ghost, model.hovered, model.pressed, p)?;
                draw_text(rt, "Tailscale / IP 直连", &self.fmt_h2, d2d_rect(rx, cy + 62.0, rx + rw, cy + 90.0), p.text_primary)?;
                self.edit_slots.target_code = Some(self.draw_edit_frame(rt, "目标地址（如 100.x.y.z 或 100.x.y.z:9901）", rx, cy + 98.0, rw, model.focused_edit == Some(EditField::TargetCode), p)?);
                self.edit_slots.target_pass = Some(self.draw_edit_frame(rt, "访问密码（可选）", rx, cy + 168.0, rw, model.focused_edit == Some(EditField::TargetPass), p)?);

                if !model.error_msg.is_empty() {
                    draw_text(rt, model.error_msg, &self.fmt_small, d2d_rect(rx, cy + 236.0, rx + rw, cy + 258.0), p.danger)?;
                } else if !model.status.is_empty() {
                    draw_text(rt, model.status, &self.fmt_small, d2d_rect(rx, cy + 236.0, rx + rw, cy + 258.0), p.text_secondary)?;
                }

                let watch_w = 96.0_f32;
                self.draw_btn(rt, HitRegion::BtnDirectConnectWatchOnly, "仅观看", d2d_rect(rx, cy + 268.0, rx + watch_w, cy + 308.0), ButtonVariant::Secondary, model.hovered, model.pressed, p)?;
                self.draw_btn(rt, HitRegion::BtnDirectConnect, "连接远程桌面", d2d_rect(rx + watch_w + 10.0, cy + 268.0, rx + rw, cy + 308.0), ButtonVariant::Primary, model.hovered, model.pressed, p)?;

                draw_text(rt, "独立工具直连（无需进入桌面）", &self.fmt_small, d2d_rect(rx, cy + 324.0, rx + rw, cy + 344.0), p.text_secondary)?;
                let tw = (rw - 16.0) / 3.0;
                self.draw_btn(rt, HitRegion::BtnDirectToolFiles, "文件", d2d_rect(rx, cy + 350.0, rx + tw, cy + 384.0), ButtonVariant::Secondary, model.hovered, model.pressed, p)?;
                self.draw_btn(rt, HitRegion::BtnDirectToolTerminal, "终端", d2d_rect(rx + tw + 8.0, cy + 350.0, rx + tw * 2.0 + 8.0, cy + 384.0), ButtonVariant::Secondary, model.hovered, model.pressed, p)?;
                self.draw_btn(rt, HitRegion::BtnDirectToolPortForward, "端口", d2d_rect(rx + tw * 2.0 + 16.0, cy + 350.0, rx + rw, cy + 384.0), ButtonVariant::Secondary, model.hovered, model.pressed, p)?;
            }
        }
        Ok(())
    }

    fn render_main_console(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        fw: f32,
        fh: f32,
        model: &UiRenderModel<'_>,
        p: &Palette,
    ) -> windows::core::Result<()> {
        // Top header bar (58dp): brand on left, lock + settings gear + window controls on right
        let top_h = 58.0_f32;
        fill_rect(rt, d2d_rect(0.0, 0.0, fw, top_h), p.card)?;
        fill_rect(rt, d2d_rect(0.0, top_h - 1.0, fw, top_h), p.divider)?;

        self.zones.push(RectZone {
            id: HitRegion::NavDevices,
            rect: d2d_rect(16.0, 10.0, 184.0, 48.0),
        });
        self.draw_app_icon(rt, 20.0, 15.0, 28.0, p)?;
        draw_text(rt, "RabbitControl", &self.fmt_h2, d2d_rect(56.0, 14.0, 180.0, 44.0), p.text_primary)?;

        // Right actions: lock + settings gear icon + custom window controls
        let wc_start = self.draw_window_controls(rt, fw, model, p)?;
        let mut rx = wc_start - 12.0;
        if model.prefs.lock_pin_hash.is_some() {
            self.draw_btn(rt, HitRegion::BtnLockNow, "锁定", d2d_rect(rx - 52.0, 13.0, rx, 45.0), ButtonVariant::Secondary, model.hovered, model.pressed, p)?;
            rx -= 60.0;
        }
        self.draw_settings_icon_btn(rt, d2d_rect(rx - 32.0, 13.0, rx, 45.0), model, p)?;

        // Main content area
        let content_x = 26.0_f32;
        let content_w = (fw - 52.0).max(400.0);
        let content_y = top_h + 18.0;
        let content_bottom = fh - 34.0;

        match model.tab {
            NavTab::Devices => self.render_devices_tab(rt, content_x, content_y, content_w, content_bottom, model, p)?,
            NavTab::Connect | NavTab::Settings => self.render_settings_tab(rt, content_x, content_y, content_w, content_bottom, model, p)?,
        }

        // Single footer status bar (signaling dot + connection & action feedback)
        fill_rect(rt, d2d_rect(0.0, fh - 28.0, fw, fh), p.panel)?;
        fill_rect(rt, d2d_rect(0.0, fh - 28.0, fw, fh - 27.0), p.divider)?;
        let dot_col = if !model.error_msg.is_empty() {
            p.danger
        } else if model.signal_online {
            p.online
        } else {
            p.offline
        };
        fill_rounded(rt, d2d_rect(26.0, fh - 17.5, 33.0, fh - 10.5), 3.5, dot_col)?;
        let foot_msg = if !model.error_msg.is_empty() {
            model.error_msg
        } else if !model.status.is_empty() {
            model.status
        } else {
            "就绪"
        };
        let foot_col = if !model.error_msg.is_empty() { p.danger } else { p.text_secondary };
        draw_text(rt, foot_msg, &self.fmt_small, d2d_rect(41.0, fh - 27.0, fw - 26.0, fh), foot_col)?;
        Ok(())
    }

    fn render_devices_tab(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        x: f32,
        y: f32,
        w: f32,
        fh: f32,
        model: &UiRenderModel<'_>,
        p: &Palette,
    ) -> windows::core::Result<()> {
        // Ultra-clean header: zero input boxes, just title + count + "只看在线" toggle + "刷新"
        let is_local_dev = |d: &&DeviceItem| -> bool {
            (!model.local_device_id.is_empty() && d.device_id == model.local_device_id)
                || (!model.local_code.is_empty() && d.formatted_id == model.local_code)
        };
        let remote_total = model.devices.iter().filter(|d| !is_local_dev(d)).count();
        let online_cnt = model.devices.iter().filter(|d| !is_local_dev(d) && d.online).count();
        let online_only = model.filter == DeviceFilter::OnlineOnly;

        draw_text(rt, "我的设备", &self.fmt_title, d2d_rect(x, y, x + 104.0, y + 36.0), p.text_primary)?;
        let chip_w = if online_only { 116.0 } else { 104.0 };
        let cnt_chip = d2d_rect(x + 106.0, y + 7.0, x + 106.0 + chip_w, y + 31.0);
        self.zones.push(RectZone { id: HitRegion::ToggleOnlineOnly, rect: cnt_chip });
        let chip_hov = model.hovered == Some(HitRegion::ToggleOnlineOnly);
        let chip_bg = if online_only {
            p.brand_soft
        } else if chip_hov {
            p.hover
        } else {
            p.panel
        };
        let chip_fg = if online_only {
            p.brand_soft_fg
        } else if chip_hov {
            p.text_primary
        } else {
            p.text_secondary
        };
        let chip_txt = if online_only {
            format!("仅在线 · {online_cnt}/{remote_total}")
        } else {
            format!("{remote_total} 台 · {online_cnt} 在线")
        };
        fill_rounded(rt, cnt_chip, 12.0, chip_bg)?;
        if online_only || chip_hov {
            stroke_rounded(rt, cnt_chip, 12.0, 1.0, if online_only { p.stroke_hi } else { p.stroke })?;
        }
        draw_text(rt, &chip_txt, &self.fmt_small_center, cnt_chip, chip_fg)?;

        self.draw_refresh_icon_btn(rt, d2d_rect(x + w - 34.0, y + 2.0, x + w, y + 34.0), model, p)?;

        let visible: Vec<(usize, &DeviceItem)> = model
            .devices
            .iter()
            .enumerate()
            .filter(|(_, d)| !is_local_dev(d) && (!online_only || d.online))
            .collect();

        let list_top = y + 50.0;
        if visible.is_empty() {
            let empty_card = d2d_rect(x, list_top, x + w, list_top + 96.0);
            draw_card_surface(rt, empty_card, 12.0, p)?;
            draw_text(rt, "暂无匹配的设备 — 请确认其他设备已登录同一账号，或点击右上角「刷新」", &self.fmt_body, d2d_rect(empty_card.left + 20.0, empty_card.top, empty_card.right - 20.0, empty_card.bottom), p.text_secondary)?;
            return Ok(());
        }

        let has_detail = model.selected_device_id.is_some();
        let list_w = w;
        let two_cols = list_w >= 680.0;
        let col_gap = 14.0_f32;
        let card_w = if two_cols { (list_w - col_gap) * 0.5 } else { list_w };
        let card_h = 128.0_f32;
        let row_gap = 14.0_f32;
        let rows = if two_cols { visible.len().div_ceil(2) } else { visible.len() };
        let total_h = (rows as f32) * (card_h + row_gap);
        let list_bottom = if has_detail { fh - 74.0 } else { fh - 8.0 };
        let view_h = (list_bottom - list_top).max(120.0);
        self.max_scroll = (total_h - view_h).max(0.0);
        let scroll = model.scroll_devices.clamp(0.0, self.max_scroll);

        let clip_r = d2d_rect(x - 2.0, list_top - 2.0, x + list_w + 4.0, list_bottom);
        unsafe {
            rt.PushAxisAlignedClip(&clip_r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }

        for (pos, (idx, dev)) in visible.iter().enumerate() {
            let col = if two_cols { pos % 2 } else { 0 };
            let row = if two_cols { pos / 2 } else { pos };
            let cx = x + (col as f32) * (card_w + col_gap);
            let cy = list_top + (row as f32) * (card_h + row_gap) - scroll;
            if cy + card_h < list_top || cy > fh {
                continue;
            }
            let is_local = (!model.local_device_id.is_empty() && dev.device_id == model.local_device_id)
                || (!model.local_code.is_empty() && dev.formatted_id == model.local_code);

            let card = d2d_rect(cx, cy, cx + card_w, cy + card_h);
            self.zones.push(RectZone { id: HitRegion::BtnDeviceSelect(*idx), rect: card });
            let is_selected = model.selected_device_id == Some(dev.device_id.as_str());
            let is_card_hover = model.hovered == Some(HitRegion::BtnDeviceSelect(*idx));
            fill_rounded(rt, card, 12.0, if is_selected || is_card_hover { p.card_hover } else { p.card })?;
            stroke_rounded(
                rt,
                card,
                12.0,
                if is_selected { 1.5 } else { 1.0 },
                if is_selected { p.brand } else if is_card_hover { p.stroke_hi } else { p.stroke },
            )?;

            // Row 1: Official OS vector logo + device name (no top-right OS badge)
            self.draw_os_logo(rt, &dev.os, dev.online, card.left + 16.0, card.top + 15.0, 18.0, model.prefs.theme, p)?;
            draw_text(rt, &dev.name, &self.fmt_h2, d2d_rect(card.left + 40.0, card.top + 12.0, card.right - 16.0, card.top + 36.0), p.text_primary)?;

            // Row 2: 9-digit code + hardware summary
            draw_text(rt, &dev.formatted_id, &self.fmt_small, d2d_rect(card.left + 18.0, card.top + 42.0, card.right - 18.0, card.top + 60.0), p.brand)?;
            let hw_txt = if dev.hardware_summary.is_empty() { "标准桌面节点" } else { &dev.hardware_summary };
            draw_text(rt, hw_txt, &self.fmt_small, d2d_rect(card.left + 18.0, card.top + 62.0, card.right - 18.0, card.top + 82.0), p.text_secondary)?;

            // Footer: Status + Remote Desktop
            fill_rect(rt, d2d_rect(card.left + 18.0, card.top + 86.0, card.right - 18.0, card.top + 87.0), p.divider)?;
            draw_text(rt, if dev.online { "在线 · 可连接" } else { "离线" }, &self.fmt_small, d2d_rect(card.left + 18.0, card.top + 92.0, card.right - 110.0, card.bottom - 8.0), if dev.online { p.online } else { p.text_secondary })?;
            self.draw_btn(rt, HitRegion::BtnDeviceConnect(*idx), "远程桌面", d2d_rect(card.right - 98.0, card.top + 92.0, card.right - 16.0, card.bottom - 10.0), if dev.online { ButtonVariant::Primary } else { ButtonVariant::Muted }, model.hovered, model.pressed, p)?;
        }

        unsafe {
            rt.PopAxisAlignedClip();
        }
        draw_subtle_scrollbar(
            rt,
            x + list_w + 7.0,
            list_top,
            list_bottom,
            scroll,
            self.max_scroll,
            view_h,
            total_h,
            model.prefs.theme,
        )?;

        // Option C: Floating Bottom Action Dock when a device is selected
        if let Some(sel_id) = model.selected_device_id {
            if let Some((sel_idx, dev)) = model.devices.iter().enumerate().find(|(_, d)| d.device_id == sel_id) {
                let dock = d2d_rect(x, fh - 66.0, x + w, fh - 6.0);
                fill_rounded(rt, d2d_rect(dock.left, dock.top + 2.0, dock.right, dock.bottom + 3.0), 12.0, p.shadow)?;
                fill_rounded(rt, dock, 12.0, p.card)?;
                stroke_rounded(rt, dock, 12.0, 1.2, p.stroke_hi)?;

                // Left: OS logo + device name (or inline rename) + summary
                self.draw_os_logo(rt, &dev.os, dev.online, dock.left + 14.0, dock.top + 13.0, 18.0, model.prefs.theme, p)?;
                let is_renaming = model.renaming_device_id == Some(dev.device_id.as_str());
                let reserve_right = if !dev.online && dev.wol_capable { 412.0 } else { 330.0 };
                let info_right = (dock.right - reserve_right).max(dock.left + 160.0);
                if is_renaming {
                    let rename_w = (info_right - (dock.left + 152.0)).max(90.0);
                    let r_box = d2d_rect(dock.left + 38.0, dock.top + 12.0, dock.left + 38.0 + rename_w, dock.top + 46.0);
                    fill_rounded(rt, r_box, 7.0, p.input_bg)?;
                    stroke_rounded(rt, r_box, 7.0, 1.4, p.brand)?;
                    self.edit_slots.rename_device = Some(EditSlot {
                        x: (r_box.left + 8.0).round() as i32,
                        y: (r_box.top + 5.0).round() as i32,
                        w: (rename_w - 16.0).max(40.0).round() as i32,
                        h: 24,
                    });
                    self.draw_btn(rt, HitRegion::BtnSaveRename, "保存", d2d_rect(r_box.right + 6.0, dock.top + 13.0, r_box.right + 54.0, dock.top + 45.0), ButtonVariant::Primary, model.hovered, model.pressed, p)?;
                    self.draw_btn(rt, HitRegion::BtnCancelRename, "取消", d2d_rect(r_box.right + 60.0, dock.top + 13.0, r_box.right + 108.0, dock.top + 45.0), ButtonVariant::Ghost, model.hovered, model.pressed, p)?;
                } else {
                    let name_left = dock.left + 38.0;
                    let max_name_w = (info_right - name_left - 32.0).max(60.0);
                    let wide_name: Vec<u16> = dev.name.encode_utf16().collect();
                    let measured_w = unsafe {
                        self.dwrite
                            .CreateTextLayout(&wide_name, &self.fmt_h2, max_name_w, 24.0)
                            .ok()
                            .and_then(|layout| {
                                let mut m = std::mem::zeroed();
                                layout.GetMetrics(&mut m).ok().map(|_| m.widthIncludingTrailingWhitespace)
                            })
                    }
                    .unwrap_or(max_name_w)
                    .min(max_name_w);
                    let name_right = name_left + measured_w;
                    draw_text(rt, &dev.name, &self.fmt_h2, d2d_rect(name_left, dock.top + 8.0, name_right + 2.0, dock.top + 32.0), p.text_primary)?;
                    self.draw_rename_icon_btn(rt, d2d_rect(name_right + 6.0, dock.top + 8.0, name_right + 30.0, dock.top + 32.0), model.hovered, model.pressed, p)?;
                    let hw_txt = if dev.hardware_summary.is_empty() { "标准桌面节点" } else { &dev.hardware_summary };
                    let sub_txt = format!("{} · {}", dev.formatted_id, hw_txt);
                    draw_text(rt, &sub_txt, &self.fmt_small_ellipsis, d2d_rect(dock.left + 38.0, dock.top + 32.0, info_right, dock.bottom - 8.0), p.text_secondary)?;
                }

                // Right: [文件] [终端] [端口] [仅观看] [唤醒?] [×]
                let by = dock.top + 14.0;
                let bh = 32.0_f32;
                let mut bx = dock.right - 14.0;
                self.draw_btn(rt, HitRegion::BtnCloseDetail, "×", d2d_rect(bx - 30.0, by, bx, by + bh), ButtonVariant::Ghost, model.hovered, model.pressed, p)?;
                bx -= 38.0;
                if !dev.online && dev.wol_capable {
                    self.draw_btn(rt, HitRegion::BtnWolDevice, "远程开机", d2d_rect(bx - 74.0, by, bx, by + bh), ButtonVariant::Secondary, model.hovered, model.pressed, p)?;
                    bx -= 82.0;
                }
                self.draw_btn(rt, HitRegion::BtnDeviceWatchOnly(sel_idx), "仅观看", d2d_rect(bx - 68.0, by, bx, by + bh), if dev.online { ButtonVariant::Secondary } else { ButtonVariant::Muted }, model.hovered, model.pressed, p)?;
                bx -= 76.0;
                self.draw_btn(rt, HitRegion::BtnToolPortForward, "端口", d2d_rect(bx - 54.0, by, bx, by + bh), if dev.online { ButtonVariant::Secondary } else { ButtonVariant::Muted }, model.hovered, model.pressed, p)?;
                bx -= 60.0;
                self.draw_btn(rt, HitRegion::BtnToolTerminal, "终端", d2d_rect(bx - 54.0, by, bx, by + bh), if dev.online { ButtonVariant::Secondary } else { ButtonVariant::Muted }, model.hovered, model.pressed, p)?;
                bx -= 60.0;
                self.draw_btn(rt, HitRegion::BtnToolFiles, "文件", d2d_rect(bx - 54.0, by, bx, by + bh), if dev.online { ButtonVariant::Secondary } else { ButtonVariant::Muted }, model.hovered, model.pressed, p)?;
            }
        }
        Ok(())
    }

    fn render_settings_tab(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        x: f32,
        y: f32,
        w: f32,
        fh: f32,
        model: &UiRenderModel<'_>,
        p: &Palette,
    ) -> windows::core::Result<()> {
        let box_w = w.min(860.0);
        let sx = x + ((w - box_w) * 0.5).max(0.0);
        let col_w = (box_w - 18.0) * 0.5;
        let has_recent = !model.prefs.recent_codes.is_empty();
        let assist_h = 348.0_f32;
        let recent_h = if has_recent { 70.0_f32 } else { 0.0_f32 };
        let lan_h = 70.0_f32;
        let mid_h = 368.0_f32;
        let env_h = 144.0_f32;
        let total_h = 48.0 + assist_h + recent_h + lan_h + 18.0 + mid_h + 18.0 + env_h + 16.0;
        let view_h = (fh - y - 8.0).max(120.0);
        self.max_scroll = (total_h - view_h).max(0.0);
        let scroll = model.scroll_settings.clamp(0.0, self.max_scroll);

        let clip_r = d2d_rect(x - 4.0, y - 4.0, x + w + 10.0, fh);
        unsafe {
            rt.PushAxisAlignedClip(&clip_r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }

        let top_y = y - scroll;
        // Header row: Title
        draw_text(rt, "设置与远程协助", &self.fmt_title, d2d_rect(sx, top_y - 2.0, sx + box_w, top_y + 34.0), p.text_primary)?;

        // Section 1: Remote Assistance (Host code + Connect to partner)
        let ay = top_y + 46.0;
        let c_host = d2d_rect(sx, ay, sx + col_w, ay + assist_h);
        draw_card_surface(rt, c_host, 12.0, p)?;
        let tag1 = d2d_rect(c_host.left + 24.0, c_host.top + 22.0, c_host.left + 106.0, c_host.top + 46.0);
        fill_rounded(rt, tag1, 6.0, p.brand_soft)?;
        draw_text(rt, "本机被控端", &self.fmt_small_center, tag1, p.brand_soft_fg)?;

        let host_pill = d2d_rect(c_host.right - 102.0, c_host.top + 22.0, c_host.right - 24.0, c_host.top + 46.0);
        fill_rounded(rt, host_pill, 6.0, if model.host_allow_remote { p.pill_ok_bg } else { p.panel })?;
        draw_text(
            rt,
            if model.host_allow_remote { "可被连接" } else { "未开启" },
            &self.fmt_small_center,
            host_pill,
            if model.host_allow_remote { p.pill_ok_fg } else { p.text_secondary },
        )?;
        let code_disp = if model.local_code.is_empty() { "未分配识别码" } else { model.local_code };
        draw_text(rt, code_disp, &self.fmt_mono, d2d_rect(c_host.left + 24.0, c_host.top + 60.0, c_host.right - 24.0, c_host.top + 100.0), p.brand)?;

        let hp_slot = self.draw_edit_frame(rt, "被控访问密码（可选）", c_host.left + 24.0, c_host.top + 104.0, col_w - 148.0, model.focused_edit == Some(EditField::HostPass), p)?;
        if c_host.top + 124.0 >= y && c_host.top + 164.0 <= fh {
            self.edit_slots.host_pass = Some(hp_slot);
        }
        self.draw_btn(rt, HitRegion::BtnSaveHostPass, "设密", d2d_rect(c_host.right - 118.0, c_host.top + 126.0, c_host.right - 72.0, c_host.top + 162.0), ButtonVariant::Secondary, model.hovered, model.pressed, p)?;
        self.draw_btn(rt, HitRegion::BtnClearHostPass, "清空", d2d_rect(c_host.right - 68.0, c_host.top + 126.0, c_host.right - 24.0, c_host.top + 162.0), ButtonVariant::Ghost, model.hovered, model.pressed, p)?;

        let appr_y = c_host.top + 174.0;
        draw_text(rt, "协助审批", &self.fmt_small, d2d_rect(c_host.left + 24.0, appr_y, c_host.left + 96.0, appr_y + 28.0), p.text_secondary)?;
        self.draw_btn(rt, HitRegion::BtnToggleRequireApproval, if model.prefs.host_require_approval { "需人工审批" } else { "自动放行" }, d2d_rect(c_host.left + 96.0, appr_y - 2.0, c_host.left + 196.0, appr_y + 28.0), ButtonVariant::Secondary, model.hovered, model.pressed, p)?;
        if model.active_controllers_count > 0 {
            draw_text(rt, &format!("在线控制端: {}", model.active_controllers_count), &self.fmt_small, d2d_rect(c_host.left + 206.0, appr_y, c_host.right - 82.0, appr_y + 28.0), p.online)?;
            self.draw_btn(rt, HitRegion::BtnDisconnectControllers, "踢出", d2d_rect(c_host.right - 78.0, appr_y - 2.0, c_host.right - 24.0, appr_y + 28.0), ButtonVariant::Danger, model.hovered, model.pressed, p)?;
        }

        let bw = (col_w - 58.0) * 0.5;
        self.draw_btn(rt, HitRegion::BtnCopyLocalCode, "复制识别码", d2d_rect(c_host.left + 24.0, c_host.bottom - 58.0, c_host.left + 24.0 + bw, c_host.bottom - 20.0), ButtonVariant::Secondary, model.hovered, model.pressed, p)?;
        self.draw_btn(rt, HitRegion::ToggleHostAllow, if model.host_allow_remote { "关闭被控" } else { "开启被控" }, d2d_rect(c_host.left + 34.0 + bw, c_host.bottom - 58.0, c_host.right - 24.0, c_host.bottom - 20.0), if model.host_allow_remote { ButtonVariant::Success } else { ButtonVariant::Primary }, model.hovered, model.pressed, p)?;

        let c_conn = d2d_rect(sx + col_w + 18.0, ay, sx + box_w, ay + assist_h);
        draw_card_surface(rt, c_conn, 12.0, p)?;
        let tag2 = d2d_rect(c_conn.left + 24.0, c_conn.top + 22.0, c_conn.left + 106.0, c_conn.top + 46.0);
        fill_rounded(rt, tag2, 6.0, p.brand_soft)?;
        draw_text(rt, "远程协助连接", &self.fmt_small_center, tag2, p.brand_soft_fg)?;

        let code_slot = self.draw_edit_frame(rt, "伙伴 9 位识别码", c_conn.left + 24.0, c_conn.top + 60.0, col_w - 48.0, model.focused_edit == Some(EditField::TargetCode), p)?;
        if c_conn.top + 80.0 >= y && c_conn.top + 120.0 <= fh {
            self.edit_slots.target_code = Some(code_slot);
        }
        let pass_slot = self.draw_edit_frame(rt, "访问密码（可选）", c_conn.left + 24.0, c_conn.top + 130.0, col_w - 48.0, model.focused_edit == Some(EditField::TargetPass), p)?;
        if c_conn.top + 150.0 >= y && c_conn.top + 190.0 <= fh {
            self.edit_slots.target_pass = Some(pass_slot);
        }
        self.draw_btn(rt, HitRegion::BtnConnect, if model.busy { "正在建连..." } else { "连接远程桌面" }, d2d_rect(c_conn.left + 24.0, c_conn.bottom - 62.0, c_conn.right - 24.0, c_conn.bottom - 22.0), ButtonVariant::Primary, model.hovered, model.pressed, p)?;

        if has_recent {
            let ry = c_host.bottom + 14.0;
            let rec_card = d2d_rect(sx, ry, sx + box_w, ry + 52.0);
            draw_card_surface(rt, rec_card, 10.0, p)?;
            draw_text(rt, "最近连接", &self.fmt_small, d2d_rect(rec_card.left + 18.0, ry + 16.0, rec_card.left + 84.0, ry + 38.0), p.text_secondary)?;
            let mut rx = rec_card.left + 90.0;
            for (i, code) in model.prefs.recent_codes.iter().take(5).enumerate() {
                if rx + 114.0 > rec_card.right - 14.0 {
                    break;
                }
                self.draw_btn(rt, HitRegion::BtnQuickRecentCode(i), code, d2d_rect(rx, ry + 11.0, rx + 106.0, ry + 41.0), ButtonVariant::Secondary, model.hovered, model.pressed, p)?;
                rx += 116.0;
            }
        }

        // LAN Discovery bar
        let lan_y = c_host.bottom + recent_h + 14.0;
        let lan_card = d2d_rect(sx, lan_y, sx + box_w, lan_y + 52.0);
        draw_card_surface(rt, lan_card, 10.0, p)?;
        draw_text(rt, "局域网发现", &self.fmt_small, d2d_rect(lan_card.left + 18.0, lan_y + 16.0, lan_card.left + 92.0, lan_y + 38.0), p.text_secondary)?;
        if model.lan_peers.is_empty() {
            draw_text(rt, "暂未发现局域网内其他 RabbitControl 设备", &self.fmt_small, d2d_rect(lan_card.left + 98.0, lan_y + 16.0, lan_card.right - 90.0, lan_y + 38.0), p.text_secondary)?;
        } else {
            let mut lx = lan_card.left + 98.0;
            for (i, peer) in model.lan_peers.iter().take(4).enumerate() {
                if lx + 150.0 > lan_card.right - 90.0 {
                    break;
                }
                let lbl = format!("{} ({})", peer.name, peer.addr);
                self.draw_btn(rt, HitRegion::BtnLanConnect(i), &lbl, d2d_rect(lx, lan_y + 11.0, lx + 144.0, lan_y + 41.0), ButtonVariant::Secondary, model.hovered, model.pressed, p)?;
                lx += 152.0;
            }
        }
        self.draw_btn(rt, HitRegion::BtnRefreshLan, "刷新", d2d_rect(lan_card.right - 78.0, lan_y + 11.0, lan_card.right - 16.0, lan_y + 41.0), ButtonVariant::Ghost, model.hovered, model.pressed, p)?;

        // Section 2: Appearance, Transport & Codec | Security & Account
        let mid_y = ay + assist_h + recent_h + lan_h + 18.0;
        let c1 = d2d_rect(sx, mid_y, sx + col_w, mid_y + mid_h);
        draw_card_surface(rt, c1, 12.0, p)?;
        draw_text(rt, "外观、网络与传输", &self.fmt_h2, d2d_rect(c1.left + 22.0, c1.top + 18.0, c1.right - 22.0, c1.top + 42.0), p.text_primary)?;

        let r0_y = c1.top + 58.0;
        draw_text(rt, "界面主题", &self.fmt_small, d2d_rect(c1.left + 22.0, r0_y, c1.left + 100.0, r0_y + 28.0), p.text_secondary)?;
        draw_text(rt, if model.prefs.theme == ThemeMode::Dark { "深色模式" } else { "浅色模式" }, &self.fmt_body, d2d_rect(c1.left + 96.0, r0_y - 1.0, c1.right - 108.0, r0_y + 28.0), p.text_primary)?;
        self.draw_btn(rt, HitRegion::BtnToggleTheme, if model.prefs.theme == ThemeMode::Dark { "切浅色" } else { "切深色" }, d2d_rect(c1.right - 98.0, r0_y - 3.0, c1.right - 22.0, r0_y + 29.0), ButtonVariant::Secondary, model.hovered, model.pressed, p)?;

        let row1_y = c1.top + 108.0;
        draw_text(rt, "连接策略", &self.fmt_small, d2d_rect(c1.left + 22.0, row1_y, c1.left + 100.0, row1_y + 28.0), p.text_secondary)?;
        draw_text(rt, model.strategy.label(), &self.fmt_body, d2d_rect(c1.left + 96.0, row1_y - 1.0, c1.right - 108.0, row1_y + 28.0), p.text_primary)?;
        self.draw_btn(rt, HitRegion::BtnCycleStrategy, "切换", d2d_rect(c1.right - 98.0, row1_y - 3.0, c1.right - 22.0, row1_y + 29.0), ButtonVariant::Secondary, model.hovered, model.pressed, p)?;

        let row2_y = c1.top + 158.0;
        draw_text(rt, "视频编码", &self.fmt_small, d2d_rect(c1.left + 22.0, row2_y, c1.left + 100.0, row2_y + 28.0), p.text_secondary)?;
        draw_text(rt, model.codec_pref.label(), &self.fmt_body, d2d_rect(c1.left + 96.0, row2_y - 1.0, c1.right - 108.0, row2_y + 28.0), p.text_primary)?;
        self.draw_btn(rt, HitRegion::BtnCycleCodec, "切换", d2d_rect(c1.right - 98.0, row2_y - 3.0, c1.right - 22.0, row2_y + 29.0), ButtonVariant::Secondary, model.hovered, model.pressed, p)?;

        let row3_y = c1.top + 208.0;
        draw_text(rt, "开机自启", &self.fmt_small, d2d_rect(c1.left + 22.0, row3_y, c1.left + 100.0, row3_y + 28.0), p.text_secondary)?;
        draw_text(rt, if model.prefs.autostart { "已开启" } else { "未开启" }, &self.fmt_body, d2d_rect(c1.left + 96.0, row3_y - 1.0, c1.right - 108.0, row3_y + 28.0), p.text_primary)?;
        self.draw_btn(rt, HitRegion::BtnToggleAutostart, if model.prefs.autostart { "关闭" } else { "开启" }, d2d_rect(c1.right - 98.0, row3_y - 3.0, c1.right - 22.0, row3_y + 29.0), ButtonVariant::Secondary, model.hovered, model.pressed, p)?;

        let row4_y = c1.top + 258.0;
        draw_text(rt, "UPnP 映射", &self.fmt_small, d2d_rect(c1.left + 22.0, row4_y, c1.left + 100.0, row4_y + 28.0), p.text_secondary)?;
        draw_text(rt, if model.prefs.upnp_enabled { "已开启" } else { "已关闭" }, &self.fmt_body, d2d_rect(c1.left + 96.0, row4_y - 1.0, c1.right - 108.0, row4_y + 28.0), p.text_primary)?;
        self.draw_btn(rt, HitRegion::BtnToggleUpnp, if model.prefs.upnp_enabled { "关闭" } else { "开启" }, d2d_rect(c1.right - 98.0, row4_y - 3.0, c1.right - 22.0, row4_y + 29.0), ButtonVariant::Secondary, model.hovered, model.pressed, p)?;

        let row5_y = c1.top + 308.0;
        draw_text(rt, "接收目录", &self.fmt_small, d2d_rect(c1.left + 22.0, row5_y, c1.left + 100.0, row5_y + 28.0), p.text_secondary)?;
        let dir_label = if model.prefs.file_transfer_dir.is_empty() { "默认下载目录" } else { &model.prefs.file_transfer_dir };
        draw_text(rt, dir_label, &self.fmt_small_ellipsis, d2d_rect(c1.left + 96.0, row5_y, c1.right - 108.0, row5_y + 28.0), p.text_primary)?;
        self.draw_btn(rt, HitRegion::BtnPickTransferDir, "选择", d2d_rect(c1.right - 98.0, row5_y - 3.0, c1.right - 22.0, row5_y + 29.0), ButtonVariant::Secondary, model.hovered, model.pressed, p)?;

        let c2 = d2d_rect(sx + col_w + 18.0, mid_y, sx + box_w, mid_y + mid_h);
        draw_card_surface(rt, c2, 12.0, p)?;
        draw_text(rt, "安全、代理与账号", &self.fmt_h2, d2d_rect(c2.left + 22.0, c2.top + 18.0, c2.right - 22.0, c2.top + 42.0), p.text_primary)?;
        let pin_slot = self.draw_edit_frame(rt, "锁屏安全密钥", c2.left + 22.0, c2.top + 54.0, col_w - 44.0, model.focused_edit == Some(EditField::LockPin), p)?;
        if c2.top + 74.0 >= y && c2.top + 114.0 <= fh {
            self.edit_slots.lock_pin = Some(pin_slot);
        }

        let proxy_slot = self.draw_edit_frame(rt, "网络代理 (如 socks5://127.0.0.1:7890)", c2.left + 22.0, c2.top + 120.0, col_w - 116.0, model.focused_edit == Some(EditField::ProxyUrl), p)?;
        if c2.top + 140.0 >= y && c2.top + 180.0 <= fh {
            self.edit_slots.proxy_url = Some(proxy_slot);
        }
        self.draw_btn(rt, HitRegion::BtnSaveProxy, "应用", d2d_rect(c2.right - 88.0, c2.top + 142.0, c2.right - 22.0, c2.top + 178.0), ButtonVariant::Secondary, model.hovered, model.pressed, p)?;

        let priv_y = c2.top + 194.0;
        draw_text(rt, "自定义隐私屏", &self.fmt_small, d2d_rect(c2.left + 22.0, priv_y, c2.left + 110.0, priv_y + 28.0), p.text_secondary)?;
        self.draw_btn(rt, HitRegion::BtnPickPrivacyImage, if model.prefs.privacy_custom_image_path.is_empty() { "选择图片" } else { "更换图片" }, d2d_rect(c2.right - 166.0, priv_y - 2.0, c2.right - 84.0, priv_y + 28.0), ButtonVariant::Secondary, model.hovered, model.pressed, p)?;
        self.draw_btn(rt, HitRegion::BtnClearPrivacyImage, "恢复默认", d2d_rect(c2.right - 78.0, priv_y - 2.0, c2.right - 22.0, priv_y + 28.0), ButtonVariant::Ghost, model.hovered, model.pressed, p)?;

        let sec_bw = (col_w - 54.0) * 0.5;
        self.draw_btn(rt, HitRegion::BtnOpenChangePassword, "修改密码", d2d_rect(c2.left + 22.0, c2.top + 244.0, c2.left + 22.0 + sec_bw, c2.top + 278.0), ButtonVariant::Secondary, model.hovered, model.pressed, p)?;
        self.draw_btn(rt, HitRegion::BtnClearCerts, "清理旧证书", d2d_rect(c2.left + 32.0 + sec_bw, c2.top + 244.0, c2.right - 22.0, c2.top + 278.0), ButtonVariant::Secondary, model.hovered, model.pressed, p)?;
        self.draw_btn(rt, HitRegion::BtnSetLockPin, "保存密钥", d2d_rect(c2.left + 22.0, c2.bottom - 54.0, c2.left + 122.0, c2.bottom - 18.0), ButtonVariant::Primary, model.hovered, model.pressed, p)?;
        self.draw_btn(rt, HitRegion::BtnLogout, "退出登录", d2d_rect(c2.right - 122.0, c2.bottom - 54.0, c2.right - 22.0, c2.bottom - 18.0), ButtonVariant::Danger, model.hovered, model.pressed, p)?;

        // Section 3: Environment
        let c3 = d2d_rect(sx, mid_y + mid_h + 18.0, sx + box_w, mid_y + mid_h + 18.0 + env_h);
        draw_card_surface(rt, c3, 12.0, p)?;
        draw_text(rt, "本机运行环境", &self.fmt_h2, d2d_rect(c3.left + 22.0, c3.top + 16.0, c3.right - 22.0, c3.top + 40.0), p.text_primary)?;
        let rows = [
            ("登录账号", model.account_email.to_string(), "硬件解码", if model.hevc_ok { "H.264 / HEVC 就绪".to_string() } else { "仅 H.264".to_string() }),
            ("处理器", model.cpu_info.to_string(), "物理内存", format!("{} MB", model.mem_mb)),
            ("主显示器", model.display_res.to_string(), "交互通道", "WASAPI + SendInput + Win32 剪贴板".to_string()),
        ];
        for (i, (k1, v1, k2, v2)) in rows.iter().enumerate() {
            let ly = c3.top + 52.0 + (i as f32) * 28.0;
            let mid = c3.left + box_w * 0.5;
            draw_text(rt, k1, &self.fmt_small, d2d_rect(c3.left + 22.0, ly, c3.left + 94.0, ly + 22.0), p.text_secondary)?;
            draw_text(rt, v1, &self.fmt_small, d2d_rect(c3.left + 96.0, ly, mid - 12.0, ly + 22.0), p.text_primary)?;
            draw_text(rt, k2, &self.fmt_small, d2d_rect(mid + 8.0, ly, mid + 80.0, ly + 22.0), p.text_secondary)?;
            draw_text(rt, v2, &self.fmt_small, d2d_rect(mid + 82.0, ly, c3.right - 22.0, ly + 22.0), p.text_primary)?;
        }
        unsafe {
            rt.PopAxisAlignedClip();
        }
        draw_subtle_scrollbar(
            rt,
            x + w + 8.0,
            y,
            fh - 10.0,
            scroll,
            self.max_scroll,
            view_h,
            total_h,
            model.prefs.theme,
        )?;
        Ok(())
    }

    fn render_approval_modal(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        fw: f32,
        fh: f32,
        prompt: &HostApprovalPrompt,
        model: &UiRenderModel<'_>,
        p: &Palette,
    ) -> windows::core::Result<()> {
        fill_rect(rt, d2d_rect(0.0, 0.0, fw, fh), rgba(8, 12, 22, 0.55))?;
        let mw = 400.0_f32;
        let mh = 210.0_f32;
        let mx = (fw - mw) * 0.5;
        let my = (fh - mh) * 0.5;
        let card = d2d_rect(mx, my, mx + mw, my + mh);
        draw_card_surface(rt, card, 14.0, p)?;
        draw_text(rt, "收到远程协助请求", &self.fmt_h2, d2d_rect(mx + 24.0, my + 22.0, mx + mw - 24.0, my + 48.0), p.text_primary)?;
        let pw_tag = if prompt.password_verified { "已验证访问密码" } else { "无密码连接请求" };
        let desc = format!(
            "来源地址：{}\n请求画面：{} @ {}fps（{pw_tag}）\n是否允许控制本机桌面？",
            prompt.remote_addr, prompt.requested_res, prompt.requested_fps
        );
        draw_text(rt, &desc, &self.fmt_body, d2d_rect(mx + 24.0, my + 60.0, mx + mw - 24.0, my + 136.0), p.text_secondary)?;
        let bw = (mw - 60.0) * 0.5;
        self.draw_btn(rt, HitRegion::BtnDenyHost, "拒绝", d2d_rect(mx + 24.0, my + mh - 58.0, mx + 24.0 + bw, my + mh - 20.0), ButtonVariant::Secondary, model.hovered, model.pressed, p)?;
        self.draw_btn(rt, HitRegion::BtnApproveHost, "允许控制", d2d_rect(mx + 36.0 + bw, my + mh - 58.0, mx + mw - 24.0, my + mh - 20.0), ButtonVariant::Primary, model.hovered, model.pressed, p)?;
        Ok(())
    }

    fn draw_shield_icon(
        &self,
        rt: &ID2D1HwndRenderTarget,
        cx: f32,
        cy: f32,
        color: D2D1_COLOR_F,
    ) -> windows::core::Result<()> {
        let brush = make_brush(rt, color)?;
        let stroke = self.round_stroke();
        let ss = stroke.as_ref();
        if let Ok(geo) = unsafe { self.factory.CreatePathGeometry() } {
            if let Ok(sink) = unsafe { geo.Open() } {
                unsafe {
                    sink.BeginFigure(D2D_POINT_2F { x: cx, y: cy - 5.5 }, D2D1_FIGURE_BEGIN_HOLLOW);
                    sink.AddLine(D2D_POINT_2F { x: cx + 4.8, y: cy - 3.6 });
                    sink.AddLine(D2D_POINT_2F { x: cx + 4.4, y: cy + 1.4 });
                    sink.AddLine(D2D_POINT_2F { x: cx, y: cy + 5.5 });
                    sink.AddLine(D2D_POINT_2F { x: cx - 4.4, y: cy + 1.4 });
                    sink.AddLine(D2D_POINT_2F { x: cx - 4.8, y: cy - 3.6 });
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    let _ = sink.Close();
                    rt.DrawGeometry(&geo, &brush, 1.35, ss);
                    // Small checkmark/bolt inside shield
                    rt.DrawLine(
                        D2D_POINT_2F { x: cx - 1.8, y: cy + 0.2 },
                        D2D_POINT_2F { x: cx - 0.3, y: cy + 1.7 },
                        &brush,
                        1.3,
                        ss,
                    );
                    rt.DrawLine(
                        D2D_POINT_2F { x: cx - 0.3, y: cy + 1.7 },
                        D2D_POINT_2F { x: cx + 2.2, y: cy - 1.4 },
                        &brush,
                        1.3,
                        ss,
                    );
                }
            }
        }
        Ok(())
    }

    pub fn render_security_popup(
        &mut self,
        hwnd: HWND,
        rect_px: RECT,
        model: &SecurityPopupModel<'_>,
    ) -> windows::core::Result<Vec<SecurityHitZone>> {
        let w_px = (rect_px.right - rect_px.left).max(1) as u32;
        let h_px = (rect_px.bottom - rect_px.top).max(1) as u32;
        self.ensure_target(hwnd, w_px, h_px)?;
        let Some(rt) = self.target.clone() else {
            return Ok(Vec::new());
        };
        let scale = self.last_dpi / 96.0;
        let fw = (w_px as f32) / scale;
        let fh = (h_px as f32) / scale;
        let p = Palette::for_theme(model.theme);
        let mut zones = Vec::new();
        let protected = model.privacy_mode != "off";

        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&p.card));

            // Header: "安全状态" + status pill ("已防护" / "需关注")
            draw_text(&rt, "安全状态", &self.fmt_h2, d2d_rect(18.0, 14.0, 140.0, 38.0), p.text_primary)?;
            let pill_r = d2d_rect(fw - 96.0, 14.0, fw - 16.0, 38.0);
            let (pill_bg, pill_fg, pill_txt) = if protected {
                (p.pill_ok_bg, p.pill_ok_fg, "已防护")
            } else {
                (rgba(0xF5, 0x9E, 0x0B, 0.16), rgb(0xD9, 0x77, 0x06), "需关注")
            };
            fill_rounded(&rt, pill_r, 12.0, pill_bg)?;
            self.draw_shield_icon(&rt, pill_r.left + 14.0, 26.0, pill_fg)?;
            draw_text(
                &rt,
                pill_txt,
                &self.fmt_small,
                d2d_rect(pill_r.left + 24.0, pill_r.top, pill_r.right - 6.0, pill_r.bottom),
                pill_fg,
            )?;

            fill_rect(&rt, d2d_rect(16.0, 48.0, fw - 16.0, 49.0), p.divider)?;

            // Row 1: 防窥模式 (with privacy-screen icon)
            let r1_y = 60.0_f32;
            let icon_brush = make_brush(&rt, p.text_primary)?;
            let stroke = self.round_stroke();
            let ss = stroke.as_ref();
            let mon = D2D1_ROUNDED_RECT { rect: d2d_rect(18.0, r1_y + 4.0, 34.0, r1_y + 17.0), radiusX: 2.0, radiusY: 2.0 };
            rt.DrawRoundedRectangle(&mon, &icon_brush, 1.35, ss);
            rt.DrawLine(D2D_POINT_2F { x: 22.5, y: r1_y + 10.5 }, D2D_POINT_2F { x: 29.5, y: r1_y + 10.5 }, &icon_brush, 1.35, ss);
            draw_text(&rt, "防窥模式", &self.fmt_body, d2d_rect(44.0, r1_y, 180.0, r1_y + 22.0), p.text_primary)?;
            let sub1 = if protected { "已开启防窥，遮挡屏幕内容" } else { "未防护，旁人可见" };
            draw_text(&rt, sub1, &self.fmt_small_ellipsis, d2d_rect(44.0, r1_y + 22.0, fw - 122.0, r1_y + 42.0), p.text_secondary)?;
            let mode_lbl = match model.privacy_mode {
                "privacy" => "隐私屏保 ▾",
                "black" => "纯黑遮挡 ▾",
                _ => "未开启 ▾",
            };
            let mode_r = d2d_rect(fw - 114.0, r1_y + 6.0, fw - 16.0, r1_y + 36.0);
            zones.push(SecurityHitZone { id: SecurityHitRegion::PrivacyModeBtn, rect: mode_r });
            let m_hov = model.hovered == Some(SecurityHitRegion::PrivacyModeBtn);
            fill_rounded(&rt, mode_r, 7.0, if m_hov { p.hover } else { p.panel })?;
            stroke_rounded(&rt, mode_r, 7.0, 1.0, p.stroke)?;
            draw_text(&rt, mode_lbl, &self.fmt_small_center, mode_r, p.text_primary)?;

            fill_rect(&rt, d2d_rect(16.0, 110.0, fw - 16.0, 111.0), p.divider)?;

            // Row 2: 被控静音 (with speaker-mute icon)
            let r2_y = 120.0_f32;
            let spk = D2D1_ROUNDED_RECT { rect: d2d_rect(18.0, r2_y + 5.0, 28.0, r2_y + 16.0), radiusX: 1.5, radiusY: 1.5 };
            rt.DrawRoundedRectangle(&spk, &icon_brush, 1.35, ss);
            rt.DrawLine(D2D_POINT_2F { x: 30.5, y: r2_y + 7.5 }, D2D_POINT_2F { x: 34.5, y: r2_y + 13.5 }, &icon_brush, 1.35, ss);
            rt.DrawLine(D2D_POINT_2F { x: 34.5, y: r2_y + 7.5 }, D2D_POINT_2F { x: 30.5, y: r2_y + 13.5 }, &icon_brush, 1.35, ss);
            draw_text(&rt, "被控静音", &self.fmt_body, d2d_rect(44.0, r2_y, 180.0, r2_y + 22.0), p.text_primary)?;
            let sub2 = if model.host_muted { "已静音" } else { "未静音，远端可外放声音" };
            draw_text(&rt, sub2, &self.fmt_small_ellipsis, d2d_rect(44.0, r2_y + 22.0, fw - 92.0, r2_y + 42.0), p.text_secondary)?;
            let mute_lbl = if model.host_muted { "开" } else { "关" };
            draw_text(&rt, mute_lbl, &self.fmt_small, d2d_rect(fw - 88.0, r2_y + 10.0, fw - 62.0, r2_y + 32.0), p.text_secondary)?;
            let mute_sw = d2d_rect(fw - 58.0, r2_y + 10.0, fw - 16.0, r2_y + 32.0);
            zones.push(SecurityHitZone { id: SecurityHitRegion::ToggleHostMute, rect: mute_sw });
            fill_rounded(&rt, mute_sw, 11.0, if model.host_muted { p.brand } else { p.panel })?;
            if !model.host_muted {
                stroke_rounded(&rt, mute_sw, 11.0, 1.0, p.stroke)?;
            }
            let kx2 = if model.host_muted { mute_sw.right - 11.0 } else { mute_sw.left + 11.0 };
            let knob2 = D2D1_ELLIPSE { point: D2D_POINT_2F { x: kx2, y: (mute_sw.top + mute_sw.bottom) * 0.5 }, radiusX: 8.0, radiusY: 8.0 };
            let kb2 = make_brush(&rt, rgb(255, 255, 255))?;
            rt.FillEllipse(&knob2, &kb2);

            fill_rect(&rt, d2d_rect(16.0, 170.0, fw - 16.0, 171.0), p.divider)?;

            // Row 3: 自动锁屏 (with padlock icon)
            let r3_y = 180.0_f32;
            let lock_body = D2D1_ROUNDED_RECT { rect: d2d_rect(19.0, r3_y + 9.0, 33.0, r3_y + 18.0), radiusX: 1.8, radiusY: 1.8 };
            rt.DrawRoundedRectangle(&lock_body, &icon_brush, 1.35, ss);
            let shackle = D2D1_ROUNDED_RECT { rect: d2d_rect(22.0, r3_y + 3.0, 30.0, r3_y + 10.0), radiusX: 3.5, radiusY: 3.5 };
            rt.DrawRoundedRectangle(&shackle, &icon_brush, 1.35, ss);
            draw_text(&rt, "自动锁屏", &self.fmt_body, d2d_rect(44.0, r3_y, 180.0, r3_y + 22.0), p.text_primary)?;
            let sub3 = if model.auto_lock { "结束远程自动锁屏" } else { "断开后保持桌面解锁" };
            draw_text(&rt, sub3, &self.fmt_small_ellipsis, d2d_rect(44.0, r3_y + 22.0, fw - 92.0, r3_y + 42.0), p.text_secondary)?;
            let lock_lbl = if model.auto_lock { "开" } else { "关" };
            draw_text(&rt, lock_lbl, &self.fmt_small, d2d_rect(fw - 88.0, r3_y + 10.0, fw - 62.0, r3_y + 32.0), p.text_secondary)?;
            let lock_sw = d2d_rect(fw - 58.0, r3_y + 10.0, fw - 16.0, r3_y + 32.0);
            zones.push(SecurityHitZone { id: SecurityHitRegion::ToggleAutoLock, rect: lock_sw });
            fill_rounded(&rt, lock_sw, 11.0, if model.auto_lock { p.brand } else { p.panel })?;
            if !model.auto_lock {
                stroke_rounded(&rt, lock_sw, 11.0, 1.0, p.stroke)?;
            }
            let kx3 = if model.auto_lock { lock_sw.right - 11.0 } else { lock_sw.left + 11.0 };
            let knob3 = D2D1_ELLIPSE { point: D2D_POINT_2F { x: kx3, y: (lock_sw.top + lock_sw.bottom) * 0.5 }, radiusX: 8.0, radiusY: 8.0 };
            rt.FillEllipse(&knob3, &kb2);

            stroke_rounded(&rt, d2d_rect(0.5, 0.5, fw - 0.5, fh - 0.5), 12.0, 1.0, p.stroke)?;
            let hr = rt.EndDraw(None, None);
            if hr.is_err() {
                self.target = None;
            }
        }
        Ok(zones)
    }

    pub(crate) fn round_stroke(&self) -> Option<ID2D1StrokeStyle> {
        let props = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            dashCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 10.0,
            ..Default::default()
        };
        unsafe { self.factory.CreateStrokeStyle(&props, None) }.ok()
    }

    fn draw_rename_icon_btn(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        r: D2D_RECT_F,
        hovered: Option<HitRegion>,
        pressed: Option<HitRegion>,
        p: &Palette,
    ) -> windows::core::Result<()> {
        self.zones.push(RectZone { id: HitRegion::BtnRenameDevice, rect: r });
        let is_hov = hovered == Some(HitRegion::BtnRenameDevice);
        let is_pre = pressed == Some(HitRegion::BtnRenameDevice) && is_hov;
        let bg = if is_pre {
            p.panel
        } else if is_hov {
            p.hover
        } else {
            rgba(0, 0, 0, 0.0)
        };
        if bg.a > 0.0 {
            fill_rounded(rt, r, 6.0, bg)?;
        }
        let cx = (r.left + r.right) * 0.5;
        let cy = (r.top + r.bottom) * 0.5;
        let fg = if is_hov { p.text_primary } else { p.text_secondary };
        let brush = make_brush(rt, fg)?;
        let stroke = self.round_stroke();
        let ss = stroke.as_ref();
        // Clean pencil edit icon (diagonal nib + shaft, 1.35px round stroke)
        if let Ok(geo) = unsafe { self.factory.CreatePathGeometry() } {
            if let Ok(sink) = unsafe { geo.Open() } {
                unsafe {
                    sink.BeginFigure(D2D_POINT_2F { x: cx - 4.8, y: cy + 4.8 }, D2D1_FIGURE_BEGIN_HOLLOW);
                    sink.AddLine(D2D_POINT_2F { x: cx - 4.2, y: cy + 1.8 });
                    sink.AddLine(D2D_POINT_2F { x: cx + 2.4, y: cy - 4.8 });
                    sink.AddLine(D2D_POINT_2F { x: cx + 4.8, y: cy - 2.4 });
                    sink.AddLine(D2D_POINT_2F { x: cx - 1.8, y: cy + 4.2 });
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    let _ = sink.Close();
                    rt.DrawGeometry(&geo, &brush, 1.35, ss);
                    rt.DrawLine(
                        D2D_POINT_2F { x: cx + 1.0, y: cy - 3.4 },
                        D2D_POINT_2F { x: cx + 3.4, y: cy - 1.0 },
                        &brush,
                        1.35,
                        ss,
                    );
                }
            }
        }
        Ok(())
    }

    fn draw_session_tools_icon_btn(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        r: D2D_RECT_F,
        hovered: Option<HitRegion>,
        pressed: Option<HitRegion>,
        p: &Palette,
    ) -> windows::core::Result<()> {
        self.zones.push(RectZone { id: HitRegion::BtnSessionTools, rect: r });
        let is_hov = hovered == Some(HitRegion::BtnSessionTools);
        let is_pre = pressed == Some(HitRegion::BtnSessionTools) && is_hov;
        let bg = if is_pre {
            p.card
        } else if is_hov {
            p.hover
        } else {
            rgba(0, 0, 0, 0.0)
        };
        if bg.a > 0.0 {
            fill_rounded(rt, r, 6.0, bg)?;
        }
        let cx = (r.left + r.right) * 0.5;
        let cy = (r.top + r.bottom) * 0.5;
        let fg = if is_hov { p.text_primary } else { p.text_secondary };
        let brush = make_brush(rt, fg)?;
        let stroke = self.round_stroke();
        let ss = stroke.as_ref();
        unsafe {
            // Toolbox body + top handle + seam + center latch (uniform 1.35px round-cap stroke)
            let body = D2D1_ROUNDED_RECT {
                rect: d2d_rect(cx - 5.8, cy - 2.4, cx + 5.8, cy + 5.0),
                radiusX: 1.6,
                radiusY: 1.6,
            };
            rt.DrawRoundedRectangle(&body, &brush, 1.35, ss);
            let handle = D2D1_ROUNDED_RECT {
                rect: d2d_rect(cx - 2.4, cy - 4.8, cx + 2.4, cy - 2.4),
                radiusX: 0.8,
                radiusY: 0.8,
            };
            rt.DrawRoundedRectangle(&handle, &brush, 1.35, ss);
            rt.DrawLine(
                D2D_POINT_2F { x: cx - 5.6, y: cy + 0.8 },
                D2D_POINT_2F { x: cx + 5.6, y: cy + 0.8 },
                &brush,
                1.35,
                ss,
            );
            rt.DrawLine(
                D2D_POINT_2F { x: cx, y: cy - 0.2 },
                D2D_POINT_2F { x: cx, y: cy + 2.0 },
                &brush,
                1.35,
                ss,
            );
        }
        Ok(())
    }

    fn draw_session_options_icon_btn(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        r: D2D_RECT_F,
        hovered: Option<HitRegion>,
        pressed: Option<HitRegion>,
        p: &Palette,
    ) -> windows::core::Result<()> {
        self.zones.push(RectZone { id: HitRegion::BtnSessionOptions, rect: r });
        let is_hov = hovered == Some(HitRegion::BtnSessionOptions);
        let is_pre = pressed == Some(HitRegion::BtnSessionOptions) && is_hov;
        let bg = if is_pre {
            p.card
        } else if is_hov {
            p.hover
        } else {
            rgba(0, 0, 0, 0.0)
        };
        if bg.a > 0.0 {
            fill_rounded(rt, r, 6.0, bg)?;
        }
        let cx = (r.left + r.right) * 0.5;
        let cy = (r.top + r.bottom) * 0.5;
        let fg = if is_hov { p.text_primary } else { p.text_secondary };
        let brush = make_brush(rt, fg)?;
        let stroke = self.round_stroke();
        let ss = stroke.as_ref();
        unsafe {
            // 3 uniform horizontal lines (matching home page NavSettings icon)
            for dy in [-3.8_f32, 0.0_f32, 3.8_f32] {
                rt.DrawLine(
                    D2D_POINT_2F { x: cx - 5.5, y: cy + dy },
                    D2D_POINT_2F { x: cx + 5.5, y: cy + dy },
                    &brush,
                    1.35,
                    ss,
                );
            }
        }
        Ok(())
    }

    fn draw_fullscreen_icon_btn(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        r: D2D_RECT_F,
        fullscreen: bool,
        hovered: Option<HitRegion>,
        pressed: Option<HitRegion>,
        p: &Palette,
    ) -> windows::core::Result<()> {
        self.zones.push(RectZone { id: HitRegion::BtnToggleFullscreen, rect: r });
        let is_hov = hovered == Some(HitRegion::BtnToggleFullscreen);
        let is_pre = pressed == Some(HitRegion::BtnToggleFullscreen) && is_hov;
        let bg = if is_pre {
            p.card
        } else if is_hov {
            p.hover
        } else {
            rgba(0, 0, 0, 0.0)
        };
        if bg.a > 0.0 {
            fill_rounded(rt, r, 6.0, bg)?;
        }
        let cx = (r.left + r.right) * 0.5;
        let cy = (r.top + r.bottom) * 0.5;
        let fg = if is_hov { p.text_primary } else { p.text_secondary };
        let brush = make_brush(rt, fg)?;
        let stroke = self.round_stroke();
        let ss = stroke.as_ref();
        let d = 5.2_f32;
        let leg = 3.2_f32;
        unsafe {
            if !fullscreen {
                rt.DrawLine(D2D_POINT_2F { x: cx - d, y: cy - d + leg }, D2D_POINT_2F { x: cx - d, y: cy - d }, &brush, 1.35, ss);
                rt.DrawLine(D2D_POINT_2F { x: cx - d, y: cy - d }, D2D_POINT_2F { x: cx - d + leg, y: cy - d }, &brush, 1.35, ss);
                rt.DrawLine(D2D_POINT_2F { x: cx + d - leg, y: cy - d }, D2D_POINT_2F { x: cx + d, y: cy - d }, &brush, 1.35, ss);
                rt.DrawLine(D2D_POINT_2F { x: cx + d, y: cy - d }, D2D_POINT_2F { x: cx + d, y: cy - d + leg }, &brush, 1.35, ss);
                rt.DrawLine(D2D_POINT_2F { x: cx - d, y: cy + d - leg }, D2D_POINT_2F { x: cx - d, y: cy + d }, &brush, 1.35, ss);
                rt.DrawLine(D2D_POINT_2F { x: cx - d, y: cy + d }, D2D_POINT_2F { x: cx - d + leg, y: cy + d }, &brush, 1.35, ss);
                rt.DrawLine(D2D_POINT_2F { x: cx + d - leg, y: cy + d }, D2D_POINT_2F { x: cx + d, y: cy + d }, &brush, 1.35, ss);
                rt.DrawLine(D2D_POINT_2F { x: cx + d, y: cy + d }, D2D_POINT_2F { x: cx + d, y: cy + d - leg }, &brush, 1.35, ss);
            } else {
                let m = 2.0_f32;
                rt.DrawLine(D2D_POINT_2F { x: cx - d, y: cy - m }, D2D_POINT_2F { x: cx - m, y: cy - m }, &brush, 1.35, ss);
                rt.DrawLine(D2D_POINT_2F { x: cx - m, y: cy - m }, D2D_POINT_2F { x: cx - m, y: cy - d }, &brush, 1.35, ss);
                rt.DrawLine(D2D_POINT_2F { x: cx + d, y: cy - m }, D2D_POINT_2F { x: cx + m, y: cy - m }, &brush, 1.35, ss);
                rt.DrawLine(D2D_POINT_2F { x: cx + m, y: cy - m }, D2D_POINT_2F { x: cx + m, y: cy - d }, &brush, 1.35, ss);
                rt.DrawLine(D2D_POINT_2F { x: cx - d, y: cy + m }, D2D_POINT_2F { x: cx - m, y: cy + m }, &brush, 1.35, ss);
                rt.DrawLine(D2D_POINT_2F { x: cx - m, y: cy + m }, D2D_POINT_2F { x: cx - m, y: cy + d }, &brush, 1.35, ss);
                rt.DrawLine(D2D_POINT_2F { x: cx + d, y: cy + m }, D2D_POINT_2F { x: cx + m, y: cy + m }, &brush, 1.35, ss);
                rt.DrawLine(D2D_POINT_2F { x: cx + m, y: cy + m }, D2D_POINT_2F { x: cx + m, y: cy + d }, &brush, 1.35, ss);
            }
        }
        Ok(())
    }

    fn draw_settings_icon_btn(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        r: D2D_RECT_F,
        model: &UiRenderModel<'_>,
        p: &Palette,
    ) -> windows::core::Result<()> {
        self.zones.push(RectZone { id: HitRegion::NavSettings, rect: r });
        let active = model.tab == NavTab::Settings || model.tab == NavTab::Connect;
        let hovered = model.hovered == Some(HitRegion::NavSettings);
        let pressed = model.pressed == Some(HitRegion::NavSettings) && hovered;
        let bg = if active {
            p.brand_soft
        } else if pressed {
            p.panel
        } else if hovered {
            p.hover
        } else {
            rgba(0, 0, 0, 0.0)
        };
        if bg.a > 0.0 {
            fill_rounded(rt, r, 8.0, bg)?;
        }
        let cx = (r.left + r.right) * 0.5;
        let cy = (r.top + r.bottom) * 0.5;
        let fg = if active { p.brand_soft_fg } else if hovered { p.text_primary } else { p.text_secondary };

        // 3 uniform horizontal lines (1.35px round-cap stroke, matching window controls)
        let brush = make_brush(rt, fg)?;
        let stroke = self.round_stroke();
        let ss = stroke.as_ref();
        unsafe {
            for dy in [-3.8_f32, 0.0_f32, 3.8_f32] {
                rt.DrawLine(
                    D2D_POINT_2F { x: cx - 5.5, y: cy + dy },
                    D2D_POINT_2F { x: cx + 5.5, y: cy + dy },
                    &brush,
                    1.35,
                    ss,
                );
            }
        }
        Ok(())
    }

    fn draw_refresh_icon_btn(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        r: D2D_RECT_F,
        model: &UiRenderModel<'_>,
        p: &Palette,
    ) -> windows::core::Result<()> {
        self.zones.push(RectZone { id: HitRegion::BtnRefreshDevices, rect: r });
        let hovered = model.hovered == Some(HitRegion::BtnRefreshDevices);
        let pressed = model.pressed == Some(HitRegion::BtnRefreshDevices) && hovered;
        let bg = if pressed {
            p.panel
        } else if hovered {
            p.hover
        } else {
            p.card
        };
        fill_rounded(rt, r, 8.0, bg)?;
        stroke_rounded(rt, r, 8.0, 1.0, p.stroke)?;

        let cx = (r.left + r.right) * 0.5;
        let cy = (r.top + r.bottom) * 0.5;
        let fg = if hovered { p.text_primary } else { p.text_secondary };
        let brush = make_brush(rt, fg)?;

        // Clean 270-degree circular refresh arc + arrowhead
        if let Ok(geo) = unsafe { self.factory.CreatePathGeometry() } {
            if let Ok(sink) = unsafe { geo.Open() } {
                let rad = 6.2_f32;
                let start = D2D_POINT_2F { x: cx + rad * 0.85, y: cy + rad * 0.52 };
                let end = D2D_POINT_2F { x: cx + rad * 0.72, y: cy - rad * 0.68 };
                unsafe {
                    sink.BeginFigure(start, D2D1_FIGURE_BEGIN_HOLLOW);
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: end,
                        size: D2D_SIZE_F { width: rad, height: rad },
                        rotationAngle: 0.0,
                        sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                        arcSize: D2D1_ARC_SIZE_LARGE,
                    });
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    let _ = sink.Close();
                    rt.DrawGeometry(&geo, &brush, 1.6, None);
                    // Arrowhead
                    rt.DrawLine(D2D_POINT_2F { x: end.x - 3.6, y: end.y + 0.4 }, end, &brush, 1.6, None);
                    rt.DrawLine(D2D_POINT_2F { x: end.x + 0.4, y: end.y - 3.6 }, end, &brush, 1.6, None);
                }
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_os_logo(
        &self,
        rt: &ID2D1HwndRenderTarget,
        os: &str,
        online: bool,
        x: f32,
        y: f32,
        size: f32,
        theme: ThemeMode,
        p: &Palette,
    ) -> windows::core::Result<()> {
        let kind = os.trim().to_ascii_lowercase();
        let color = if !online {
            p.offline
        } else {
            match kind.as_str() {
                "windows" | "win32" => rgb(0x00, 0x78, 0xD4),
                "macos" | "darwin" | "ios" => match theme {
                    ThemeMode::Light => rgb(0x11, 0x18, 0x27),
                    ThemeMode::Dark => rgb(0xE5, 0xE7, 0xEB),
                },
                "android" => rgb(0x22, 0xC5, 0x5E),
                "linux" => rgb(0xF5, 0x9E, 0x0B),
                _ => p.brand,
            }
        };
        let brush = make_brush(rt, color)?;
        match kind.as_str() {
            "windows" | "win32" => {
                // Official 4-pane Windows logo
                let pad = 2.0;
                let gap = 1.6;
                let cell = (size - pad * 2.0 - gap) * 0.5;
                for r in 0..2 {
                    for c in 0..2 {
                        let rx = x + pad + (c as f32) * (cell + gap);
                        let ry = y + pad + (r as f32) * (cell + gap);
                        fill_rounded(rt, d2d_rect(rx, ry, rx + cell, ry + cell), 1.0, color)?;
                    }
                }
            }
            "macos" | "darwin" | "ios" => {
                // Official Apple silhouette via Direct2D PathGeometry
                if let Ok(geo) = unsafe { self.factory.CreatePathGeometry() } {
                    if let Ok(sink) = unsafe { geo.Open() } {
                        let u = size / 18.0;
                        let pt = |px: f32, py: f32| D2D_POINT_2F { x: x + px * u, y: y + py * u };
                        unsafe {
                            // Leaf
                            sink.BeginFigure(pt(9.2, 4.3), D2D1_FIGURE_BEGIN_FILLED);
                            sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: pt(9.0, 2.3), point2: pt(10.6, 0.9), point3: pt(12.2, 0.8) });
                            sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: pt(12.4, 2.7), point2: pt(10.9, 4.2), point3: pt(9.2, 4.3) });
                            sink.EndFigure(D2D1_FIGURE_END_CLOSED);

                            // Bitten apple body
                            sink.BeginFigure(pt(9.0, 5.2), D2D1_FIGURE_BEGIN_FILLED);
                            sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: pt(10.6, 4.4), point2: pt(12.9, 4.6), point3: pt(14.3, 6.2) });
                            sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: pt(12.4, 7.4), point2: pt(12.6, 10.6), point3: pt(14.7, 11.5) });
                            sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: pt(14.0, 13.7), point2: pt(12.6, 16.0), point3: pt(11.1, 16.0) });
                            sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: pt(10.1, 16.0), point2: pt(9.7, 15.4), point3: pt(9.0, 15.4) });
                            sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: pt(8.3, 15.4), point2: pt(7.8, 16.0), point3: pt(6.9, 16.0) });
                            sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: pt(5.3, 16.0), point2: pt(3.3, 13.1), point3: pt(3.3, 9.7) });
                            sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: pt(3.3, 6.5), point2: pt(5.4, 4.6), point3: pt(7.4, 4.6) });
                            sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: pt(8.2, 4.6), point2: pt(8.7, 5.1), point3: pt(9.0, 5.2) });
                            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                            let _ = sink.Close();
                            rt.FillGeometry(&geo, &brush, None);
                        }
                    }
                }
            }
            "android" => {
                // Official Android robot head (dome + antennas + eyes)
                let cx = x + size * 0.5;
                let cy = y + size * 0.72;
                let r = size * 0.36;
                unsafe {
                    rt.DrawLine(D2D_POINT_2F { x: cx - r * 0.5, y: cy - r * 0.8 }, D2D_POINT_2F { x: cx - r * 0.85, y: cy - r * 1.4 }, &brush, 1.5, None);
                    rt.DrawLine(D2D_POINT_2F { x: cx + r * 0.5, y: cy - r * 0.8 }, D2D_POINT_2F { x: cx + r * 0.85, y: cy - r * 1.4 }, &brush, 1.5, None);
                    let dome = D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: r, radiusY: r * 0.92 };
                    rt.FillEllipse(&dome, &brush);
                    fill_rect(rt, d2d_rect(cx - r - 0.5, cy, cx + r + 0.5, cy + r + 1.0), p.card)?;
                    let eye_brush = make_brush(rt, p.card)?;
                    let le = D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx - r * 0.42, y: cy - r * 0.35 }, radiusX: 1.1, radiusY: 1.1 };
                    let re = D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx + r * 0.42, y: cy - r * 0.35 }, radiusX: 1.1, radiusY: 1.1 };
                    rt.FillEllipse(&le, &eye_brush);
                    rt.FillEllipse(&re, &eye_brush);
                }
            }
            _ => {
                fill_rounded(rt, d2d_rect(x + 2.0, y + 2.0, x + size - 2.0, y + size - 2.0), 4.0, color)?;
            }
        }
        Ok(())
    }

    #[allow(dead_code)]
    fn draw_theme_icon_btn(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        r: D2D_RECT_F,
        model: &UiRenderModel<'_>,
        p: &Palette,
    ) -> windows::core::Result<()> {
        self.zones.push(RectZone { id: HitRegion::BtnToggleTheme, rect: r });
        let hovered = model.hovered == Some(HitRegion::BtnToggleTheme);
        let pressed = model.pressed == Some(HitRegion::BtnToggleTheme) && hovered;
        let bg = if pressed { p.panel } else if hovered { p.hover } else { rgba(0, 0, 0, 0.0) };
        if bg.a > 0.0 {
            fill_rounded(rt, r, 8.0, bg)?;
        }
        let cx = (r.left + r.right) * 0.5;
        let cy = (r.top + r.bottom) * 0.5;
        let fg = if hovered { p.text_primary } else { p.text_secondary };
        let brush = make_brush(rt, fg)?;
        unsafe {
            if model.prefs.theme == ThemeMode::Light {
                // Crescent moon vector icon (click to switch to Dark)
                let outer = D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: 6.5, radiusY: 6.5 };
                rt.FillEllipse(&outer, &brush);
                let cut_col = make_brush(rt, if hovered { p.card_hover } else { p.card })?;
                let inner = D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx + 3.0, y: cy - 2.2 }, radiusX: 5.2, radiusY: 5.2 };
                rt.FillEllipse(&inner, &cut_col);
            } else {
                // Sun vector icon (click to switch to Light)
                let core = D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: 4.0, radiusY: 4.0 };
                rt.DrawEllipse(&core, &brush, 1.4, None);
                for (dx, dy) in [(0.0, -7.2), (0.0, 7.2), (-7.2, 0.0), (7.2, 0.0), (-5.1, -5.1), (5.1, 5.1), (-5.1, 5.1), (5.1, -5.1)] {
                    let sx = cx + dx * 0.78;
                    let sy = cy + dy * 0.78;
                    let ex = cx + dx;
                    let ey = cy + dy;
                    rt.DrawLine(D2D_POINT_2F { x: sx, y: sy }, D2D_POINT_2F { x: ex, y: ey }, &brush, 1.3, None);
                }
            }
        }
        Ok(())
    }

    fn draw_window_controls(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        fw: f32,
        model: &UiRenderModel<'_>,
        p: &Palette,
    ) -> windows::core::Result<f32> {
        self.draw_caption_btns(rt, fw, 11.0, 36.0, model.is_maximized, model.hovered, model.pressed, false, p)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_caption_btns(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        fw: f32,
        top: f32,
        btn_h: f32,
        is_maximized: bool,
        hovered_region: Option<HitRegion>,
        pressed_region: Option<HitRegion>,
        always_dark: bool,
        p: &Palette,
    ) -> windows::core::Result<f32> {
        let btn_w = 42.0_f32;
        let right = fw - 6.0;
        let specs = [
            (HitRegion::BtnWinMin, right - btn_w * 3.0, false),
            (HitRegion::BtnWinMax, right - btn_w * 2.0, false),
            (HitRegion::BtnWinClose, right - btn_w, true),
        ];
        for (id, left, is_close) in specs {
            let r = d2d_rect(left, top, left + btn_w, top + btn_h);
            self.zones.push(RectZone { id, rect: r });
            let hovered = hovered_region == Some(id);
            let pressed = pressed_region == Some(id) && hovered;
            let (bg, fg) = if is_close && (hovered || pressed) {
                (rgb(0xE8, 0x11, 0x23), rgb(0xFF, 0xFF, 0xFF))
            } else if always_dark {
                if pressed {
                    (rgba(255, 255, 255, 0.14), rgb(0xFF, 0xFF, 0xFF))
                } else if hovered {
                    (rgba(255, 255, 255, 0.08), rgb(0xFF, 0xFF, 0xFF))
                } else {
                    (rgba(0, 0, 0, 0.0), rgb(0x9C, 0xA3, 0xAF))
                }
            } else if pressed {
                (p.panel, p.text_primary)
            } else if hovered {
                (p.hover, p.text_primary)
            } else {
                (rgba(0, 0, 0, 0.0), p.text_secondary)
            };
            if bg.a > 0.0 {
                fill_rounded(rt, r, 6.0, bg)?;
            }
            let cx = (r.left + r.right) * 0.5;
            let cy = (r.top + r.bottom) * 0.5;
            let brush = make_brush(rt, fg)?;
            let stroke = self.round_stroke();
            let ss = stroke.as_ref();
            unsafe {
                match id {
                    HitRegion::BtnWinMin => {
                        rt.DrawLine(
                            D2D_POINT_2F { x: cx - 5.0, y: cy },
                            D2D_POINT_2F { x: cx + 5.0, y: cy },
                            &brush,
                            1.35,
                            ss,
                        );
                    }
                    HitRegion::BtnWinMax => {
                        if is_maximized {
                            let front = D2D1_ROUNDED_RECT {
                                rect: d2d_rect(cx - 4.8, cy - 2.6, cx + 2.6, cy + 4.8),
                                radiusX: 1.2,
                                radiusY: 1.2,
                            };
                            rt.DrawRoundedRectangle(&front, &brush, 1.35, ss);
                            rt.DrawLine(
                                D2D_POINT_2F { x: cx - 2.6, y: cy - 4.8 },
                                D2D_POINT_2F { x: cx + 4.8, y: cy - 4.8 },
                                &brush,
                                1.35,
                                ss,
                            );
                            rt.DrawLine(
                                D2D_POINT_2F { x: cx + 4.8, y: cy - 4.8 },
                                D2D_POINT_2F { x: cx + 4.8, y: cy + 2.6 },
                                &brush,
                                1.35,
                                ss,
                            );
                        } else {
                            let sq = D2D1_ROUNDED_RECT {
                                rect: d2d_rect(cx - 4.8, cy - 4.8, cx + 4.8, cy + 4.8),
                                radiusX: 1.4,
                                radiusY: 1.4,
                            };
                            rt.DrawRoundedRectangle(&sq, &brush, 1.35, ss);
                        }
                    }
                    HitRegion::BtnWinClose => {
                        rt.DrawLine(
                            D2D_POINT_2F { x: cx - 4.5, y: cy - 4.5 },
                            D2D_POINT_2F { x: cx + 4.5, y: cy + 4.5 },
                            &brush,
                            1.35,
                            ss,
                        );
                        rt.DrawLine(
                            D2D_POINT_2F { x: cx + 4.5, y: cy - 4.5 },
                            D2D_POINT_2F { x: cx - 4.5, y: cy + 4.5 },
                            &brush,
                            1.35,
                            ss,
                        );
                    }
                    _ => {}
                }
            }
        }
        Ok(right - btn_w * 3.0)
    }

    pub(crate) fn draw_app_icon(&self, rt: &ID2D1HwndRenderTarget, x: f32, y: f32, size: f32, p: &Palette) -> windows::core::Result<()> {
        let icon_rect = d2d_rect(x, y, x + size, y + size);
        if let Some(bmp) = &self.icon_bmp {
            unsafe {
                rt.DrawBitmap(bmp, Some(&icon_rect), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            }
            Ok(())
        } else {
            fill_rounded(rt, icon_rect, 8.0, p.brand)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_edit_frame(
        &self,
        rt: &ID2D1HwndRenderTarget,
        label: &str,
        x: f32,
        y: f32,
        w: f32,
        focused: bool,
        p: &Palette,
    ) -> windows::core::Result<EditSlot> {
        draw_text(rt, label, &self.fmt_small, d2d_rect(x, y, x + w, y + 18.0), p.text_secondary)?;
        let box_r = d2d_rect(x, y + 22.0, x + w, y + 58.0);
        fill_rounded(rt, box_r, 8.0, p.input_bg)?;
        stroke_rounded(rt, box_r, 8.0, if focused { 1.5 } else { 1.0 }, if focused { p.brand } else { p.stroke })?;
        Ok(EditSlot {
            x: (box_r.left + 10.0).round() as i32,
            y: (box_r.top + 6.0).round() as i32,
            w: (w - 20.0).max(40.0).round() as i32,
            h: 24,
        })
    }

    fn draw_seg_tab(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        id: HitRegion,
        label: &str,
        rect: D2D_RECT_F,
        active: bool,
        p: &Palette,
    ) -> windows::core::Result<()> {
        self.zones.push(RectZone { id, rect });
        if active {
            fill_rounded(rt, rect, 6.0, p.brand)?;
        }
        draw_text(rt, label, &self.fmt_small_center, rect, if active { rgb(0xFF, 0xFF, 0xFF) } else { p.text_secondary })
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_btn(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        id: HitRegion,
        label: &str,
        rect: D2D_RECT_F,
        variant: ButtonVariant,
        hovered: Option<HitRegion>,
        pressed: Option<HitRegion>,
        p: &Palette,
    ) -> windows::core::Result<()> {
        self.zones.push(RectZone { id, rect });
        let is_hover = hovered == Some(id);
        let is_press = pressed == Some(id) && is_hover;
        let (bg, fg, border) = match variant {
            ButtonVariant::Primary => (
                if is_hover { p.brand_hover } else { p.brand },
                rgb(0xFF, 0xFF, 0xFF),
                None,
            ),
            ButtonVariant::Danger => (
                if is_hover { p.danger_hover } else { p.danger },
                rgb(0xFF, 0xFF, 0xFF),
                None,
            ),
            ButtonVariant::Success => (p.online, rgb(0xFF, 0xFF, 0xFF), None),
            ButtonVariant::Secondary => (
                if is_press { p.panel } else if is_hover { p.hover } else { p.card },
                p.text_primary,
                Some(if is_hover { p.stroke_hi } else { p.stroke }),
            ),
            ButtonVariant::Muted => (
                if is_hover { p.hover } else { p.panel },
                p.text_secondary,
                Some(p.divider),
            ),
            ButtonVariant::Ghost => (
                if is_hover { p.hover } else { rgba(0, 0, 0, 0.0) },
                p.brand,
                None,
            ),
        };
        let draw_rect = if is_press {
            d2d_rect(rect.left + 0.5, rect.top + 0.5, rect.right - 0.5, rect.bottom - 0.5)
        } else {
            rect
        };
        fill_rounded(rt, draw_rect, 8.0, bg)?;
        if let Some(col) = border {
            stroke_rounded(rt, draw_rect, 8.0, 1.0, col)?;
        }
        draw_text(rt, label, &self.fmt_btn, draw_rect, fg)
    }

    #[allow(clippy::too_many_arguments)]
    #[allow(dead_code)]
    fn draw_session_btn(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        id: HitRegion,
        label: &str,
        rect: D2D_RECT_F,
        primary: bool,
        danger: bool,
        hovered: Option<HitRegion>,
        pressed: Option<HitRegion>,
        p: &Palette,
    ) -> windows::core::Result<()> {
        self.zones.push(RectZone { id, rect });
        let is_hover = hovered == Some(id);
        let is_press = pressed == Some(id) && is_hover;
        let bg = if danger {
            if is_hover { p.danger_hover } else { p.danger }
        } else if primary {
            if is_hover { p.brand_hover } else { p.brand }
        } else if is_hover {
            rgba(255, 255, 255, 0.14)
        } else {
            rgba(255, 255, 255, 0.08)
        };
        let draw_rect = if is_press {
            d2d_rect(rect.left + 0.5, rect.top + 0.5, rect.right - 0.5, rect.bottom - 0.5)
        } else {
            rect
        };
        fill_rounded(rt, draw_rect, 7.0, bg)?;
        if !danger && !primary {
            stroke_rounded(rt, draw_rect, 7.0, 1.0, rgba(255, 255, 255, 0.12))?;
        }
        draw_text(rt, label, &self.fmt_btn, draw_rect, rgb(0xFF, 0xFF, 0xFF))
    }
}

fn format_os_label(os: &str) -> &str {
    match os.trim().to_ascii_lowercase().as_str() {
        "macos" | "darwin" => "macOS",
        "windows" | "win32" => "Windows",
        "android" => "Android",
        "linux" => "Linux",
        "ios" => "iOS",
        _ => os,
    }
}

fn os_badge_colors(os: &str, theme: ThemeMode) -> (D2D1_COLOR_F, D2D1_COLOR_F) {
    match (os.trim().to_ascii_lowercase().as_str(), theme) {
        ("windows" | "win32", ThemeMode::Light) => (rgba(30, 128, 255, 0.12), rgb(0x0C, 0x6F, 0xE8)),
        ("windows" | "win32", ThemeMode::Dark) => (rgba(30, 128, 255, 0.20), rgb(0x60, 0xA5, 0xFA)),
        ("macos" | "darwin" | "ios", ThemeMode::Light) => (rgba(100, 116, 139, 0.14), rgb(0x33, 0x41, 0x55)),
        ("macos" | "darwin" | "ios", ThemeMode::Dark) => (rgba(148, 163, 184, 0.20), rgb(0xCB, 0xD5, 0xE1)),
        ("android", ThemeMode::Light) => (rgba(22, 163, 74, 0.12), rgb(0x15, 0x80, 0x3D)),
        ("android", ThemeMode::Dark) => (rgba(34, 197, 94, 0.20), rgb(0x4A, 0xDE, 0x80)),
        ("linux", ThemeMode::Light) => (rgba(217, 119, 6, 0.12), rgb(0xB4, 0x53, 0x09)),
        ("linux", ThemeMode::Dark) => (rgba(245, 158, 11, 0.20), rgb(0xFB, 0xBF, 0x24)),
        (_, ThemeMode::Light) => (rgba(107, 114, 128, 0.12), rgb(0x4B, 0x55, 0x63)),
        (_, ThemeMode::Dark) => (rgba(156, 163, 175, 0.18), rgb(0xD1, 0xD5, 0xDB)),
    }
}

pub(crate) fn draw_card_surface(rt: &ID2D1HwndRenderTarget, rect: D2D_RECT_F, radius: f32, p: &Palette) -> windows::core::Result<()> {
    fill_rounded(rt, d2d_rect(rect.left, rect.top + 2.0, rect.right, rect.bottom + 3.0), radius, p.shadow)?;
    fill_rounded(rt, rect, radius, p.card)?;
    stroke_rounded(rt, rect, radius, 1.0, p.stroke)
}

fn draw_linear_gradient_rounded(
    rt: &ID2D1HwndRenderTarget,
    rect: D2D_RECT_F,
    radius: f32,
    c1: D2D1_COLOR_F,
    c2: D2D1_COLOR_F,
) -> windows::core::Result<()> {
    let base: ID2D1RenderTarget = rt.cast()?;
    let stops = [
        D2D1_GRADIENT_STOP { position: 0.0, color: c1 },
        D2D1_GRADIENT_STOP { position: 1.0, color: c2 },
    ];
    // SAFETY: Creating 2-stop vertical gradient brush on active render target.
    unsafe {
        let stop_col = base.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: D2D_POINT_2F { x: rect.left, y: rect.top },
            endPoint: D2D_POINT_2F { x: rect.right, y: rect.bottom },
        };
        let brush: ID2D1LinearGradientBrush = base.CreateLinearGradientBrush(&props, None, &stop_col)?;
        let rr = D2D1_ROUNDED_RECT { rect, radiusX: radius, radiusY: radius };
        rt.FillRoundedRectangle(&rr, &brush);
    }
    Ok(())
}

fn load_png_bitmap(rt: &ID2D1HwndRenderTarget, png_bytes: &[u8]) -> windows::core::Result<ID2D1Bitmap> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = wic.CreateStream()?;
        stream.InitializeFromMemory(png_bytes)?;
        let decoder = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)?;
        let frame = decoder.GetFrame(0)?;
        let converter = wic.CreateFormatConverter()?;
        converter.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        rt.CreateBitmapFromWicBitmap(&converter, Some(&props))
    }
}

fn create_text_format(dwrite: &IDWriteFactory, size: f32, weight: DWRITE_FONT_WEIGHT, center: bool) -> windows::core::Result<IDWriteTextFormat> {
    let family: Vec<u16> = "Segoe UI\0".encode_utf16().collect();
    let locale: Vec<u16> = "zh-CN\0".encode_utf16().collect();
    unsafe {
        let fmt = dwrite.CreateTextFormat(
            windows::core::PCWSTR(family.as_ptr()),
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            windows::core::PCWSTR(locale.as_ptr()),
        )?;
        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = fmt.SetTextAlignment(if center { DWRITE_TEXT_ALIGNMENT_CENTER } else { DWRITE_TEXT_ALIGNMENT_LEADING });
        Ok(fmt)
    }
}

fn create_ellipsis_text_format(dwrite: &IDWriteFactory, size: f32) -> windows::core::Result<IDWriteTextFormat> {
    let fmt = create_text_format(dwrite, size, DWRITE_FONT_WEIGHT_NORMAL, false)?;
    unsafe {
        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        if let Ok(sign) = dwrite.CreateEllipsisTrimmingSign(&fmt) {
            let trim = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            let _ = fmt.SetTrimming(&trim, &sign);
        }
    }
    Ok(fmt)
}

pub(crate) fn create_term_text_format(dwrite: &IDWriteFactory, size: f32) -> windows::core::Result<IDWriteTextFormat> {
    let font_name: Vec<u16> = "Consolas\0".encode_utf16().collect();
    let locale: Vec<u16> = "zh-CN\0".encode_utf16().collect();
    let fmt: IDWriteTextFormat = unsafe {
        dwrite.CreateTextFormat(
            windows::core::PCWSTR(font_name.as_ptr()),
            None,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            windows::core::PCWSTR(locale.as_ptr()),
        )?
    };
    unsafe {
        let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
    }
    Ok(fmt)
}

pub(crate) fn rgb(r: u8, g: u8, b: u8) -> D2D1_COLOR_F { rgba(r, g, b, 1.0) }
pub(crate) fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: f32::from(r) / 255.0, g: f32::from(g) / 255.0, b: f32::from(b) / 255.0, a }
}
pub(crate) fn d2d_rect(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F { D2D_RECT_F { left, top, right, bottom } }

pub(crate) fn make_brush(rt: &ID2D1HwndRenderTarget, color: D2D1_COLOR_F) -> windows::core::Result<ID2D1SolidColorBrush> {
    let base: ID2D1RenderTarget = rt.cast()?;
    unsafe { base.CreateSolidColorBrush(&color, None) }
}
pub(crate) fn fill_rect(rt: &ID2D1HwndRenderTarget, rect: D2D_RECT_F, color: D2D1_COLOR_F) -> windows::core::Result<()> {
    let brush = make_brush(rt, color)?;
    unsafe { rt.FillRectangle(&rect, &brush) };
    Ok(())
}
pub(crate) fn fill_rounded(rt: &ID2D1HwndRenderTarget, rect: D2D_RECT_F, radius: f32, color: D2D1_COLOR_F) -> windows::core::Result<()> {
    let brush = make_brush(rt, color)?;
    let rr = D2D1_ROUNDED_RECT { rect, radiusX: radius, radiusY: radius };
    unsafe { rt.FillRoundedRectangle(&rr, &brush) };
    Ok(())
}
pub(crate) fn stroke_rounded(rt: &ID2D1HwndRenderTarget, rect: D2D_RECT_F, radius: f32, width: f32, color: D2D1_COLOR_F) -> windows::core::Result<()> {
    let brush = make_brush(rt, color)?;
    let rr = D2D1_ROUNDED_RECT { rect, radiusX: radius, radiusY: radius };
    unsafe { rt.DrawRoundedRectangle(&rr, &brush, width, None) };
    Ok(())
}
pub(crate) fn draw_text(rt: &ID2D1HwndRenderTarget, text: &str, fmt: &IDWriteTextFormat, rect: D2D_RECT_F, color: D2D1_COLOR_F) -> windows::core::Result<()> {
    let brush = make_brush(rt, color)?;
    let wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        rt.DrawText(&wide, fmt, &rect, &brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_subtle_scrollbar(
    rt: &ID2D1HwndRenderTarget,
    track_right: f32,
    track_top: f32,
    track_bottom: f32,
    scroll: f32,
    max_scroll: f32,
    view_h: f32,
    total_h: f32,
    theme: ThemeMode,
) -> windows::core::Result<()> {
    if max_scroll <= 0.5 || total_h <= view_h || track_bottom - track_top <= 24.0 {
        return Ok(());
    }
    let track_h = track_bottom - track_top;
    let thumb_h = ((view_h / total_h) * track_h).clamp(24.0, track_h);
    let ratio = (scroll / max_scroll).clamp(0.0, 1.0);
    let thumb_y = track_top + ratio * (track_h - thumb_h);
    let color = match theme {
        ThemeMode::Light => rgba(15, 23, 42, 0.16),
        ThemeMode::Dark => rgba(226, 232, 240, 0.18),
    };
    fill_rounded(
        rt,
        d2d_rect(track_right - 4.0, thumb_y, track_right, thumb_y + thumb_h),
        2.0,
        color,
    )
}
