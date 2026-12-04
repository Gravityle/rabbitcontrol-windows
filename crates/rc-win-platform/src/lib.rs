//! Windows platform bridge for `TokenBoom/rabbitcontrol-core`.
//!
//! Wires `rc-win-render` (D3D11), `rc-win-capture` (DXGI Desktop Duplication),
//! `rc-win-media` (Media Foundation), `rc-win-input` (SendInput + Clipboard),
//! and `rc-win-audio` (WASAPI) into `rabbitcontrol-core` platform registries.

use std::ffi::c_void;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use rc_audio::register_audio_provider;
use rc_capture::CaptureBackend;
use rc_client_core::platform::{
    register_platform_hooks, ClientPlatformHooks, DeviceHardwareInfo, HardwareRendererOutput,
    PreallocatedRenderSurface,
};
use rc_decode::Decoder;
use rc_encode::{Codec, Encoder, EncoderConfig, Preset};
use rc_input::InputInjector;
use rc_pipeline::{register_platform_provider, PipelineConfig, PlatformMediaProvider};
use rc_render::Renderer;
use rc_session::{register_clipboard_provider, ClipboardBackend};
use rc_types::{Resolution, Result};
use rc_win_audio::WinWasapiProvider;
use rc_win_capture::DxgiCaptureBackend;
use rc_win_input::{WinClipboardBackend, WinInputInjector};
use rc_win_media::{probe_mft_available, MfVideoDecoder, MfVideoEncoder};
use rc_win_render::WinD3D11Renderer;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFOEXW, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::SystemInformation::{
    GetSystemInfo, GlobalMemoryStatusEx, MEMORYSTATUSEX, SYSTEM_INFO,
};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

static QPC_FREQ: OnceLock<i64> = OnceLock::new();

fn qpc_frequency() -> i64 {
    *QPC_FREQ.get_or_init(|| {
        let mut freq = 0i64;
        // SAFETY: `freq` is a valid stack pointer for `QueryPerformanceFrequency`.
        unsafe {
            let _ = QueryPerformanceFrequency(&mut freq);
        }
        freq.max(1)
    })
}

/// Returns monotonic host clock in microseconds via Windows `QueryPerformanceCounter`.
pub fn host_qpc_us() -> u64 {
    let mut counter = 0i64;
    // SAFETY: `counter` is a valid stack pointer for `QueryPerformanceCounter`.
    unsafe {
        let _ = QueryPerformanceCounter(&mut counter);
    }
    let freq = qpc_frequency() as u128;
    ((counter.max(0) as u128) * 1_000_000 / freq) as u64
}

fn primary_display_resolution() -> Option<Resolution> {
    // SAFETY: `GetSystemMetrics` is thread-safe and takes integer metric constants.
    let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    if w > 0 && h > 0 {
        Some(Resolution::new(w as u32, h as u32))
    } else {
        None
    }
}

fn query_total_memory_mb() -> u64 {
    let mut mem = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `dwLength` is initialized to `size_of::<MEMORYSTATUSEX>()`.
    let ok = unsafe { GlobalMemoryStatusEx(&mut mem) }.is_ok();
    if ok {
        mem.ullTotalPhys / (1024 * 1024)
    } else {
        0
    }
}

fn query_cpu_arch_summary() -> String {
    let mut sys = SYSTEM_INFO::default();
    // SAFETY: `sys` is a valid mutable `SYSTEM_INFO` struct.
    unsafe {
        GetSystemInfo(&mut sys);
    }
    format!("x86_64 ({} logical cores)", sys.dwNumberOfProcessors)
}

fn query_primary_monitor_name() -> Option<String> {
    // SAFETY: `MonitorFromPoint` and `GetMonitorInfoW` operate on valid stack structs.
    unsafe {
        let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        if hmon.is_invalid() {
            return None;
        }
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(hmon, &mut info.monitorInfo).as_bool() {
            let len = info
                .szDevice
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(info.szDevice.len());
            Some(String::from_utf16_lossy(&info.szDevice[..len]))
        } else {
            None
        }
    }
}

/// Windows implementation of `rc_client_core::platform::ClientPlatformHooks`.
#[derive(Debug, Default)]
pub struct WinPlatformHooks;

