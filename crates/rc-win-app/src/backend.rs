//! Real `rc-client-core` backend integration (Auth, Device Bind/List, Signaling, Session).

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rc_client_core::auth_client::{
    default_auth_path, AuthHttpClient, AuthSessionManager, BindDeviceRequest,
    DeviceRegisterRequest, MyDeviceInfo, StoredAuthSession,
};
use rc_client_core::cert_manager::{CertManager, RcOwnerTicketVerifier};
use rc_client_core::display_ctrl::DisplayControlMsg;
use rc_client_core::host_bridge::{
    ActiveControllerSession, HostApprovalPrompt, HostHandle, HostUpdate, UiHostConfig,
    DEFAULT_HOST_PORT,
};
use rc_client_core::lan_discovery::{LanDiscoveryHandle, LanPeer};
use rc_client_core::platform::{device_hardware_info, PreallocatedRenderSurface};
use rc_client_core::proxy::{ProxyConfig, ProxyMode, ProxyProtocol};
use rc_client_core::server_config::{
    default_config_path, format_device_id, generate_device_key, load_from_path, parse_device_id_input,
    parse_server_input, save_to_path, ServerConfig, ServerConnectionState, ServerStatusSnapshot,
    DEFAULT_API_PORT, DEFAULT_RELAY_PORT, DEFAULT_SIGNAL_PORT,
};
use rc_client_core::session_bridge::{
    SessionCommand, SessionHandle, SessionMtlsBundle, SessionUpdate, ToolClientHandle,
    UiSessionConfig,
};
use rc_client_core::signal_client::{
    DeviceStatusEvent, SignalClientHandle, SignalClientOptions, TokenProvider, TokenRefresher,
    WolAckResult,
};
use rc_input::InputEvent;
use rc_session::auth::{OwnerTicketSigner, OwnerTicketVerifier};
use rc_tools::{FileEvent, PortMapRuleSnapshot, TerminalEvent};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::session_shell::ConnectionStrategy;

pub const WM_APP_BACKEND_EVENT: u32 = WM_APP + 10;

/// Asynchronous backend completion events posted back to the Win32 UI thread.
pub enum BackendEvent {
    ProbeOk {
        config: ServerConfig,
        latency_ms: u64,
        allow_registration: bool,
    },
    ProbeErr(String),
    AuthOk {
        config: ServerConfig,
        session: StoredAuthSession,
        local_device_id: String,
        devices: Vec<MyDeviceInfo>,
    },
    AuthErr(String),
    PasswordChangeRequired {
        config: ServerConfig,
        session: StoredAuthSession,
    },
    PasswordChangeErr(String),
    CertsCleared,
    DevicesRefreshed(Vec<MyDeviceInfo>),
    DevicesErr(String),
    DeviceActionErr(String),
    DeviceStatusChanged(DeviceStatusEvent),
    HostApprovalRequested(HostApprovalPrompt),
    HostApprovalCancelled(u64),
    ActiveControllersChanged(Vec<ActiveControllerSession>),
    WolResult(WolAckResult),
    WolErr(String),
    SignalStatus(ServerStatusSnapshot),
    SessionConnected {
        session_id: u64,
        target_id: String,
    },
    SessionFailed {
        session_id: u64,
        error: String,
    },
}

/// Holds live `rc-client-core` runtime handles (`AuthSessionManager`, `SignalClientHandle`, `SessionHandle`s).
pub struct ClientBackend {
    pub cert_mgr: Option<Arc<CertManager>>,
    pub auth_mgr: Arc<Mutex<Option<Arc<AuthSessionManager>>>>,
    pub signal: Arc<Mutex<Option<Arc<SignalClientHandle>>>>,
    pub host: Arc<Mutex<Option<HostHandle>>>,
    pub lan: Arc<Mutex<Option<LanDiscoveryHandle>>>,
    pub sessions: Arc<Mutex<HashMap<u64, SessionHandle>>>,
    next_session_id: AtomicU64,
}

impl ClientBackend {
    pub fn new() -> Self {
        let cert_mgr = CertManager::default_dir().ok().map(Arc::new);
        let instance_id = std::process::id() as u64;
        let lan = LanDiscoveryHandle::spawn(instance_id, local_hostname());
        Self {
            cert_mgr,
            auth_mgr: Arc::new(Mutex::new(None)),
            signal: Arc::new(Mutex::new(None)),
            host: Arc::new(Mutex::new(None)),
            lan: Arc::new(Mutex::new(Some(lan))),
            sessions: Arc::new(Mutex::new(HashMap::new())),
            next_session_id: AtomicU64::new(1),
        }
    }

    pub fn alloc_session_id(&self) -> u64 {
        self.next_session_id.fetch_add(1, Ordering::Relaxed)
    }

    pub fn load_saved_config(&self) -> ServerConfig {
        let mut cfg = load_from_path(&default_config_path());
        if cfg.device_key.trim().is_empty() {
            cfg.device_key = generate_device_key();
        }
        cfg
    }

    pub fn ensure_auth_manager(&self, cfg: &ServerConfig) -> Option<Arc<AuthSessionManager>> {
        if let Ok(guard) = self.auth_mgr.lock() {
            if let Some(existing) = guard.as_ref() {
                existing.update_server_config(cfg.clone());
                return Some(existing.clone());
            }
        }
        let cert = self.cert_mgr.clone()?;
        let mgr = Arc::new(AuthSessionManager::new(
            cfg.clone(),
            default_auth_path(),
            cert,
        ));
        let _ = mgr.reload_session_from_disk_without_cert_check();
        if let Ok(mut guard) = self.auth_mgr.lock() {
            *guard = Some(mgr.clone());
        }
        Some(mgr)
    }

