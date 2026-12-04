//! Direct3D 11 hardware renderer for RabbitControl Windows.
//!
//! Supports HWND swap chains, composition swap chains (`SwapChainPanel`),
//! and headless offscreen render targets for unit testing.

use std::ffi::c_void;
use std::time::Instant;

use rc_capture::FrameTexture;
use rc_decode::DecodedFrame;
use rc_render::Renderer;
use rc_types::{Error, PixelFormat, Result, Timestamp};
use windows::core::{s, Interface};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0,
    D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader,
    ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D,
    ID3D11VertexShader, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_COMPARISON_NEVER, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_FILTER_MIN_MAG_MIP_LINEAR,
    D3D11_RENDER_TARGET_VIEW_DESC, D3D11_SAMPLER_DESC, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_USAGE_DEFAULT, D3D11_VIEWPORT,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIFactory2, IDXGISwapChain1, DXGI_PRESENT, DXGI_SCALING_STRETCH,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};

const SHADER_SRC: &str = r#"
struct VSOut {
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
};

VSOut vs_main(uint vid : SV_VertexID) {
    float2 pos[4] = {
        float2(-1.0,  1.0),
        float2( 1.0,  1.0),
        float2(-1.0, -1.0),
        float2( 1.0, -1.0)
    };
    float2 uv[4] = {
        float2(0.0, 0.0),
        float2(1.0, 0.0),
        float2(0.0, 1.0),
        float2(1.0, 1.0)
    };
    VSOut o;
    o.pos = float4(pos[vid], 0.0, 1.0);
    o.uv  = uv[vid];
    return o;
}

Texture2D tex0 : register(t0);
SamplerState samp0 : register(s0);

float4 ps_main(VSOut i) : SV_Target {
    return tex0.Sample(samp0, i.uv);
}
"#;

fn render_err(msg: String) -> Error {
    Error::Io(std::io::Error::other(msg))
}

/// Presentation target backing [`WinD3D11Renderer`].
enum RenderTargetKind {
    SwapChain(IDXGISwapChain1),
    Headless(ID3D11Texture2D),
}

/// Direct3D 11 hardware renderer implementing `rc_render::Renderer`.
pub struct WinD3D11Renderer {
    hwnd: Option<HWND>,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    target: RenderTargetKind,
    rtv: Option<ID3D11RenderTargetView>,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    sampler: ID3D11SamplerState,
    upload_tex: Option<(ID3D11Texture2D, ID3D11ShaderResourceView, u32, u32, PixelFormat)>,
    width: u32,
    height: u32,
    vsync: bool,
    pacing_fps: Option<u32>,
    session_start: Instant,
}

// SAFETY: D3D11 device/context/swapchain COM pointers are thread-safe to move across threads
// when access is synchronized by `&mut self` on `Renderer`.
unsafe impl Send for WinD3D11Renderer {}

impl WinD3D11Renderer {
    /// Creates a D3D11 renderer targeting an existing Win32 `HWND`.
    pub fn new_for_hwnd(
        hwnd: HWND,
        width: u32,
        height: u32,
        session_start: Instant,
    ) -> Result<Self> {
        if width == 0 || height == 0 {
            return Err(Error::InvalidConfig("render size must be non-zero".into()));
        }
        let mut rect = RECT::default();
        // SAFETY: `hwnd` is a valid top-level or child window handle.
        let (init_w, init_h) = if unsafe { GetClientRect(hwnd, &mut rect) }.is_ok() {
            let cw = (rect.right - rect.left).max(0) as u32;
            let ch = (rect.bottom - rect.top).max(0) as u32;
            if cw > 0 && ch > 0 {
                (cw, ch)
            } else {
                (width, height)
            }
        } else {
            (width, height)
        };
        let (device, context) = create_d3d11_device()?;
        let factory = get_dxgi_factory(&device)?;
        let desc = swap_chain_desc(init_w, init_h);
        // SAFETY: `hwnd` is a valid top-level or child window handle.
        let swap_chain = unsafe { factory.CreateSwapChainForHwnd(&device, hwnd, &desc, None, None) }
            .map_err(|e| render_err(format!("CreateSwapChainForHwnd failed: {e}")))?;
        Self::finish_init(
            Some(hwnd),
            device,
            context,
            RenderTargetKind::SwapChain(swap_chain),
            init_w,
            init_h,
            session_start,
        )
    }

