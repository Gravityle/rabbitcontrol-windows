//! Client session state, preferences persistence, HUD telemetry, and client lock.

use std::path::PathBuf;

use rc_client_core::auth_client::MyDeviceInfo;
use rc_client_core::config_paths::config_dir;
use rc_client_core::hud::HudSnapshot;
use rc_client_core::server_config::{format_device_id, ServerConfig};
use serde::{Deserialize, Serialize};

/// High-level UI navigation state for the desktop client.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppViewState {
    /// Server configuration & account login view.
    Login,
    /// Authenticated workspace.
    MainWorkspace,
    /// Active remote desktop session viewport.
    RemoteSession { target_device: String },
}

/// UI color theme (Light / Dark Fluent).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ThemeMode {
    #[default]
    Light,
    Dark,
}

impl ThemeMode {
    pub fn toggle(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::Light,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Light => "浅色 (macOS 质感)",
            Self::Dark => "深色 (Fluent Dark)",
        }
    }
}

/// Connection routing strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionStrategy {
    Auto,
    P2pOnly,
    TcpRelay,
}

impl ConnectionStrategy {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "自动 (P2P 优先)",
            Self::P2pOnly => "仅 P2P 直连",
            Self::TcpRelay => "仅 TCP 中继",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::P2pOnly,
            Self::P2pOnly => Self::TcpRelay,
            Self::TcpRelay => Self::Auto,
        }
    }

    pub fn to_core_mode(self) -> rc_client_core::app_prefs::ConnectionMode {
        use rc_client_core::app_prefs::ConnectionMode;
        match self {
            Self::Auto => ConnectionMode::Auto,
            Self::P2pOnly => ConnectionMode::P2pOnly,
            Self::TcpRelay => ConnectionMode::TcpRelay,
        }
    }
}

/// Video codec preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodecPreference {
    Auto,
    H264,
    Hevc,
}

impl CodecPreference {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "自动协商",
            Self::H264 => "H.264 (AVC)",
            Self::Hevc => "HEVC (H.265)",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::H264,
            Self::H264 => Self::Hevc,
            Self::Hevc => Self::Auto,
        }
    }
}

/// Device list filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceFilter {
    All,
    OnlineOnly,
    Favorites,
}

/// Live HUD telemetry derived from `rc_client_core::session_bridge::SessionUpdate`.
#[derive(Debug, Clone, Default)]
pub struct HudTelemetry {
    pub phase_label: String,
    pub elapsed: String,
    pub transport: String,
    pub backend: String,
    pub resolution: String,
    pub fps: f64,
    pub bitrate_kbps: f64,
    pub rtt_ms: Option<f64>,
    pub loss_pct: f64,
}

impl HudTelemetry {
    pub fn apply_snapshot(&mut self, snap: &HudSnapshot) {
        self.elapsed = snap.elapsed.clone();
        self.transport = snap.transport.to_string();
        self.fps = snap.fps;
        self.bitrate_kbps = snap.bitrate_kbps;
        self.rtt_ms = snap.rtt_ms;
        self.loss_pct = snap.loss_pct;
        if !snap.resolution.is_empty() {
            self.resolution = snap.resolution.clone();
        }
    }

    pub fn summary_line(&self) -> String {
        if self.resolution.is_empty() {
            if self.phase_label.is_empty() {
                "正在协商媒体通道...".to_string()
            } else {
                self.phase_label.clone()
            }
        } else {
            let rtt = self
                .rtt_ms
                .map(|v| format!("{v:.0}ms"))
                .unwrap_or_else(|| "--".to_string());
            format!(
                "{} · {:.0} fps · {:.1} Mbps · RTT {} · 丢包 {:.1}% · {}",
                self.resolution,
                self.fps,
                self.bitrate_kbps / 1000.0,
                rtt,
                self.loss_pct,
                self.transport
            )
        }
    }
}