    pub fn try_restore_session(&self, hwnd: HWND, cfg: &ServerConfig) {
        if !cfg.is_configured() {
            return;
        }
        let Some(mgr) = self.ensure_auth_manager(cfg) else {
            return;
        };
        let Some(sess) = mgr.current_session() else {
            return;
        };
        let mut cfg_c = cfg.clone();
        let cert_c = self.cert_mgr.clone();
        let signal_slot = self.signal.clone();
        let host_slot = self.host.clone();
        let hwnd_raw = hwnd.0 as usize;

        if sess.must_change_password {
            post_event(
                hwnd_raw,
                BackendEvent::PasswordChangeRequired {
                    config: cfg_c,
                    session: sess,
                },
            );
            return;
        }

        std::thread::spawn(move || {
            let token = match mgr.ensure_valid_access_token() {
                Ok(t) => t,
                Err(err) if err.is_password_change_required() => {
                    post_event(
                        hwnd_raw,
                        BackendEvent::PasswordChangeRequired {
                            config: cfg_c,
                            session: sess,
                        },
                    );
                    return;
                }
                Err(err) => {
                    post_event(hwnd_raw, BackendEvent::AuthErr(format!("会话已过期，请重新登录: {err}")));
                    return;
                }
            };
            let fresh_sess = mgr.current_session().unwrap_or(sess);
            if fresh_sess.must_change_password {
                post_event(
                    hwnd_raw,
                    BackendEvent::PasswordChangeRequired {
                        config: cfg_c,
                        session: fresh_sess,
                    },
                );
                return;
            }
            let http = match AuthHttpClient::from_server_config(&cfg_c) {
                Ok(h) => h,
                Err(e) => {
                    post_event(hwnd_raw, BackendEvent::AuthErr(e.to_string()));
                    return;
                }
            };
            if cfg_c
                .server_auth_pubkey_hex
                .as_deref()
                .unwrap_or("")
                .trim()
                .is_empty()
            {
                if let Ok(bundle) = http.fetch_ca_bundle() {
                    if !bundle.auth_pubkey_hex.trim().is_empty() {
                        cfg_c.server_auth_pubkey_hex = Some(bundle.auth_pubkey_hex);
                        let _ = save_to_path(&default_config_path(), &cfg_c);
                        mgr.update_server_config(cfg_c.clone());
                    }
                }
            }
            let local_id = cfg_c.cached_device_id.clone().unwrap_or_default();
            if !local_id.is_empty() {
                let _ = mgr.ensure_device_cert(&local_id);
            }
            match http.list_my_devices(&token) {
                Ok(devices) => {
                    spawn_signal(hwnd_raw, &cfg_c, &mgr, &signal_slot, &host_slot);
                    post_event(
                        hwnd_raw,
                        BackendEvent::AuthOk {
                            config: cfg_c,
                            session: fresh_sess,
                            local_device_id: local_id,
                            devices,
                        },
                    );
                }
                Err(err) => {
                    let _ = cert_c;
                    spawn_signal(hwnd_raw, &cfg_c, &mgr, &signal_slot, &host_slot);
                    post_event(
                        hwnd_raw,
                        BackendEvent::AuthOk {
                            config: cfg_c,
                            session: fresh_sess,
                            local_device_id: local_id,
                            devices: Vec::new(),
                        },
                    );
                    post_event(hwnd_raw, BackendEvent::DevicesErr(err.to_string()));
                }
            }
        });
    }

    pub fn probe_server(&self, hwnd: HWND, raw_host: String, prev_cfg: ServerConfig) {
        let hwnd_raw = hwnd.0 as usize;
        let cert_opt = self.cert_mgr.clone();
        let auth_mgr_opt = self.auth_mgr.lock().ok().and_then(|g| g.clone());
        let signal_slot = self.signal.clone();
        std::thread::spawn(move || {
            let (host, signal_port) = match parse_server_input(&raw_host, DEFAULT_SIGNAL_PORT) {
                Ok(v) => v,
                Err(e) => {
                    post_event(hwnd_raw, BackendEvent::ProbeErr(e));
                    return;
                }
            };
            let mut cfg = prev_cfg.clone();
            cfg.enabled = true;
            cfg.server_host = host;
            cfg.signal_port = signal_port;
            cfg.ca_cert_pem = None;
            cfg.ca_fingerprint_sha256 = None;
            cfg.server_auth_pubkey_hex = None;
            if cfg.relay_port == 0 {
                cfg.relay_port = DEFAULT_RELAY_PORT;
            }
            if cfg.api_port == 0 {
                cfg.api_port = DEFAULT_API_PORT;
            }
            cfg.use_https = true;
            if cfg.device_key.trim().is_empty() {
                cfg.device_key = generate_device_key();
            }

            let http = match AuthHttpClient::from_server_config(&cfg) {
                Ok(h) => h,
                Err(e) => {
                    post_event(hwnd_raw, BackendEvent::ProbeErr(e.to_string()));
                    return;
                }
            };
            match http.probe_server(None) {
                Ok(probe) => {
                    if let Some(ca) = &probe.ca_bundle {
                        if !ca.ca_cert_pem.trim().is_empty() {
                            cfg.ca_cert_pem = Some(ca.ca_cert_pem.clone());
                        }
                        if !ca.auth_pubkey_hex.trim().is_empty() {
                            cfg.server_auth_pubkey_hex = Some(ca.auth_pubkey_hex.clone());
                        }
                    }
                    if let Some(fp) = &probe.tls_leaf_fingerprint_sha256 {
                        cfg.ca_fingerprint_sha256 = Some(fp.clone());
                    }
                    let server_changed =
                        !prev_cfg.server_host.trim().eq_ignore_ascii_case(cfg.server_host.trim())
                            || prev_cfg.signal_port != cfg.signal_port;
                    let ca_changed = prev_cfg
                        .ca_fingerprint_sha256
                        .as_deref()
                        .is_some_and(|old_fp| cfg.ca_fingerprint_sha256.as_deref() != Some(old_fp));
                    if server_changed || ca_changed {
                        cfg.cached_device_id = None;
                        if let Ok(mut guard) = signal_slot.lock() {
                            *guard = None;
                        }
                        if let Some(mgr) = auth_mgr_opt {
                            mgr.wipe_local_credentials();
                        } else if let Some(ref cert) = cert_opt {
                            let _ = cert.clear_device_cert();
                            let _ = std::fs::remove_file(default_auth_path());
                        }
                    }
                    let _ = save_to_path(&default_config_path(), &cfg);
                    post_event(
                        hwnd_raw,
                        BackendEvent::ProbeOk {
                            config: cfg,
                            latency_ms: probe.latency_ms,
                            allow_registration: probe.allow_registration,
                        },
                    );
                }
                Err(e) => {
                    post_event(hwnd_raw, BackendEvent::ProbeErr(e.to_string()));
                }
            }
        });
    }