    /// Creates a D3D11 renderer backed by a composition swap chain (for WinUI 3 `SwapChainPanel`).
    pub fn new_for_composition(
        width: u32,
        height: u32,
        session_start: Instant,
    ) -> Result<(Self, IDXGISwapChain1)> {
        if width == 0 || height == 0 {
            return Err(Error::InvalidConfig("render size must be non-zero".into()));
        }
        let (device, context) = create_d3d11_device()?;
        let factory = get_dxgi_factory(&device)?;
        let desc = swap_chain_desc(width, height);
        // SAFETY: `CreateSwapChainForComposition` creates a composition-ready DXGI swap chain.
        let swap_chain = unsafe { factory.CreateSwapChainForComposition(&device, &desc, None) }
            .map_err(|e| render_err(format!("CreateSwapChainForComposition failed: {e}")))?;
        let sc_clone = swap_chain.clone();
        let renderer = Self::finish_init(
            None,
            device,
            context,
            RenderTargetKind::SwapChain(swap_chain),
            width,
            height,
            session_start,
        )?;
        Ok((renderer, sc_clone))
    }

    /// Creates a headless offscreen D3D11 renderer (for unit tests and smoke checks).
    pub fn new_headless(width: u32, height: u32, session_start: Instant) -> Result<Self> {
        if width == 0 || height == 0 {
            return Err(Error::InvalidConfig("render size must be non-zero".into()));
        }
        let (device, context) = create_d3d11_device()?;
        let tex = create_render_target_texture(&device, width, height)?;
        Self::finish_init(
            None,
            device,
            context,
            RenderTargetKind::Headless(tex),
            width,
            height,
            session_start,
        )
    }

    fn finish_init(
        hwnd: Option<HWND>,
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        target: RenderTargetKind,
        width: u32,
        height: u32,
        session_start: Instant,
    ) -> Result<Self> {
        let rtv = create_rtv_for_target(&device, &target)?;
        let (vs, ps) = compile_shaders(&device)?;
        let sampler = create_linear_sampler(&device)?;
        Ok(Self {
            hwnd,
            device,
            context,
            target,
            rtv: Some(rtv),
            vs,
            ps,
            sampler,
            upload_tex: None,
            width,
            height,
            vsync: false,
            pacing_fps: None,
            session_start,
        })
    }

    fn ensure_upload_srv(
        &mut self,
        w: u32,
        h: u32,
        fmt: PixelFormat,
    ) -> Result<(ID3D11Texture2D, ID3D11ShaderResourceView)> {
        if let Some((tex, srv, tw, th, tfmt)) = &self.upload_tex {
            if *tw == w && *th == h && *tfmt == fmt {
                return Ok((tex.clone(), srv.clone()));
            }
        }
        let dxgi_fmt = match fmt {
            PixelFormat::Bgra8 => DXGI_FORMAT_B8G8R8A8_UNORM,
            PixelFormat::Rgba8 => DXGI_FORMAT_R8G8B8A8_UNORM,
            other => {
                return Err(Error::InvalidConfig(format!(
                    "unsupported CPU pixel format for D3D11 upload: {other:?}"
                )));
            }
        };
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: dxgi_fmt,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let mut tex = None;
        // SAFETY: `desc` is valid and `tex` receives the created texture.
        unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut tex)) }
            .map_err(|e| render_err(format!("CreateTexture2D failed: {e}")))?;
        let tex = tex.ok_or_else(|| render_err("CreateTexture2D returned None".into()))?;
        let mut srv = None;
        // SAFETY: Creating default SRV for the texture just created on the same device.
        unsafe { self.device.CreateShaderResourceView(&tex, None, Some(&mut srv)) }
            .map_err(|e| render_err(format!("CreateShaderResourceView failed: {e}")))?;
        let srv = srv.ok_or_else(|| render_err("CreateShaderResourceView returned None".into()))?;
        self.upload_tex = Some((tex.clone(), srv.clone(), w, h, fmt));
        Ok((tex, srv))
    }

    fn compute_letterbox_viewport(&self, src_w: u32, src_h: u32) -> D3D11_VIEWPORT {
        let dst_w = self.width as f32;
        let dst_h = self.height as f32;
        let src_aspect = (src_w.max(1) as f32) / (src_h.max(1) as f32);
        let dst_aspect = dst_w / dst_h.max(1.0);
        let (vp_w, vp_h) = if src_aspect > dst_aspect {
            (dst_w, dst_w / src_aspect)
        } else {
            (dst_h * src_aspect, dst_h)
        };
        D3D11_VIEWPORT {
            TopLeftX: (dst_w - vp_w) * 0.5,
            TopLeftY: (dst_h - vp_h) * 0.5,
            Width: vp_w,
            Height: vp_h,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        }
    }
}

