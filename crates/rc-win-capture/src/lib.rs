//! DXGI Desktop Duplication capture backend for RabbitControl Windows.

use std::time::{Duration, Instant};

use rc_capture::{
    CaptureBackend, CapturedFrame, DisplayInfo, FrameTexture, InvalidationReason,
};
use rc_types::{CaptureSeq, CpuFrame, DisplayId, Error, PixelFormat, Resolution, Result, Timestamp};
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE,
    D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIOutput1, IDXGIOutputDuplication, DXGI_ERROR_ACCESS_LOST,
    DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
};

fn cap_err(msg: String) -> Error {
    Error::Capture {
        recoverable: false,
        msg,
    }
}

/// DXGI Desktop Duplication backend implementing `rc_capture::CaptureBackend`.
pub struct DxgiCaptureBackend {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    dupl: IDXGIOutputDuplication,
    staging: Option<(ID3D11Texture2D, u32, u32)>,
    display: DisplayInfo,
    output_index: u32,
    seq: u64,
    start: Instant,
    clock_origin_us: Option<u64>,
    pending_invalidation: Option<InvalidationReason>,
}

// SAFETY: D3D11/DXGI COM interfaces are accessed exclusively via `&mut self`.
unsafe impl Send for DxgiCaptureBackend {}

impl DxgiCaptureBackend {
    /// Opens DXGI Desktop Duplication for the specified `display_id` (or primary output `0`).
    pub fn new(display_id: Option<DisplayId>, clock_origin_us: Option<u64>) -> Result<Self> {
        let output_index = display_id.map_or(0, |d| d.0);
        let (device, context) = create_device()?;
        let (dupl, display) = open_duplication(&device, output_index)?;
        Ok(Self {
            device,
            context,
            dupl,
            staging: None,
            display,
            output_index,
            seq: 0,
            start: Instant::now(),
            clock_origin_us,
            pending_invalidation: None,
        })
    }

    fn ensure_staging(&mut self, w: u32, h: u32) -> Result<ID3D11Texture2D> {
        if let Some((tex, sw, sh)) = &self.staging {
            if *sw == w && *sh == h {
                return Ok(tex.clone());
            }
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        let mut tex = None;
        // SAFETY: Valid staging texture descriptor.
        unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut tex)) }
            .map_err(|e| cap_err(format!("CreateTexture2D staging failed: {e}")))?;
        let tex = tex.ok_or_else(|| cap_err("staging texture is None".into()))?;
        self.staging = Some((tex.clone(), w, h));
        Ok(tex)
    }

    fn now_ts_us(&self) -> Timestamp {
        let elapsed = self.start.elapsed().as_micros() as u64;
        Timestamp(self.clock_origin_us.unwrap_or(0).wrapping_add(elapsed) as u32)
    }
}