    pub fn authenticate(
        &self,
        hwnd: HWND,
        cfg: ServerConfig,
        email: String,
        password: String,
        is_register: bool,
    ) {
        let Some(mgr) = self.ensure_auth_manager(&cfg) else {
            post_event(
                hwnd.0 as usize,
                BackendEvent::AuthErr("证书管理器初始化失败".to_string()),
            );
            return;
        };
        let cert_opt = self.cert_mgr.clone();
        let signal_slot = self.signal.clone();
        let host_slot = self.host.clone();
        let hwnd_raw = hwnd.0 as usize;

        std::thread::spawn(move || {
            let hostname = local_hostname();
            let session_res = if is_register {
                mgr.register(&email, &password, None, Some(&hostname), Some("windows"))
            } else {
                mgr.login(&email, &password, Some(&hostname), Some("windows"))
            };
            let session = match session_res {
                Ok(s) => s,
                Err(e) => {
                    post_event(hwnd_raw, BackendEvent::AuthErr(e.to_string()));
                    return;
                }
            };
            if session.must_change_password {
                let _ = save_to_path(&default_config_path(), &cfg);
                post_event(
                    hwnd_raw,
                    BackendEvent::PasswordChangeRequired {
                        config: cfg,
                        session,
                    },
                );
                return;
            }
            complete_login_and_sync_devices(
                hwnd_raw,
                cfg,
                mgr,
                cert_opt,
                signal_slot,
                host_slot,
                session,
            );
        });
    }

    pub fn change_password(
        &self,
        hwnd: HWND,
        cfg: ServerConfig,
        current_password: String,
        new_password: String,
    ) {
        let Some(mgr) = self.ensure_auth_manager(&cfg) else {
            post_event(
                hwnd.0 as usize,
                BackendEvent::PasswordChangeErr("认证管理器未初始化".to_string()),
            );
            return;
        };
        let cert_opt = self.cert_mgr.clone();
        let signal_slot = self.signal.clone();
        let host_slot = self.host.clone();
        let hwnd_raw = hwnd.0 as usize;

        std::thread::spawn(move || {
            let session = match mgr.change_password(&current_password, &new_password) {
                Ok(s) => s,
                Err(e) => {
                    post_event(hwnd_raw, BackendEvent::PasswordChangeErr(e.to_string()));
                    return;
                }
            };
            complete_login_and_sync_devices(
                hwnd_raw,
                cfg,
                mgr,
                cert_opt,
                signal_slot,
                host_slot,
                session,
            );
        });
    }

    pub fn clear_old_certs(&self, hwnd: HWND, mut cfg: ServerConfig) -> ServerConfig {
        self.stop_host();
        self.disconnect_all();
        if let Ok(mut guard) = self.signal.lock() {
            *guard = None;
        }
        cfg.ca_cert_pem = None;
        cfg.ca_fingerprint_sha256 = None;
        cfg.server_auth_pubkey_hex = None;
        cfg.cached_device_id = None;
        if let Some(mgr) = self.ensure_auth_manager(&cfg) {
            mgr.wipe_local_credentials();
        } else if let Some(ref cert) = self.cert_mgr {
            let _ = cert.clear_device_cert();
            let _ = std::fs::remove_file(default_auth_path());
        }
        let _ = save_to_path(&default_config_path(), &cfg);
        post_event(hwnd.0 as usize, BackendEvent::CertsCleared);
        cfg
    }