impl Renderer for WinD3D11Renderer {
    fn present(&mut self, frame: DecodedFrame) -> Result<Timestamp> {
        if let Some(hwnd) = self.hwnd {
            let mut rect = RECT::default();
            // SAFETY: Keep SwapChain backbuffer 1:1 with `viewport_hwnd` client pixels so DXGI never stretches.
            if unsafe { GetClientRect(hwnd, &mut rect) }.is_ok() {
                let cw = (rect.right - rect.left).max(0) as u32;
                let ch = (rect.bottom - rect.top).max(0) as u32;
                if cw > 0 && ch > 0 && (cw != self.width || ch != self.height) {
                    let _ = self.resize((cw, ch));
                }
            }
        }
        let (srv, src_w, src_h) = match frame.texture {
            FrameTexture::Cpu(cpu) => {
                cpu.validate()?;
                let (tex, srv) = self.ensure_upload_srv(cpu.width, cpu.height, cpu.format)?;
                // SAFETY: `cpu.validate()` guarantees `cpu.data.len() >= cpu.stride * cpu.height`.
                unsafe {
                    self.context.UpdateSubresource(
                        &tex,
                        0,
                        None,
                        cpu.data.as_ptr() as *const c_void,
                        cpu.stride,
                        0,
                    );
                }
                (srv, cpu.width, cpu.height)
            }
            FrameTexture::D3D11(raw_ptr) => {
                if raw_ptr.is_null() {
                    return Err(Error::InvalidConfig("null D3D11 texture pointer".into()));
                }
                // SAFETY: Borrowed `ID3D11Texture2D*` from same/shared device; AddRef via `from_raw_borrowed`.
                let tex: &ID3D11Texture2D = unsafe { Interface::from_raw_borrowed(&raw_ptr) }
                    .ok_or_else(|| render_err("invalid D3D11 texture pointer".into()))?;
                let mut srv = None;
                // SAFETY: Creating SRV for the D3D11 texture.
                unsafe { self.device.CreateShaderResourceView(tex, None, Some(&mut srv)) }
                    .map_err(|e| render_err(format!("CreateShaderResourceView failed: {e}")))?;
                let srv = srv.ok_or_else(|| render_err("SRV is None".into()))?;
                (srv, frame.width.max(1), frame.height.max(1))
            }
        };

        let vp = self.compute_letterbox_viewport(src_w, src_h);
        let clear_color = [0.0f32, 0.0, 0.0, 1.0];
        let rtv = self
            .rtv
            .as_ref()
            .ok_or_else(|| render_err("missing render target view".into()))?
            .clone();

        // SAFETY: Standard D3D11 draw sequence for a fullscreen quad.
        unsafe {
            self.context.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            self.context.ClearRenderTargetView(&rtv, &clear_color);
            self.context.RSSetViewports(Some(&[vp]));
            self.context
                .IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            self.context.IASetInputLayout(None);
            self.context.VSSetShader(&self.vs, None);
            self.context.PSSetShader(&self.ps, None);
            self.context.PSSetShaderResources(0, Some(&[Some(srv)]));
            self.context
                .PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            self.context.Draw(4, 0);
        }

        if let RenderTargetKind::SwapChain(sc) = &self.target {
            let sync_interval = u32::from(self.vsync);
            // SAFETY: Presenting the DXGI swap chain.
            let hr = unsafe { sc.Present(sync_interval, DXGI_PRESENT(0)) };
            if hr.is_err() {
                return Err(render_err(format!("DXGI Present failed: {hr:?}")));
            }
        } else {
            // SAFETY: Flush headless commands so GPU work is submitted.
            unsafe { self.context.Flush() };
        }

        // Timestamp MUST be captured AFTER Present returns (contract D8).
        Ok(Timestamp(self.session_start.elapsed().as_micros() as u32))
    }