impl CaptureBackend for DxgiCaptureBackend {
    fn next_frame(&mut self, timeout: Duration) -> Result<Option<CapturedFrame>> {
        if self.pending_invalidation.is_some() {
            return Ok(None);
        }
        let timeout_ms = timeout.as_millis().min(u32::MAX as u128) as u32;
        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource = None;
        // SAFETY: Standard DXGI `AcquireNextFrame` call.
        let res = unsafe {
            self.dupl
                .AcquireNextFrame(timeout_ms, &mut frame_info, &mut resource)
        };
        if let Err(err) = res {
            let code = err.code();
            if code == DXGI_ERROR_WAIT_TIMEOUT {
                return Ok(None);
            }
            if code == DXGI_ERROR_ACCESS_LOST {
                self.pending_invalidation = Some(InvalidationReason::AccessLost);
                return Ok(None);
            }
            return Err(cap_err(format!("AcquireNextFrame failed: {err}")));
        }

        // Always release the DXGI frame before returning.
        let frame_res = (|| -> Result<Option<CapturedFrame>> {
            if frame_info.LastPresentTime == 0 {
                return Ok(None);
            }
            let res = resource.ok_or_else(|| cap_err("missing desktop resource".into()))?;
            let gpu_tex: ID3D11Texture2D = res
                .cast()
                .map_err(|e| cap_err(format!("desktop resource cast failed: {e}")))?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            // SAFETY: Valid `D3D11_TEXTURE2D_DESC` out pointer.
            unsafe { gpu_tex.GetDesc(&mut desc) };

            let staging = self.ensure_staging(desc.Width, desc.Height)?;
            // SAFETY: Copy GPU desktop texture to CPU-readable staging texture.
            unsafe { self.context.CopyResource(&staging, &gpu_tex) };

            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            // SAFETY: Mapping staging texture for synchronous CPU read.
            unsafe { self.context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }
                .map_err(|e| cap_err(format!("Map staging failed: {e}")))?;

            let row_bytes = (desc.Width * 4) as usize;
            let mut data = vec![0u8; row_bytes * desc.Height as usize];
            // SAFETY: `mapped.pData` is valid for `desc.Height` rows of `mapped.RowPitch` bytes.
            unsafe {
                let src_base = mapped.pData as *const u8;
                for y in 0..desc.Height as usize {
                    let src = std::slice::from_raw_parts(
                        src_base.add(y * mapped.RowPitch as usize),
                        row_bytes,
                    );
                    data[y * row_bytes..(y + 1) * row_bytes].copy_from_slice(src);
                }
                self.context.Unmap(&staging, 0);
            }

            self.seq += 1;
            Ok(Some(CapturedFrame {
                texture: FrameTexture::Cpu(CpuFrame {
                    width: desc.Width,
                    height: desc.Height,
                    format: PixelFormat::Bgra8,
                    stride: row_bytes as u32,
                    data,
                }),
                timestamp: self.now_ts_us(),
                dirty: None,
                seq: CaptureSeq(self.seq),
                is_repeat: false,
                resource_guard: None,
            }))
        })();

        // SAFETY: Pairs with `AcquireNextFrame`.
        let _ = unsafe { self.dupl.ReleaseFrame() };
        frame_res
    }

    fn poll_invalidation(&mut self) -> Option<InvalidationReason> {
        self.pending_invalidation
    }

    fn rebuild(&mut self) -> Result<()> {
        let (dupl, display) = open_duplication(&self.device, self.output_index)?;
        self.dupl = dupl;
        self.display = display;
        self.staging = None;
        self.pending_invalidation = None;
        Ok(())
    }

    fn display_info(&self) -> DisplayInfo {
        self.display
    }

    fn is_realtime_source(&self) -> bool {
        true
    }
}

fn create_device() -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let mut device = None;
    let mut context = None;
    let levels = [D3D_FEATURE_LEVEL_11_0];
    // SAFETY: Standard D3D11 hardware device creation.
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            None,
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
    }
    .map_err(|e| cap_err(format!("D3D11CreateDevice failed: {e}")))?;
    Ok((
        device.ok_or_else(|| cap_err("D3D11 device is None".into()))?,
        context.ok_or_else(|| cap_err("D3D11 context is None".into()))?,
    ))
}

fn open_duplication(
    device: &ID3D11Device,
    output_index: u32,
) -> Result<(IDXGIOutputDuplication, DisplayInfo)> {
    let dxgi_dev: IDXGIDevice = device
        .cast()
        .map_err(|e| cap_err(format!("IDXGIDevice cast failed: {e}")))?;
    // SAFETY: Enumerates adapter output and creates desktop duplication.
    unsafe {
        let adapter = dxgi_dev
            .GetAdapter()
            .map_err(|e| cap_err(format!("GetAdapter failed: {e}")))?;
        let output = adapter
            .EnumOutputs(output_index)
            .map_err(|e| Error::InvalidConfig(format!("EnumOutputs({output_index}) failed: {e}")))?;
        let desc = output
            .GetDesc()
            .map_err(|e| cap_err(format!("IDXGIOutput::GetDesc failed: {e}")))?;
        let rect = desc.DesktopCoordinates;
        let width = (rect.right - rect.left).max(1) as u32;
        let height = (rect.bottom - rect.top).max(1) as u32;

        let output1: IDXGIOutput1 = output
            .cast()
            .map_err(|e| cap_err(format!("IDXGIOutput1 cast failed: {e}")))?;
        let dupl = output1
            .DuplicateOutput(device)
            .map_err(|e| cap_err(format!("DuplicateOutput failed: {e}")))?;

        Ok((
            dupl,
            DisplayInfo {
                id: DisplayId(output_index),
                resolution: Resolution::new(width, height),
                scale: 1.0,
                hdr: false,
            },
        ))
    }
}