impl ClientPlatformHooks for WinPlatformHooks {
    fn promote_current_thread_qos(&self) {
        // SAFETY: `GetCurrentThread()` returns a pseudo-handle valid on the calling thread.
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        }
    }

    fn main_display_logical_resolution(&self) -> Option<Resolution> {
        primary_display_resolution()
    }

    fn main_display_backing_resolution(&self) -> Option<Resolution> {
        primary_display_resolution()
    }

    fn device_hardware_info(&self) -> DeviceHardwareInfo {
        DeviceHardwareInfo {
            cpu_model: query_cpu_arch_summary(),
            mac_address: String::new(),
            total_memory_mb: query_total_memory_mb(),
            os_version: "Windows 10/11".to_string(),
            gpu_model: query_primary_monitor_name().unwrap_or_default(),
        }
    }

    fn create_main_display_injector(&self) -> Option<Box<dyn InputInjector>> {
        let res = primary_display_resolution().unwrap_or(Resolution::new(1920, 1080));
        Some(Box::new(WinInputInjector::new(res.width, res.height)))
    }

    fn create_hardware_renderer(
        &self,
        width: u32,
        height: u32,
        session_start: Instant,
        preallocated: Option<&PreallocatedRenderSurface>,
    ) -> std::result::Result<HardwareRendererOutput, String> {
        let renderer = if let Some(surface) = preallocated {
            let hwnd = HWND(surface.raw_ptr() as *mut c_void);
            WinD3D11Renderer::new_for_hwnd(hwnd, width, height, session_start)
                .map_err(|e| e.to_string())?
        } else {
            WinD3D11Renderer::new_headless(width, height, session_start)
                .map_err(|e| e.to_string())?
        };
        Ok(HardwareRendererOutput {
            renderer: Box::new(renderer),
            label: "D3D11",
            layer_addr: 0,
        })
    }
}

/// Windows implementation of `rc_pipeline::PlatformMediaProvider`.
#[derive(Debug, Default)]
pub struct WinMediaProvider;

impl PlatformMediaProvider for WinMediaProvider {
    fn host_clock_us(&self) -> Option<u64> {
        Some(host_qpc_us())
    }

    fn supports_hevc(&self) -> bool {
        probe_mft_available(Codec::Hevc, true) && probe_mft_available(Codec::Hevc, false)
    }

    fn promote_current_thread_qos(&self) {
        // SAFETY: `GetCurrentThread()` returns a pseudo-handle valid on the calling thread.
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        }
    }

    fn create_capture(
        &self,
        cfg: &PipelineConfig,
    ) -> Result<(Box<dyn CaptureBackend>, &'static str)> {
        let backend = DxgiCaptureBackend::new(
            cfg.display_id.map(rc_types::DisplayId),
            cfg.clock_origin_us,
        )?;
        Ok((Box::new(backend), "DXGI Desktop Duplication"))
    }

    fn create_encoder(&self, cfg: &PipelineConfig) -> Result<(Box<dyn Encoder>, &'static str)> {
        let enc_cfg = EncoderConfig {
            codec: cfg.codec,
            resolution: cfg.resolution.to_even(),
            fps: cfg.fps,
            bitrate_bps: cfg.bitrate_bps,
            preset: Preset::Fastest,
            low_latency: true,
            b_frames: 0,
            gop_len: cfg.fps.saturating_mul(2).max(1),
        };
        let enc = MfVideoEncoder::new(enc_cfg)?;
        Ok((Box::new(enc), "Media Foundation MFT"))
    }

    fn create_decoder(&self, cfg: &PipelineConfig) -> Result<(Box<dyn Decoder>, &'static str)> {
        let dec = MfVideoDecoder::new(cfg.codec)?;
        Ok((Box::new(dec), "Media Foundation MFT"))
    }

    fn create_renderer(&self, cfg: &PipelineConfig) -> Result<(Box<dyn Renderer>, &'static str)> {
        let renderer = WinD3D11Renderer::new_headless(
            cfg.resolution.width.max(1),
            cfg.resolution.height.max(1),
            Instant::now(),
        )?;
        Ok((Box::new(renderer), "D3D11"))
    }
}

/// Registers all Windows platform providers with `rabbitcontrol-core`.
pub fn register_all() {
    let hooks_ok = register_platform_hooks(Arc::new(WinPlatformHooks));
    let media_ok = register_platform_provider(Arc::new(WinMediaProvider));
    let audio_ok = register_audio_provider(Arc::new(WinWasapiProvider));
    let clipboard_ok = register_clipboard_provider(Arc::new(|| {
        Ok(Box::new(WinClipboardBackend) as Box<dyn ClipboardBackend>)
    }));
    tracing::info!(
        hooks_ok,
        media_ok,
        audio_ok,
        clipboard_ok,
        "registered Windows platform providers with rabbitcontrol-core"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qpc_clock_is_monotonic() {
        let t1 = host_qpc_us();
        let t2 = host_qpc_us();
        assert!(t2 >= t1);
    }

    #[test]
    fn memory_and_display_metrics_work() {
        assert!(query_total_memory_mb() > 0);
        assert!(primary_display_resolution().is_some());
    }
}