    fn resize(&mut self, size: (u32, u32)) -> Result<()> {
        if size.0 == 0 || size.1 == 0 {
            return Err(Error::InvalidConfig(
                "render resize dimensions must be non-zero".into(),
            ));
        }
        if size.0 == self.width && size.1 == self.height {
            return Ok(());
        }
        // Release RTV and unbind before resizing swap chain buffers, otherwise DXGI `ResizeBuffers` fails.
        // SAFETY: Clearing OM render targets and dropping RTV before `ResizeBuffers`.
        unsafe {
            self.context.OMSetRenderTargets(None, None);
        }
        self.rtv = None;
        unsafe {
            self.context.Flush();
        }
        match &mut self.target {
            RenderTargetKind::SwapChain(sc) => {
                // SAFETY: ResizeBuffers with 0 preserves buffer count and format.
                unsafe {
                    sc.ResizeBuffers(0, size.0, size.1, DXGI_FORMAT_B8G8R8A8_UNORM, Default::default())
                }
                .map_err(|e| render_err(format!("ResizeBuffers failed: {e}")))?;
            }
            RenderTargetKind::Headless(tex) => {
                *tex = create_render_target_texture(&self.device, size.0, size.1)?;
            }
        }
        self.rtv = Some(create_rtv_for_target(&self.device, &self.target)?);
        self.width = size.0;
        self.height = size.1;
        Ok(())
    }

    fn set_vsync(&mut self, on: bool) {
        self.vsync = on;
    }

    fn set_pacing_fps(&mut self, fps: Option<u32>) {
        self.pacing_fps = fps;
    }

    fn set_cursor(&mut self, _pos: (i32, i32), _visible: bool) {}
}

fn create_d3d11_device() -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
    let levels = [D3D_FEATURE_LEVEL_11_0];
    for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
        let mut device = None;
        let mut context = None;
        // SAFETY: Standard `D3D11CreateDevice` call.
        let res = unsafe {
            D3D11CreateDevice(
                None,
                driver,
                None,
                flags,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        };
        if res.is_ok() {
            if let (Some(d), Some(c)) = (device, context) {
                return Ok((d, c));
            }
        }
    }
    Err(render_err(
        "failed to create D3D11 hardware or WARP device".into(),
    ))
}

fn get_dxgi_factory(device: &ID3D11Device) -> Result<IDXGIFactory2> {
    let dxgi_dev: IDXGIDevice = device
        .cast()
        .map_err(|e| render_err(format!("IDXGIDevice cast failed: {e}")))?;
    // SAFETY: `GetAdapter` -> `GetParent` yields `IDXGIFactory2`.
    unsafe {
        let adapter = dxgi_dev
            .GetAdapter()
            .map_err(|e| render_err(format!("GetAdapter failed: {e}")))?;
        adapter
            .GetParent::<IDXGIFactory2>()
            .map_err(|e| render_err(format!("GetParent<IDXGIFactory2> failed: {e}")))
    }
}

fn swap_chain_desc(width: u32, height: u32) -> DXGI_SWAP_CHAIN_DESC1 {
    DXGI_SWAP_CHAIN_DESC1 {
        Width: width,
        Height: height,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        Scaling: DXGI_SCALING_STRETCH,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        AlphaMode: DXGI_ALPHA_MODE_IGNORE,
        ..Default::default()
    }
}

fn create_render_target_texture(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
        ..Default::default()
    };
    let mut tex = None;
    // SAFETY: `desc` is valid and `tex` receives the created texture.
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut tex)) }
        .map_err(|e| render_err(format!("CreateTexture2D RT failed: {e}")))?;
    tex.ok_or_else(|| render_err("CreateTexture2D RT returned None".into()))
}