/// Bound device entry populated from `MyDeviceInfo`.
#[derive(Debug, Clone)]
pub struct DeviceItem {
    pub device_id: String,
    pub formatted_id: String,
    pub name: String,
    pub os: String,
    pub os_version: String,
    pub cpu_model: String,
    pub gpu_model: String,
    pub mac_address: String,
    pub total_memory_mb: u64,
    pub app_version: String,
    pub online: bool,
    pub in_session: bool,
    pub wol_capable: bool,
    pub hardware_summary: String,
}

impl From<&MyDeviceInfo> for DeviceItem {
    fn from(d: &MyDeviceInfo) -> Self {
        let name = if !d.alias.trim().is_empty() {
            d.alias.clone()
        } else if !d.hostname.trim().is_empty() {
            d.hostname.clone()
        } else {
            format!("设备 {}", d.device_id)
        };
        let formatted_id = if d.formatted_id.trim().is_empty() {
            format_device_id(&d.device_id)
        } else {
            d.formatted_id.clone()
        };
        let mut hw_parts = Vec::new();
        if !d.cpu_model.trim().is_empty() {
            hw_parts.push(d.cpu_model.clone());
        }
        if d.total_memory_mb > 0 {
            hw_parts.push(format!("{} GB", (d.total_memory_mb + 512) / 1024));
        }
        if !d.app_version.trim().is_empty() {
            hw_parts.push(format!("v{}", d.app_version));
        }
        Self {
            device_id: d.device_id.clone(),
            formatted_id,
            name,
            os: if d.os.is_empty() {
                "未知系统".to_string()
            } else {
                d.os.clone()
            },
            os_version: d.os_version.clone(),
            cpu_model: d.cpu_model.clone(),
            gpu_model: d.gpu_model.clone(),
            mac_address: d.mac_address.clone(),
            total_memory_mb: d.total_memory_mb,
            app_version: d.app_version.clone(),
            online: d.online,
            in_session: d.in_session,
            wol_capable: d.wol_capable,
            hardware_summary: hw_parts.join(" · "),
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_term_font_size() -> f32 {
    13.5
}

/// Persisted Windows client UI preferences (`win-prefs.json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WinLocalPrefs {
    pub theme: ThemeMode,
    pub favorites: Vec<String>,
    pub recent_codes: Vec<String>,
    pub lock_pin_hash: Option<String>,
    pub autostart: bool,
    pub proxy_url: String,
    #[serde(default = "default_true")]
    pub upnp_enabled: bool,
    pub host_require_approval: bool,
    pub privacy_custom_image_path: String,
    pub file_transfer_dir: String,
    #[serde(default = "default_term_font_size")]
    pub terminal_font_size: f32,
}

impl Default for WinLocalPrefs {
    fn default() -> Self {
        Self {
            theme: ThemeMode::default(),
            favorites: Vec::new(),
            recent_codes: Vec::new(),
            lock_pin_hash: None,
            autostart: false,
            proxy_url: String::new(),
            upnp_enabled: true,
            host_require_approval: false,
            privacy_custom_image_path: String::new(),
            file_transfer_dir: String::new(),
            terminal_font_size: default_term_font_size(),
        }
    }
}

impl WinLocalPrefs {
    pub fn path() -> PathBuf {
        config_dir().join("win-prefs.json")
    }

    pub fn load() -> Self {
        let Ok(bytes) = std::fs::read(Self::path()) else {
            return Self::default();
        };
        serde_json::from_slice(&bytes).unwrap_or_default()
    }

    pub fn save(&self) {
        let p = Self::path();
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(p, json);
        }
    }

    pub fn is_favorite(&self, device_id: &str) -> bool {
        self.favorites.iter().any(|id| id == device_id)
    }

    pub fn toggle_favorite(&mut self, device_id: &str) {
        if let Some(pos) = self.favorites.iter().position(|id| id == device_id) {
            self.favorites.remove(pos);
        } else {
            self.favorites.push(device_id.to_string());
        }
        self.save();
    }

    pub fn record_recent(&mut self, device_id: &str) {
        self.recent_codes.retain(|id| id != device_id);
        self.recent_codes.insert(0, device_id.to_string());
        self.recent_codes.truncate(12);
        self.save();
    }
}

/// Computes a deterministic salted FNV-1a/mix hash for local client lock PIN verification.
pub fn hash_lock_pin(pin: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in b"rc-win-lock-v1:".iter().chain(pin.as_bytes()) {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

/// Summary of the current client configuration & session state.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct ClientShellState {
    pub view: AppViewState,
    pub server: ServerConfig,
    pub account_email: String,
    pub status_message: String,
    pub strategy: ConnectionStrategy,
    pub codec_pref: CodecPreference,
    pub filter: DeviceFilter,
    pub search_query: String,
    pub selected_device_id: Option<String>,
    pub local_device_id: String,
    pub local_device_code: String,
    pub host_allow_remote: bool,
    pub session_watch_only: bool,
    pub session_muted: bool,
    pub session_privacy: bool,
    pub session_fullscreen: bool,
    pub hud: HudTelemetry,
    pub devices: Vec<DeviceItem>,
    pub prefs: WinLocalPrefs,
    pub is_locked: bool,
}

impl Default for ClientShellState {
    fn default() -> Self {
        let prefs = WinLocalPrefs::load();
        let is_locked = prefs.lock_pin_hash.is_some();
        Self {
            view: AppViewState::Login,
            server: ServerConfig::default(),
            account_email: String::new(),
            status_message: String::new(),
            strategy: ConnectionStrategy::Auto,
            codec_pref: CodecPreference::Auto,
            filter: DeviceFilter::All,
            search_query: String::new(),
            selected_device_id: None,
            local_device_id: String::new(),
            local_device_code: String::new(),
            host_allow_remote: true,
            session_watch_only: false,
            session_muted: false,
            session_privacy: false,
            session_fullscreen: false,
            hud: HudTelemetry::default(),
            devices: Vec::new(),
            prefs,
            is_locked,
        }
    }
}

#[allow(dead_code)]
impl ClientShellState {
    /// Transitions to the main workspace after authentication succeeds.
    pub fn enter_workspace(&mut self, cfg: ServerConfig, email: &str) {
        self.server = cfg;
        self.account_email = email.to_string();
        self.view = AppViewState::MainWorkspace;
        self.status_message = format!("已连接信令服务器: {}", self.server.server_host);
    }

    pub fn selected_device(&self) -> Option<&DeviceItem> {
        let sel = self.selected_device_id.as_deref()?;
        self.devices.iter().find(|d| d.device_id == sel)
    }

    /// Transitions to the remote session viewport for `target_device`.
    pub fn enter_remote_session(&mut self, target_device: impl Into<String>) {
        let target = target_device.into();
        self.hud = HudTelemetry::default();
        self.status_message = format!("正在远程控制: {target} ({})", self.strategy.label());
        self.view = AppViewState::RemoteSession {
            target_device: target,
        };
    }

    /// Returns to the main workspace when a remote session ends.
    pub fn leave_remote_session(&mut self) {
        self.view = AppViewState::MainWorkspace;
        self.session_watch_only = false;
        self.session_muted = false;
        self.session_privacy = false;
        self.session_fullscreen = false;
        self.hud = HudTelemetry::default();
        self.status_message = "会话已断开".to_string();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_state_transitions_work() {
        let mut state = ClientShellState::default();
        assert_eq!(state.view, AppViewState::Login);
        assert!(state.devices.is_empty());
        let mut cfg = ServerConfig::default();
        cfg.server_host = "rc.example.com".to_string();
        cfg.enabled = true;
        state.enter_workspace(cfg, "user@example.com");
        assert_eq!(state.view, AppViewState::MainWorkspace);
        assert!(state.server.enabled);
        state.enter_remote_session("123456789");
        assert!(matches!(state.view, AppViewState::RemoteSession { .. }));
        state.leave_remote_session();
        assert_eq!(state.view, AppViewState::MainWorkspace);
    }

    #[test]
    fn lock_pin_hash_is_deterministic() {
        assert_eq!(hash_lock_pin("123456"), hash_lock_pin("123456"));
        assert_ne!(hash_lock_pin("123456"), hash_lock_pin("654321"));
    }
}