    pub fn refresh_devices(&self, hwnd: HWND, cfg: ServerConfig) {
        let Some(mgr) = self.auth_mgr.lock().ok().and_then(|g| g.clone()) else {
            return;
        };
        let Some(sess) = mgr.current_session() else {
            return;
        };
        let hwnd_raw = hwnd.0 as usize;
        std::thread::spawn(move || {
            let Ok(http) = AuthHttpClient::from_server_config(&cfg) else {
                return;
            };
            match http.list_my_devices(&sess.access_token) {
                Ok(list) => post_event(hwnd_raw, BackendEvent::DevicesRefreshed(list)),
                Err(e) => post_event(hwnd_raw, BackendEvent::DevicesErr(e.to_string())),
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn connect_remote(
        &self,
        session_hwnd: HWND,
        session_id: u64,
        raw_target: String,
        password: Option<String>,
        strategy: ConnectionStrategy,
        viewport_hwnd: HWND,
        self_device_id: String,
        watch_only: bool,
    ) {
        self.connect_session_inner(
            session_hwnd,
            session_id,
            raw_target,
            password,
            strategy,
            Some(viewport_hwnd),
            self_device_id,
            false,
            watch_only,
        );
    }

    pub fn connect_tools_session(
        &self,
        tool_hwnd: HWND,
        session_id: u64,
        raw_target: String,
        password: Option<String>,
        strategy: ConnectionStrategy,
        self_device_id: String,
    ) {
        self.connect_session_inner(
            tool_hwnd,
            session_id,
            raw_target,
            password,
            strategy,
            None,
            self_device_id,
            true,
            false,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn connect_direct(
        &self,
        session_hwnd: HWND,
        session_id: u64,
        addr: SocketAddr,
        password: Option<String>,
        viewport_hwnd: Option<HWND>,
        self_device_id: String,
        tools_only: bool,
        watch_only: bool,
    ) {
        let hwnd_raw = session_hwnd.0 as usize;
        let vp_ptr = viewport_hwnd.map(|h| h.0 as usize).unwrap_or(0);
        let sessions_map = self.sessions.clone();
        std::thread::spawn(move || {
            let ui_cfg = UiSessionConfig {
                connect_addr: addr,
                password: password.filter(|p| !p.is_empty()),
                watch_only,
                prefer_hardware: !tools_only,
                audio_enabled: !tools_only,
                clipboard_enabled: !tools_only,
                tools_only,
                connection_mode: ConnectionStrategy::P2pOnly.to_core_mode(),
                encrypt_connection: false,
                self_device_id: if self_device_id.is_empty() {
                    None
                } else {
                    Some(self_device_id)
                },
                self_device_name: Some(local_hostname()),
                self_os: Some("windows".to_string()),
                ..UiSessionConfig::default()
            };
            let handle = if tools_only || vp_ptr == 0 {
                SessionHandle::spawn(ui_cfg)
            } else {
                let surface = PreallocatedRenderSurface::new(vp_ptr, ());
                SessionHandle::spawn_with_surface(ui_cfg, Some(surface))
            };
            if let Ok(mut guard) = sessions_map.lock() {
                if let Some(prev) = guard.insert(session_id, handle) {
                    prev.join();
                }
            }
            post_event(
                hwnd_raw,
                BackendEvent::SessionConnected {
                    session_id,
                    target_id: addr.to_string(),
                },
            );
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn connect_session_inner(
        &self,
        session_hwnd: HWND,
        session_id: u64,
        raw_target: String,
        password: Option<String>,
        strategy: ConnectionStrategy,
        viewport_hwnd: Option<HWND>,
        self_device_id: String,
        tools_only: bool,
        watch_only: bool,
    ) {
        let hwnd_raw = session_hwnd.0 as usize;
        let fail = |msg: String| {
            post_event(
                hwnd_raw,
                BackendEvent::SessionFailed {
                    session_id,
                    error: msg,
                },
            );
        };
        let Some(target_id) = parse_device_id_input(&raw_target) else {
            fail("请输入有效的 9 位数字设备码".to_string());
            return;
        };
        let signal_opt = self.signal.lock().ok().and_then(|g| g.clone());
        let Some(signal) = signal_opt else {
            fail("信令通道尚未就绪，请先确认服务器连接".to_string());
            return;
        };
        let auth_mgr_opt = self.auth_mgr.lock().ok().and_then(|g| g.clone());
        let Some(auth_mgr) = auth_mgr_opt else {
            fail("认证管理器尚未初始化，请重新登录".to_string());
            return;
        };
        let sessions_map = self.sessions.clone();
        let vp_ptr = viewport_hwnd.map(|h| h.0 as usize).unwrap_or(0);

        std::thread::spawn(move || {
            let post_fail = |msg: String| {
                post_event(
                    hwnd_raw,
                    BackendEvent::SessionFailed {
                        session_id,
                        error: msg,
                    },
                );
            };
            // Ensure device cert is issued before starting mTLS session/relay.
            if !self_device_id.is_empty() {
                let _ = auth_mgr.ensure_device_cert(&self_device_id);
            }

            // Wait up to 5 seconds if the signaling TLS/register handshake is still in progress.
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            loop {
                let st = signal.status();
                match st.state {
                    ServerConnectionState::Connected => break,
                    ServerConnectionState::Error => {
                        let detail = st
                            .error_message
                            .unwrap_or_else(|| "信令连接失败".to_string());
                        post_fail(detail);
                        return;
                    }
                    ServerConnectionState::Disabled => {
                        post_fail("信令服务器未启用或配置不完整".to_string());
                        return;
                    }
                    ServerConnectionState::Connecting => {
                        if std::time::Instant::now() >= deadline {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            }

            let grant = match signal.request_connect(&target_id, Duration::from_secs(10)) {
                Ok(g) => g,
                Err(e) => {
                    post_fail(format!("信令建连失败: {e}"));
                    return;
                }
            };

            let cfg = auth_mgr.server_config();
            let Some(ca_cert_pem) = cfg.ca_cert_pem.clone() else {
                post_fail("服务器 CA 证书缺失，请重新探测服务器".to_string());
                return;
            };
            let cert_mgr = auth_mgr.cert_manager();
            let Some((cert_pem, _)) = cert_mgr.load_device_cert() else {
                post_fail("本机设备证书缺失，请重新登录".to_string());
                return;
            };
            let key_pem = match cert_mgr.tls_key_pem() {
                Ok(k) => k,
                Err(e) => {
                    post_fail(format!("读取设备私钥失败: {e}"));
                    return;
                }
            };
            let local_user_id = match auth_mgr.current_session() {
                Some(s) => s.user_id,
                None => {
                    post_fail("登录会话已失效，请重新登录".to_string());
                    return;
                }
            };
            let mtls_config = SessionMtlsBundle {
                ca_cert_pem,
                cert_pem,
                key_pem,
                local_user_id,
                expected_peer_device_id: None,
                expected_peer_user_id: None,
            };
            let owner_signer = match grant
                .owner_grant
                .clone()
                .map(|g| cert_mgr.create_owner_ticket_signer(g))
                .transpose()
            {
                Ok(s) => s.map(|signer| Arc::new(signer) as Arc<dyn OwnerTicketSigner>),
                Err(e) => {
                    post_fail(format!("构造 OwnerTicket 失败: {e}"));
                    return;
                }
            };
            let connect_addr = grant
                .peer_public_addr
                .as_deref()
                .and_then(|addr| addr.parse::<SocketAddr>().ok())
                .unwrap_or_else(|| SocketAddr::from(([127, 0, 0, 1], 9901)));

            let ui_cfg = UiSessionConfig {
                connect_addr,
                password: password.filter(|p| !p.is_empty()),
                watch_only,
                prefer_hardware: !tools_only,
                audio_enabled: !tools_only,
                clipboard_enabled: !tools_only,
                tools_only,
                connection_mode: strategy.to_core_mode(),
                relay_grant: Some(grant),
                encrypt_connection: true,
                mtls_config: Some(mtls_config),
                owner_signer,
                signal_client: Some(signal),
                target_device_id: Some(target_id.clone()),
                self_device_id: if self_device_id.is_empty() {
                    None
                } else {
                    Some(self_device_id)
                },
                self_device_name: Some(local_hostname()),
                self_os: Some("windows".to_string()),
                ..UiSessionConfig::default()
            };

            let handle = if tools_only || vp_ptr == 0 {
                SessionHandle::spawn(ui_cfg)
            } else {
                let surface = PreallocatedRenderSurface::new(vp_ptr, ());
                SessionHandle::spawn_with_surface(ui_cfg, Some(surface))
            };
            if let Ok(mut guard) = sessions_map.lock() {
                if let Some(prev) = guard.insert(session_id, handle) {
                    prev.join();
                }
            }
            post_event(
                hwnd_raw,
                BackendEvent::SessionConnected {
                    session_id,
                    target_id: format_device_id(&target_id),
                },
            );
        });
    }

    pub fn disconnect_session(&self, session_id: u64) {
        self.disconnect_session_with_lock(session_id, false);
    }

    pub fn disconnect_session_with_lock(&self, session_id: u64, lock_screen: bool) {
        if let Ok(mut guard) = self.sessions.lock() {
            if let Some(handle) = guard.remove(&session_id) {
                drop(guard);
                if lock_screen {
                    handle.request_lock_on_disconnect();
                    handle.detach_and_abort(std::time::Duration::from_millis(250));
                } else {
                    handle.join();
                }
            }
        }
    }

    pub fn disconnect_all(&self) {
        if let Ok(mut guard) = self.sessions.lock() {
            let all: Vec<SessionHandle> = guard.drain().map(|(_, h)| h).collect();
            drop(guard);
            for handle in all {
                handle.join();
            }
        }
    }

    pub fn poll_session_updates(&self, session_id: u64) -> Vec<SessionUpdate> {
        let mut out = Vec::new();
        if let Ok(guard) = self.sessions.lock() {
            if let Some(handle) = guard.get(&session_id) {
                while let Some(ev) = handle.try_recv_update() {
                    out.push(ev);
                }
            }
        }
        out
    }

    pub fn send_input(&self, session_id: u64, ev: InputEvent) {
        if let Ok(guard) = self.sessions.lock() {
            if let Some(handle) = guard.get(&session_id) {
                handle.send_input(ev);
            }
        }
    }

    pub fn set_watch_only(&self, session_id: u64, enabled: bool) {
        if let Ok(guard) = self.sessions.lock() {
            if let Some(handle) = guard.get(&session_id) {
                handle.set_watch_only(enabled);
            }
        }
    }

    pub fn request_idr(&self, session_id: u64) {
        if let Ok(guard) = self.sessions.lock() {
            if let Some(handle) = guard.get(&session_id) {
                handle.request_idr();
            }
        }
    }

    pub fn send_session_command(
        &self,
        session_id: u64,
        cmd: rc_client_core::session_bridge::SessionCommand,
    ) {
        if let Ok(guard) = self.sessions.lock() {
            if let Some(handle) = guard.get(&session_id) {
                handle.send(cmd);
            }
        }
    }

    pub fn with_tools<R>(
        &self,
        session_id: u64,
        f: impl FnOnce(&ToolClientHandle) -> Result<R, String>,
    ) -> Result<R, String> {
        let guard = self.sessions.lock().map_err(|_| "会话状态锁异常".to_string())?;
        let handle = guard
            .get(&session_id)
            .ok_or_else(|| "工具通道尚未建立".to_string())?;
        let tools = handle.tools();
        f(&tools)
    }

    pub fn poll_tools_events(
        &self,
        session_id: u64,
    ) -> (
        Vec<FileEvent>,
        Vec<TerminalEvent>,
        Option<Vec<PortMapRuleSnapshot>>,
    ) {
        let mut file_events = Vec::new();
        let mut term_events = Vec::new();
        let mut portmap_rules = None;
        if let Ok(guard) = self.sessions.lock() {
            if let Some(handle) = guard.get(&session_id) {
                while let Some(ev) = handle.try_recv_file_event() {
                    file_events.push(ev);
                }
                while let Some(ev) = handle.try_recv_terminal_event() {
                    term_events.push(ev);
                }
                if let Some(rules) = handle.take_portmap_update() {
                    portmap_rules = Some(rules);
                }
            }
        }
        (file_events, term_events, portmap_rules)
    }

    pub fn list_lan_peers(&self) -> Vec<LanPeer> {
        self.lan
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|l| l.peers()))
            .unwrap_or_default()
    }

    pub fn rename_device(
        &self,
        hwnd: HWND,
        cfg: ServerConfig,
        device_id: String,
        new_alias: String,
    ) {
        let Some(mgr) = self.auth_mgr.lock().ok().and_then(|g| g.clone()) else {
            return;
        };
        let hwnd_raw = hwnd.0 as usize;
        std::thread::spawn(move || {
            let Ok(http) = AuthHttpClient::from_server_config(&cfg) else {
                post_event(hwnd_raw, BackendEvent::DeviceActionErr("HTTP 客户端初始化失败".to_string()));
                return;
            };
            let token = match mgr.ensure_valid_access_token() {
                Ok(t) => t,
                Err(e) => {
                    post_event(hwnd_raw, BackendEvent::DeviceActionErr(e.to_string()));
                    return;
                }
            };
            match http.rename_device(&token, &device_id, new_alias.trim()) {
                Ok(_) => match http.list_my_devices(&token) {
                    Ok(list) => post_event(hwnd_raw, BackendEvent::DevicesRefreshed(list)),
                    Err(e) => post_event(hwnd_raw, BackendEvent::DeviceActionErr(e.to_string())),
                },
                Err(e) => post_event(hwnd_raw, BackendEvent::DeviceActionErr(format!("重命名失败: {e}"))),
            }
        });
    }

    pub fn remove_device(&self, hwnd: HWND, cfg: ServerConfig, device_id: String) {
        let Some(mgr) = self.auth_mgr.lock().ok().and_then(|g| g.clone()) else {
            return;
        };
        let hwnd_raw = hwnd.0 as usize;
        std::thread::spawn(move || {
            let Ok(http) = AuthHttpClient::from_server_config(&cfg) else {
                post_event(hwnd_raw, BackendEvent::DeviceActionErr("HTTP 客户端初始化失败".to_string()));
                return;
            };
            let token = match mgr.ensure_valid_access_token() {
                Ok(t) => t,
                Err(e) => {
                    post_event(hwnd_raw, BackendEvent::DeviceActionErr(e.to_string()));
                    return;
                }
            };
            match http.remove_device(&token, &device_id) {
                Ok(()) => match http.list_my_devices(&token) {
                    Ok(list) => post_event(hwnd_raw, BackendEvent::DevicesRefreshed(list)),
                    Err(e) => post_event(hwnd_raw, BackendEvent::DeviceActionErr(e.to_string())),
                },
                Err(e) => post_event(hwnd_raw, BackendEvent::DeviceActionErr(format!("移除设备失败: {e}"))),
            }
        });
    }

    pub fn request_wol(&self, hwnd: HWND, device_id: String) {
        let Some(sig) = self.signal.lock().ok().and_then(|g| g.clone()) else {
            post_event(hwnd.0 as usize, BackendEvent::WolErr("信令未连接".to_string()));
            return;
        };
        let hwnd_raw = hwnd.0 as usize;
        std::thread::spawn(move || {
            match sig.request_wol(&device_id, Duration::from_secs(6)) {
                Ok(res) => post_event(hwnd_raw, BackendEvent::WolResult(res)),
                Err(e) => post_event(hwnd_raw, BackendEvent::WolErr(e.message)),
            }
        });
    }

    pub fn set_upnp_enabled(&self, enabled: bool) {
        if let Ok(guard) = self.signal.lock() {
            if let Some(ref sig) = *guard {
                sig.set_upnp_enabled(enabled);
            }
        }
    }

    pub fn set_proxy_url(&self, raw: &str) -> Result<(), String> {
        let trimmed = raw.trim();
        let proxy_opt = if trimmed.is_empty() {
            None
        } else {
            let (protocol, rest) = if let Some(r) = trimmed.strip_prefix("socks5://") {
                (ProxyProtocol::Socks5, r)
            } else if let Some(r) = trimmed.strip_prefix("http://") {
                (ProxyProtocol::Http, r)
            } else {
                (ProxyProtocol::Http, trimmed)
            };
            let (host, port_str) = rest
                .rsplit_once(':')
                .ok_or_else(|| "代理格式应为 host:port 或 socks5://host:port".to_string())?;
            let port: u16 = port_str
                .trim()
                .parse()
                .map_err(|_| "代理端口无效".to_string())?;
            let cfg = ProxyConfig {
                mode: ProxyMode::Manual,
                protocol: Some(protocol),
                host: host.trim().to_string(),
                port,
                username: None,
                password: None,
            };
            cfg.validate().map_err(|e| format!("{e:?}"))?;
            Some(cfg)
        };
        if let Ok(guard) = self.signal.lock() {
            if let Some(ref sig) = *guard {
                sig.set_proxy_config(proxy_opt);
            }
        }
        Ok(())
    }

    pub fn set_host_password(&self, password: Option<String>, auto_rotate: bool) {
        if let Ok(guard) = self.host.lock() {
            if let Some(ref host) = *guard {
                host.set_password_mode(password, auto_rotate);
            }
        }
    }

    pub fn set_host_file_transfer_dir(&self, dir: Option<std::path::PathBuf>) {
        if let Ok(guard) = self.host.lock() {
            if let Some(ref host) = *guard {
                host.set_file_transfer_dir(dir);
            }
        }
    }

    pub fn respond_host_approval(&self, generation: u64, accepted: bool) {
        if let Ok(guard) = self.host.lock() {
            if let Some(ref host) = *guard {
                let _ = host.respond_approval(generation, accepted);
            }
        }
    }

    pub fn disconnect_active_controllers(&self) {
        if let Ok(guard) = self.host.lock() {
            if let Some(ref host) = *guard {
                host.disconnect_client();
            }
        }
    }

    pub fn send_session_display_ctrl(&self, session_id: u64, msg: DisplayControlMsg) {
        if let Ok(guard) = self.sessions.lock() {
            if let Some(handle) = guard.get(&session_id) {
                handle.send_display_ctrl(msg);
            }
        }
    }

    pub fn submit_terminal_unlock(&self, session_id: u64, password: String) {
        if let Ok(guard) = self.sessions.lock() {
            if let Some(handle) = guard.get(&session_id) {
                handle.submit_terminal_unlock(password, None);
            }
        }
    }

    pub fn start_host(
        &self,
        allow_remote_assist: bool,
        password: Option<String>,
        require_approval: bool,
        file_transfer_dir: Option<std::path::PathBuf>,
    ) -> Result<SocketAddr, String> {
        let signal_client = self.signal.lock().ok().and_then(|g| g.clone());
        let auth_mgr_opt = self.auth_mgr.lock().ok().and_then(|g| g.clone());

        let (owner_verifier, mtls_config) = if let Some(ref mgr) = auth_mgr_opt {
            let cfg = mgr.server_config();
            let sess = mgr.current_session();
            let sig_did = signal_client.as_ref().and_then(|s| s.status().device_id);
            let effective_did = cfg
                .cached_device_id
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
                .or(sig_did);
            let owner_verifier = match (
                cfg.server_auth_pubkey_hex.as_deref(),
                sess.as_ref(),
                effective_did,
            ) {
                (Some(pub_hex), Some(s), Some(did)) if !pub_hex.trim().is_empty() && !did.trim().is_empty() => {
                    RcOwnerTicketVerifier::new(pub_hex, s.user_id.clone(), did)
                        .ok()
                        .map(|v| Arc::new(v) as Arc<dyn OwnerTicketVerifier>)
                }
                _ => None,
            };
            let cert_mgr = mgr.cert_manager();
            let mtls_config = match (
                cfg.ca_cert_pem,
                cert_mgr.load_device_cert(),
                cert_mgr.tls_key_pem().ok(),
                sess.as_ref(),
            ) {
                (Some(ca_cert_pem), Some((cert_pem, _)), Some(key_pem), Some(s)) => Some(SessionMtlsBundle {
                    ca_cert_pem,
                    cert_pem,
                    key_pem,
                    local_user_id: s.user_id.clone(),
                    expected_peer_device_id: None,
                    expected_peer_user_id: None,
                }),
                _ => None,
            };
            (owner_verifier, mtls_config)
        } else {
            (None, None)
        };

        if let Some(ref sig) = signal_client {
            let _ = sig.set_allow_remote_control(true);
            let _ = sig.set_allow_remote_assist(allow_remote_assist);
        }

        let accept_mtls_lan = mtls_config.is_some();
        let has_owner_verifier = owner_verifier.is_some();
        let has_mtls = mtls_config.is_some();
        let has_signal = signal_client.is_some();
        let mut guard = self.host.lock().map_err(|_| "被控端状态锁异常".to_string())?;
        if let Some(handle) = guard.as_ref() {
            handle.set_allow_owner_control(true);
            handle.set_allow_remote_assist(allow_remote_assist);
            handle.set_password_mode(password, false);
            handle.set_file_transfer_dir(file_transfer_dir);
            handle.set_owner_verifier(owner_verifier);
            handle.set_mtls_config(mtls_config, accept_mtls_lan);
            handle.set_signal_client(signal_client);
            let addr = handle.listen_addr();
            if let Ok(lan_guard) = self.lan.lock() {
                if let Some(ref lan) = *lan_guard {
                    lan.set_advertising(Some((addr.port(), allow_remote_assist)));
                }
            }
            tracing::info!(%addr, has_owner_verifier, has_mtls, accept_mtls_lan, has_signal, allow_remote_assist, "updated running HostHandle");
            return Ok(addr);
        }

        let handle = HostHandle::spawn(UiHostConfig {
            listen_addr: SocketAddr::from(([0, 0, 0, 0], DEFAULT_HOST_PORT)),
            password,
            approval_timeout_us: rc_session::auth::DEFAULT_AUTH_TIMEOUT_US,
            prefer_hardware: true,
            require_approval,
            auto_accept_with_password: true,
            auto_rotate_password: false,
            clipboard_enabled: true,
            audio_enabled: true,
            allow_owner_control: true,
            allow_remote_assist,
            owner_verifier,
            mtls_config,
            accept_mtls_lan,
            forbid_passwordless_auto_approve: false,
            file_transfer_dir,
            allow_assist_file_transfer: true,
            signal_client,
        })?;
        let addr = handle.listen_addr();
        if let Ok(lan_guard) = self.lan.lock() {
            if let Some(ref lan) = *lan_guard {
                lan.set_advertising(Some((addr.port(), allow_remote_assist)));
            }
        }
        tracing::info!(%addr, has_owner_verifier, has_mtls, accept_mtls_lan, has_signal, allow_remote_assist, "spawned HostHandle");
        *guard = Some(handle);
        Ok(addr)
    }

    pub fn stop_host(&self) {
        if let Ok(lan_guard) = self.lan.lock() {
            if let Some(ref lan) = *lan_guard {
                lan.set_advertising(None);
            }
        }
        if let Ok(guard) = self.signal.lock() {
            if let Some(ref sig) = *guard {
                let _ = sig.set_allow_remote_assist(false);
            }
        }
        if let Ok(mut guard) = self.host.lock() {
            if let Some(mut handle) = guard.take() {
                handle.stop();
            }
        }
    }

    pub fn logout(&self, device_id: Option<&str>) {
        self.stop_host();
        self.disconnect_all();
        if let Ok(mut guard) = self.signal.lock() {
            *guard = None;
        }
        if let Ok(guard) = self.auth_mgr.lock() {
            if let Some(mgr) = guard.as_ref() {
                let _ = mgr.logout(device_id);
            }
        }
    }
}

fn complete_login_and_sync_devices(
    hwnd_raw: usize,
    mut cfg: ServerConfig,
    mgr: Arc<AuthSessionManager>,
    cert_opt: Option<Arc<CertManager>>,
    signal_slot: Arc<Mutex<Option<Arc<SignalClientHandle>>>>,
    host_slot: Arc<Mutex<Option<HostHandle>>>,
    session: StoredAuthSession,
) {
    let http = match AuthHttpClient::from_server_config(&cfg) {
        Ok(h) => h,
        Err(e) => {
            post_event(hwnd_raw, BackendEvent::AuthErr(e.to_string()));
            return;
        }
    };

    if cfg.device_key.trim().is_empty() {
        cfg.device_key = generate_device_key();
    }
    let hostname = local_hostname();
    let hw = device_hardware_info();
    let pubkey = cert_opt
        .as_ref()
        .map(|c| c.device_pubkey_hex())
        .unwrap_or_default();

    let reg_req = DeviceRegisterRequest {
        device_key: cfg.device_key.clone(),
        hostname: Some(hostname.clone()),
        os: Some("windows".to_string()),
        app_version: Some(env!("CARGO_PKG_VERSION").to_string()),
        arch: Some(std::env::consts::ARCH.to_string()),
        cpu_model: Some(hw.cpu_model.clone()),
        mac_address: Some(hw.mac_address.clone()),
        total_memory_mb: Some(hw.total_memory_mb),
        os_version: Some(hw.os_version.clone()),
        gpu_model: Some(hw.gpu_model.clone()),
        device_group: None,
    };
    let mut local_device_id = cfg.cached_device_id.clone().unwrap_or_default();
    if let Ok(reg_resp) = http.register_device(&reg_req) {
        local_device_id = reg_resp.device_id;
        cfg.cached_device_id = Some(local_device_id.clone());
    }

    let bind_req = BindDeviceRequest {
        device_key: cfg.device_key.clone(),
        hostname: Some(hostname),
        os: Some("windows".to_string()),
        app_version: Some(env!("CARGO_PKG_VERSION").to_string()),
        arch: Some(std::env::consts::ARCH.to_string()),
        alias: None,
        device_pubkey: if pubkey.is_empty() { None } else { Some(pubkey) },
        allow_remote_assist: Some(false),
    };
    let _ = http.bind_device(&session.access_token, &bind_req);
    if cfg
        .server_auth_pubkey_hex
        .as_deref()
        .unwrap_or("")
        .trim()
        .is_empty()
    {
        if let Ok(bundle) = http.fetch_ca_bundle() {
            if !bundle.auth_pubkey_hex.trim().is_empty() {
                cfg.server_auth_pubkey_hex = Some(bundle.auth_pubkey_hex);
            }
        }
    }
    let _ = save_to_path(&default_config_path(), &cfg);
    mgr.update_server_config(cfg.clone());
    if !local_device_id.is_empty() {
        let _ = mgr.ensure_device_cert(&local_device_id);
    }

    let devices = match http.list_my_devices(&session.access_token) {
        Ok(list) => list,
        Err(e) => {
            post_event(
                hwnd_raw,
                BackendEvent::AuthErr(format!("拉取设备列表失败: {e}")),
            );
            return;
        }
    };

    spawn_signal(hwnd_raw, &cfg, &mgr, &signal_slot, &host_slot);
    post_event(
        hwnd_raw,
        BackendEvent::AuthOk {
            config: cfg,
            session,
            local_device_id,
            devices,
        },
    );
}

fn spawn_signal(
    hwnd_raw: usize,
    cfg: &ServerConfig,
    mgr: &Arc<AuthSessionManager>,
    slot: &Arc<Mutex<Option<Arc<SignalClientHandle>>>>,
    host_slot: &Arc<Mutex<Option<HostHandle>>>,
) {
    let mgr_p = Arc::clone(mgr);
    let token_provider: TokenProvider =
        Arc::new(move || mgr_p.ensure_valid_access_token().map_err(|e| e.to_string()));
    let mgr_r = Arc::clone(mgr);
    let token_refresher: TokenRefresher =
        Arc::new(move |stale| mgr_r.refresh_after_unauthorized(stale).map_err(|e| e.to_string()));
    let device_pubkey = Some(mgr.cert_manager().device_pubkey_hex());

    let options = SignalClientOptions {
        token_provider: Some(token_provider),
        token_refresher: Some(token_refresher),
        device_pubkey,
        allow_remote_assist: false,
        allow_remote_control: Some(true),
        dynamic_lan_discovery: true,
        upnp_enabled: true,
    };

    if let Ok(mut guard) = slot.lock() {
        if let Some(old) = guard.take() {
            old.request_stop();
        }
        let sig = Arc::new(SignalClientHandle::spawn_with_options(
            cfg.clone(),
            local_hostname(),
            Vec::new(),
            options,
            move |snap| {
                post_event(hwnd_raw, BackendEvent::SignalStatus(snap));
            },
        ));
        if let Ok(host_guard) = host_slot.lock() {
            if let Some(ref host_handle) = *host_guard {
                host_handle.set_signal_client(Some(Arc::clone(&sig)));
            }
        }
        let weak_sig = Arc::downgrade(&sig);
        let host_for_poll = Arc::clone(host_slot);
        std::thread::spawn(move || {
            while let Some(handle) = weak_sig.upgrade() {
                while let Some(ev) = handle.try_recv_device_status() {
                    post_event(hwnd_raw, BackendEvent::DeviceStatusChanged(ev));
                }
                while let Some(incoming) = handle.try_recv_incoming() {
                    tracing::info!(?incoming, "received RelayIncoming from signal, forwarding to HostHandle");
                    if let Ok(guard) = host_for_poll.lock() {
                        if let Some(host_handle) = guard.as_ref() {
                            host_handle.offer_relay_incoming(incoming);
                        } else {
                            tracing::warn!("RelayIncoming dropped: HostHandle is not running");
                        }
                    }
                }
                if let Ok(guard) = host_for_poll.lock() {
                    if let Some(host_handle) = guard.as_ref() {
                        while let Some(update) = host_handle.try_recv_update() {
                            tracing::info!(?update, "HostHandle update");
                            match update {
                                HostUpdate::ApprovalRequested(prompt) => {
                                    post_event(hwnd_raw, BackendEvent::HostApprovalRequested(prompt));
                                }
                                HostUpdate::ApprovalCancelled { generation } => {
                                    post_event(hwnd_raw, BackendEvent::HostApprovalCancelled(generation));
                                }
                                HostUpdate::ActiveControllersChanged { controllers } => {
                                    post_event(hwnd_raw, BackendEvent::ActiveControllersChanged(controllers));
                                }
                                _ => {}
                            }
                        }
                    }
                }
                drop(handle);
                std::thread::sleep(Duration::from_millis(250));
            }
        });
        *guard = Some(sig);
    }
}

fn local_hostname() -> String {
    std::env::var("COMPUTERNAME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Windows-PC".to_string())
}

pub fn set_windows_autostart(enabled: bool) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    let mut cmd = std::process::Command::new("reg");
    cmd.creation_flags(CREATE_NO_WINDOW);
    if enabled {
        let exe = std::env::current_exe().map_err(|e| format!("获取程序路径失败: {e}"))?;
        let val = format!("\"{}\"", exe.display());
        cmd.args(["add", RUN_KEY, "/v", "RabbitControl", "/t", "REG_SZ", "/d", &val, "/f"]);
    } else {
        cmd.args(["delete", RUN_KEY, "/v", "RabbitControl", "/f"]);
    }
    let out = cmd.output().map_err(|e| format!("执行 reg 失败: {e}"))?;
    if !out.status.success() && enabled {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(())
}

fn post_event(hwnd_raw: usize, event: BackendEvent) {
    let boxed = Box::into_raw(Box::new(event));
    let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
    // SAFETY: `boxed` ownership is transferred to `WM_APP_BACKEND_EVENT` on the UI thread.
    unsafe {
        if PostMessageW(hwnd, WM_APP_BACKEND_EVENT, WPARAM(0), LPARAM(boxed as isize)).is_err() {
            drop(Box::from_raw(boxed));
        }
    }
}