fn create_rtv_for_target(
    device: &ID3D11Device,
    target: &RenderTargetKind,
) -> Result<ID3D11RenderTargetView> {
    let backbuffer: ID3D11Texture2D = match target {
        RenderTargetKind::SwapChain(sc) => {
            // SAFETY: Buffer 0 is the primary backbuffer of the swap chain.
            unsafe { sc.GetBuffer(0) }
                .map_err(|e| render_err(format!("SwapChain::GetBuffer failed: {e}")))?
        }
        RenderTargetKind::Headless(tex) => tex.clone(),
    };
    let mut rtv = None;
    // SAFETY: Creating RTV for the backbuffer texture.
    unsafe {
        device.CreateRenderTargetView(
            &backbuffer,
            None::<*const D3D11_RENDER_TARGET_VIEW_DESC>,
            Some(&mut rtv),
        )
    }
    .map_err(|e| render_err(format!("CreateRenderTargetView failed: {e}")))?;
    rtv.ok_or_else(|| render_err("CreateRenderTargetView returned None".into()))
}

fn compile_shaders(device: &ID3D11Device) -> Result<(ID3D11VertexShader, ID3D11PixelShader)> {
    let mut vs_blob = None;
    let mut ps_blob = None;
    // SAFETY: Compiling static HLSL string in memory.
    unsafe {
        D3DCompile(
            SHADER_SRC.as_ptr() as *const c_void,
            SHADER_SRC.len(),
            None,
            None,
            None,
            s!("vs_main"),
            s!("vs_5_0"),
            0,
            0,
            &mut vs_blob,
            None,
        )
        .map_err(|e| render_err(format!("D3DCompile VS failed: {e}")))?;
        D3DCompile(
            SHADER_SRC.as_ptr() as *const c_void,
            SHADER_SRC.len(),
            None,
            None,
            None,
            s!("ps_main"),
            s!("ps_5_0"),
            0,
            0,
            &mut ps_blob,
            None,
        )
        .map_err(|e| render_err(format!("D3DCompile PS failed: {e}")))?;
    }
    let vs_blob = vs_blob.ok_or_else(|| render_err("VS blob is None".into()))?;
    let ps_blob = ps_blob.ok_or_else(|| render_err("PS blob is None".into()))?;
    let mut vs = None;
    let mut ps = None;
    // SAFETY: Passing valid compiled DXBC slices to CreateVertexShader/CreatePixelShader.
    unsafe {
        let vs_bytes = std::slice::from_raw_parts(
            vs_blob.GetBufferPointer() as *const u8,
            vs_blob.GetBufferSize(),
        );
        let ps_bytes = std::slice::from_raw_parts(
            ps_blob.GetBufferPointer() as *const u8,
            ps_blob.GetBufferSize(),
        );
        device
            .CreateVertexShader(vs_bytes, None, Some(&mut vs))
            .map_err(|e| render_err(format!("CreateVertexShader failed: {e}")))?;
        device
            .CreatePixelShader(ps_bytes, None, Some(&mut ps))
            .map_err(|e| render_err(format!("CreatePixelShader failed: {e}")))?;
    }
    Ok((
        vs.ok_or_else(|| render_err("VS is None".into()))?,
        ps.ok_or_else(|| render_err("PS is None".into()))?,
    ))
}

fn create_linear_sampler(device: &ID3D11Device) -> Result<ID3D11SamplerState> {
    let desc = D3D11_SAMPLER_DESC {
        Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
        AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
        ComparisonFunc: D3D11_COMPARISON_NEVER,
        MaxLOD: f32::MAX,
        ..Default::default()
    };
    let mut sampler = None;
    // SAFETY: Valid `D3D11_SAMPLER_DESC`.
    unsafe { device.CreateSamplerState(&desc, Some(&mut sampler)) }
        .map_err(|e| render_err(format!("CreateSamplerState failed: {e}")))?;
    sampler.ok_or_else(|| render_err("Sampler is None".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rc_types::CpuFrame;

    #[test]
    fn headless_renderer_presents_and_resizes() {
        let start = Instant::now();
        let mut renderer = WinD3D11Renderer::new_headless(320, 240, start).unwrap();
        renderer.set_vsync(false);
        assert!(renderer.resize((0, 240)).is_err());
        renderer.resize((640, 480)).unwrap();

        let frame = DecodedFrame {
            texture: FrameTexture::Cpu(CpuFrame {
                width: 320,
                height: 240,
                format: PixelFormat::Bgra8,
                stride: 320 * 4,
                data: vec![0u8; 320 * 240 * 4],
            }),
            decode_done_ts: Timestamp(100),
            width: 320,
            height: 240,
        };
        let ts = renderer.present(frame).unwrap();
        assert!(ts >= Timestamp(0));
    }
}
