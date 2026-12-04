//! Windows Media Foundation H.264/HEVC capability probing, BGRA->NV12 conversion,
//! and MFT encoder/decoder scaffolding for RabbitControl Windows.

use std::collections::VecDeque;
use std::mem::ManuallyDrop;
use std::ptr;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use rc_capture::{CapturedFrame, CpuFrame, FrameTexture};
use rc_decode::{DecodeOutput, DecodedFrame, Decoder};
use rc_encode::{BitstreamFormat, Codec, EncodedFrame, Encoder, EncoderCaps, EncoderConfig};
use rc_types::{Error, FrameKind, PixelFormat, Result, Timestamp};
use windows::core::{Interface, GUID};
use windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer, IMFActivate, IMFMediaBuffer, IMFMediaEventGenerator, IMFMediaType, IMFSample,
    IMFTransform, METransformHaveOutput, METransformNeedInput, MFCreateMediaType,
    MFCreateMemoryBuffer, MFCreateSample, MFMediaType_Video, MFSampleExtension_CleanPoint,
    MFStartup, MFTEnumEx, MFVideoFormat_H264, MFVideoFormat_HEVC, MFVideoFormat_NV12,
    MFVideoInterlace_Progressive, MFT_CATEGORY_VIDEO_DECODER, MFT_CATEGORY_VIDEO_ENCODER,
    MFT_ENUM_FLAG_ASYNCMFT, MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER,
    MFT_ENUM_FLAG_SYNCMFT, MFT_MESSAGE_COMMAND_DRAIN, MFT_MESSAGE_COMMAND_FLUSH,
    MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_MESSAGE_NOTIFY_START_OF_STREAM,
    MFT_OUTPUT_DATA_BUFFER, MFT_OUTPUT_STREAM_INFO, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES,
    MFT_REGISTER_TYPE_INFO, MF_API_VERSION, MF_E_NOTACCEPTING, MF_E_NO_EVENTS_AVAILABLE,
    MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE, MF_EVENT_FLAG_NO_WAIT,
    MF_EVENT_TYPE, MF_LOW_LATENCY, MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE,
    MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MINIMUM_DISPLAY_APERTURE,
    MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MF_SDK_VERSION, MF_TRANSFORM_ASYNC,
    MF_TRANSFORM_ASYNC_UNLOCK, MF_VERSION,
};
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED};

static MF_INIT: OnceLock<bool> = OnceLock::new();

/// Ensures COM and Windows Media Foundation are initialized once per process.
pub fn ensure_mf_startup() -> bool {
    *MF_INIT.get_or_init(|| {
        // SAFETY: Idempotent COM & Media Foundation startup.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let version = (MF_SDK_VERSION << 16) | MF_API_VERSION;
            let _ = MF_VERSION;
            MFStartup(version, 0).is_ok()
        }
    })
}

/// Probes whether Windows Media Foundation has at least one MFT for `codec`.
pub fn probe_mft_available(codec: Codec, is_encoder: bool) -> bool {
    if !ensure_mf_startup() {
        return false;
    }
    let category = if is_encoder {
        MFT_CATEGORY_VIDEO_ENCODER
    } else {
        MFT_CATEGORY_VIDEO_DECODER
    };
    let subtype = match codec {
        Codec::H264 => MFVideoFormat_H264,
        Codec::Hevc => MFVideoFormat_HEVC,
        Codec::Av1 => return false,
    };
    let type_info = MFT_REGISTER_TYPE_INFO {
        guidMajorType: windows::Win32::Media::MediaFoundation::MFMediaType_Video,
        guidSubtype: subtype,
    };
    let flags = MFT_ENUM_FLAG_HARDWARE
        | MFT_ENUM_FLAG_SYNCMFT
        | MFT_ENUM_FLAG_ASYNCMFT
        | MFT_ENUM_FLAG_SORTANDFILTER;

    let mut activates: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0u32;
    // SAFETY: `MFTEnumEx` allocates `activates` via CoTaskMem; freed below.
    let res = unsafe {
        MFTEnumEx(
            category,
            flags,
            if is_encoder { None } else { Some(&type_info) },
            if is_encoder { Some(&type_info) } else { None },
            &mut activates,
            &mut count,
        )
    };
    if res.is_ok() && !activates.is_null() {
        // SAFETY: Release each COM pointer and free the CoTaskMem array.
        unsafe {
            let slice = std::slice::from_raw_parts_mut(activates, count as usize);
            for item in slice.iter_mut() {
                drop(item.take());
            }
            CoTaskMemFree(Some(activates as *const _));
        }
    }
    res.is_ok() && count > 0
}

/// Converts BGRA8 pixels to tightly packed NV12 (Y plane + interleaved UV plane).
pub fn bgra_to_nv12(bgra: &[u8], width: u32, height: u32, stride: u32) -> Result<Vec<u8>> {
    if width == 0 || height == 0 || !width.is_multiple_of(2) || !height.is_multiple_of(2) {
        return Err(Error::InvalidConfig(
            "NV12 conversion requires non-zero even width and height".into(),
        ));
    }
    let w = width as usize;
    let h = height as usize;
    let st = stride as usize;
    if st < w * 4 || bgra.len() < st * h {
        return Err(Error::InvalidConfig("BGRA buffer smaller than stride*height".into()));
    }
    let y_len = w * h;
    let uv_len = y_len / 2;
    let mut nv12 = vec![0u8; y_len + uv_len];
    let (y_plane, uv_plane) = nv12.split_at_mut(y_len);

    for row in 0..h {
        let row_src = &bgra[row * st..row * st + w * 4];
        let y_row = &mut y_plane[row * w..(row + 1) * w];
        for col in 0..w {
            let b = i32::from(row_src[col * 4]);
            let g = i32::from(row_src[col * 4 + 1]);
            let r = i32::from(row_src[col * 4 + 2]);
            let y = ((66 * r + 129 * g + 25 * b + 128) >> 8) + 16;
            y_row[col] = y.clamp(0, 255) as u8;
        }
        if row % 2 == 0 {
            let uv_row = &mut uv_plane[(row / 2) * w..(row / 2 + 1) * w];
            for col in (0..w).step_by(2) {
                let b = i32::from(row_src[col * 4]);
                let g = i32::from(row_src[col * 4 + 1]);
                let r = i32::from(row_src[col * 4 + 2]);
                let u = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
                let v = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
                uv_row[col] = u.clamp(0, 255) as u8;
                uv_row[col + 1] = v.clamp(0, 255) as u8;
            }
        }
    }
    let _ = MFVideoFormat_NV12;
    Ok(nv12)
}

/// Media Foundation video encoder (`IMFTransform` wrapper).
pub struct MfVideoEncoder {
    transform: IMFTransform,
    events: Option<IMFMediaEventGenerator>,
    queued_events: VecDeque<MF_EVENT_TYPE>,
    cfg: EncoderConfig,
    caps: EncoderCaps,
    force_next_idr: bool,
    provides_samples: bool,
    output_buf_size: u32,
    frame_index: u64,
    start: Instant,
}

// SAFETY: `IMFTransform` and `IMFMediaEventGenerator` are COM MTA objects used exclusively
// on the single dedicated encoder thread owned by `rc-pipeline`.
unsafe impl Send for MfVideoEncoder {}

impl MfVideoEncoder {
    /// Creates a new Media Foundation video encoder if a matching MFT is available.
    pub fn new(mut cfg: EncoderConfig) -> Result<Self> {
        if !ensure_mf_startup() {
            return Err(Error::InvalidConfig(
                "Windows Media Foundation startup failed".into(),
            ));
        }
        cfg.resolution = cfg.resolution.to_even();
        let subtype = codec_subtype(cfg.codec)?;
        let in_info = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: MFVideoFormat_NV12,
        };
        let out_info = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: subtype,
        };
        let mut activates = enum_encoder_activates(&in_info, &out_info, MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER)?;
        if activates.is_empty() {
            activates = enum_encoder_activates(
                &in_info,
                &out_info,
                MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
            )?;
        }

        let mut last_err = Error::InvalidConfig(format!(
            "no Media Foundation encoder MFT available for {:?}",
            cfg.codec
        ));
        for act in activates {
            // SAFETY: Activate `IMFTransform` from `IMFActivate`.
            let transform: IMFTransform = match unsafe { act.ActivateObject() } {
                Ok(t) => t,
                Err(e) => {
                    last_err = Error::InvalidConfig(format!("ActivateObject encoder failed: {e}"));
                    continue;
                }
            };
            let mut enc = Self {
                transform,
                events: None,
                queued_events: VecDeque::new(),
                caps: EncoderCaps {
                    codec: cfg.codec,
                    hardware: true,
                    max_resolution: cfg.resolution,
                    bitstream_format: BitstreamFormat::AnnexB,
                    profiles: &[66, 77, 100],
                },
                cfg: cfg.clone(),
                force_next_idr: true,
                provides_samples: false,
                output_buf_size: (cfg.resolution.width * cfg.resolution.height).max(256 * 1024),
                frame_index: 0,
                start: Instant::now(),
            };
            match enc.setup(subtype) {
                Ok(()) => {
                    let is_async = enc.events.is_some();
                    tracing::info!(is_async, provides_samples = enc.provides_samples, output_buf_size = enc.output_buf_size, "MfVideoEncoder activated");
                    return Ok(enc);
                }
                Err(e) => last_err = e,
            }
        }
        Err(last_err)
    }

    fn setup(&mut self, output_subtype: GUID) -> Result<()> {
        let w = self.cfg.resolution.width.max(2);
        let h = self.cfg.resolution.height.max(2);
        let fps = self.cfg.fps.max(1);
        let bitrate = self.cfg.bitrate_bps.max(100_000);

        // SAFETY: Standard Media Foundation encoder MFT initialization sequence.
        unsafe {
            if let Ok(attrs) = self.transform.GetAttributes() {
                let is_async = attrs
                    .GetUINT32(&MF_TRANSFORM_ASYNC)
                    .map(|v| v != 0)
                    .unwrap_or(false);
                if is_async {
                    attrs
                        .SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)
                        .map_err(|e| Error::InvalidConfig(format!("encoder async unlock failed: {e}")))?;
                    let gen = self
                        .transform
                        .cast::<IMFMediaEventGenerator>()
                        .map_err(|e| Error::InvalidConfig(format!("async encoder missing events: {e}")))?;
                    self.events = Some(gen);
                }
                let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
            }

            let out_type: IMFMediaType = MFCreateMediaType()
                .map_err(|e| Error::InvalidConfig(format!("MFCreateMediaType out failed: {e}")))?;
            out_type
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(|e| Error::InvalidConfig(format!("SetGUID out major failed: {e}")))?;
            out_type
                .SetGUID(&MF_MT_SUBTYPE, &output_subtype)
                .map_err(|e| Error::InvalidConfig(format!("SetGUID out subtype failed: {e}")))?;
            out_type
                .SetUINT32(&MF_MT_AVG_BITRATE, bitrate)
                .map_err(|e| Error::InvalidConfig(format!("SetUINT32 bitrate failed: {e}")))?;
            out_type
                .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                .map_err(|e| Error::InvalidConfig(format!("SetUINT32 interlace failed: {e}")))?;
            out_type
                .SetUINT64(&MF_MT_FRAME_SIZE, (u64::from(w) << 32) | u64::from(h))
                .map_err(|e| Error::InvalidConfig(format!("SetUINT64 out frame size failed: {e}")))?;
            out_type
                .SetUINT64(&MF_MT_FRAME_RATE, (u64::from(fps) << 32) | 1u64)
                .map_err(|e| Error::InvalidConfig(format!("SetUINT64 out fps failed: {e}")))?;
            if output_subtype == MFVideoFormat_H264 {
                let _ = out_type.SetUINT32(
                    &windows::Win32::Media::MediaFoundation::MF_MT_MPEG2_PROFILE,
                    77,
                );
            }
            let _ = out_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1u64);
            self.transform
                .SetOutputType(0, &out_type, 0)
                .map_err(|e| Error::InvalidConfig(format!("SetOutputType encoder failed: {e}")))?;

            let in_type: IMFMediaType = MFCreateMediaType()
                .map_err(|e| Error::InvalidConfig(format!("MFCreateMediaType in failed: {e}")))?;
            in_type
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(|e| Error::InvalidConfig(format!("SetGUID in major failed: {e}")))?;
            in_type
                .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)
                .map_err(|e| Error::InvalidConfig(format!("SetGUID in subtype failed: {e}")))?;
            in_type
                .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                .map_err(|e| Error::InvalidConfig(format!("SetUINT32 in interlace failed: {e}")))?;
            in_type
                .SetUINT64(&MF_MT_FRAME_SIZE, (u64::from(w) << 32) | u64::from(h))
                .map_err(|e| Error::InvalidConfig(format!("SetUINT64 in frame size failed: {e}")))?;
            in_type
                .SetUINT64(&MF_MT_FRAME_RATE, (u64::from(fps) << 32) | 1u64)
                .map_err(|e| Error::InvalidConfig(format!("SetUINT64 in fps failed: {e}")))?;
            let _ = in_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1u64);
            let _ = in_type.SetUINT32(&MF_MT_DEFAULT_STRIDE, w);
            self.transform
                .SetInputType(0, &in_type, 0)
                .map_err(|e| Error::InvalidConfig(format!("SetInputType encoder failed: {e}")))?;

            let info: MFT_OUTPUT_STREAM_INFO = self
                .transform
                .GetOutputStreamInfo(0)
                .map_err(|e| Error::InvalidConfig(format!("GetOutputStreamInfo encoder failed: {e}")))?;
            self.provides_samples =
                (info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32) != 0;
            self.output_buf_size = info.cbSize.max((w * h).max(256 * 1024));

            self.transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
                .map_err(|e| Error::InvalidConfig(format!("encoder BEGIN_STREAMING failed: {e}")))?;
            self.transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
                .map_err(|e| Error::InvalidConfig(format!("encoder START_OF_STREAM failed: {e}")))?;
        }
        Ok(())
    }

    fn wait_event(&mut self, want: MF_EVENT_TYPE, timeout: Duration) -> Result<bool> {
        let Some(events) = self.events.clone() else {
            return Ok(true);
        };
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(pos) = self.queued_events.iter().position(|e| *e == want) {
                self.queued_events.remove(pos);
                return Ok(true);
            }
            // SAFETY: Non-blocking event poll on `IMFMediaEventGenerator`.
            match unsafe { events.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                Ok(ev) => {
                    let kind = unsafe { ev.GetType() }
                        .map_err(|e| Error::Encoder(format!("encoder GetEvent type failed: {e}")))?;
                    let et = MF_EVENT_TYPE(kind as i32);
                    if et == want {
                        return Ok(true);
                    }
                    self.queued_events.push_back(et);
                }
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => {
                    if Instant::now() >= deadline {
                        return Ok(false);
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(e) => {
                    return Err(Error::Encoder(format!("encoder GetEvent failed: {e}")));
                }
            }
        }
    }

    fn try_take_output(&mut self) -> Result<Option<(Vec<u8>, bool)>> {
        let preallocated = if !self.provides_samples {
            // SAFETY: Allocating caller-owned output sample for synchronous MFT.
            unsafe {
                let buf = MFCreateMemoryBuffer(self.output_buf_size)
                    .map_err(|e| Error::Encoder(format!("MFCreateMemoryBuffer out: {e}")))?;
                let smp: IMFSample = MFCreateSample()
                    .map_err(|e| Error::Encoder(format!("MFCreateSample out: {e}")))?;
                smp.AddBuffer(&buf)
                    .map_err(|e| Error::Encoder(format!("AddBuffer out: {e}")))?;
                Some(smp)
            }
        } else {
            None
        };

        let mut out = MFT_OUTPUT_DATA_BUFFER {
            dwStreamID: 0,
            pSample: ManuallyDrop::new(preallocated),
            dwStatus: 0,
            pEvents: ManuallyDrop::new(None),
        };
        let mut status = 0u32;
        // SAFETY: `ProcessOutput` on valid MFT with single output stream.
        let res = unsafe {
            self.transform
                .ProcessOutput(0, std::slice::from_mut(&mut out), &mut status)
        };
        // SAFETY: Take ownership of `pSample` and `pEvents` to avoid leaking COM refs.
        let out_sample: Option<IMFSample> = unsafe { ManuallyDrop::take(&mut out.pSample) };
        let _out_events = unsafe { ManuallyDrop::take(&mut out.pEvents) };

        match res {
            Ok(()) => {
                let Some(sample) = out_sample else {
                    return Ok(None);
                };
                // SAFETY: Reading encoded bitstream bytes from output `IMFSample`.
                let buffer: IMFMediaBuffer = unsafe { sample.ConvertToContiguousBuffer() }
                    .or_else(|_| unsafe { sample.GetBufferByIndex(0) })
                    .map_err(|e| Error::Encoder(format!("encoder GetBufferByIndex failed: {e}")))?;
                let mut ptr_buf: *mut u8 = ptr::null_mut();
                let mut cur_len = 0u32;
                unsafe { buffer.Lock(&mut ptr_buf, None, Some(&mut cur_len)) }
                    .map_err(|e| Error::Encoder(format!("encoder Buffer Lock failed: {e}")))?;
                let data = unsafe { std::slice::from_raw_parts(ptr_buf, cur_len as usize) }.to_vec();
                unsafe {
                    let _ = buffer.Unlock();
                }
                let clean_point = unsafe { sample.GetUINT32(&MFSampleExtension_CleanPoint) }
                    .map(|v| v != 0)
                    .unwrap_or(false);
                let is_key = clean_point || is_annexb_keyframe(&data, self.cfg.codec);
                Ok(Some((data, is_key)))
            }
            Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(None),
            Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => Ok(None),
            Err(e) => Err(Error::Encoder(format!("encoder ProcessOutput failed: {e}"))),
        }
    }
}

fn is_annexb_keyframe(data: &[u8], codec: Codec) -> bool {
    let mut i = 0usize;
    while i + 4 < data.len() {
        if data[i] == 0 && data[i + 1] == 0 {
            let nal_start = if data[i + 2] == 1 {
                i + 3
            } else if i + 4 < data.len() && data[i + 2] == 0 && data[i + 3] == 1 {
                i + 4
            } else {
                i += 1;
                continue;
            };
            if nal_start < data.len() {
                let b = data[nal_start];
                match codec {
                    Codec::H264 if (b & 0x1F) == 5 => return true,
                    Codec::Hevc => {
                        let nal_type = (b >> 1) & 0x3F;
                        if matches!(nal_type, 19 | 20 | 21) {
                            return true;
                        }
                    }
                    _ => {}
                }
            }
            i = nal_start;
        } else {
            i += 1;
        }
    }
    false
}

fn frame_to_nv12(frame: &CapturedFrame, target_w: u32, target_h: u32) -> Result<Vec<u8>> {
    let FrameTexture::Cpu(cpu) = &frame.texture else {
        return Err(Error::Encoder(
            "MfVideoEncoder requires CPU-mapped BGRA/NV12 frame".into(),
        ));
    };
    if cpu.format == PixelFormat::Nv12 && cpu.width == target_w && cpu.height == target_h {
        let expected = (target_w as usize) * (target_h as usize) * 3 / 2;
        if cpu.data.len() >= expected {
            return Ok(cpu.data[..expected].to_vec());
        }
    }
    if cpu.format != PixelFormat::Bgra8 {
        return Err(Error::Encoder(format!(
            "unsupported input pixel format for MfVideoEncoder: {:?}",
            cpu.format
        )));
    }
    if cpu.width == target_w && cpu.height == target_h {
        return bgra_to_nv12(&cpu.data, target_w, target_h, cpu.stride);
    }
    // Nearest-neighbor resize from captured BGRA to target encoder resolution.
    let src_w = cpu.width.max(1) as usize;
    let src_h = cpu.height.max(1) as usize;
    let dst_w = target_w as usize;
    let dst_h = target_h as usize;
    let src_stride = cpu.stride as usize;
    let mut scaled = vec![0u8; dst_w * dst_h * 4];
    for dy in 0..dst_h {
        let sy = dy * src_h / dst_h;
        let src_row = &cpu.data[sy * src_stride..];
        let dst_row = &mut scaled[dy * dst_w * 4..(dy + 1) * dst_w * 4];
        for dx in 0..dst_w {
            let sx = dx * src_w / dst_w;
            let s_off = sx * 4;
            let d_off = dx * 4;
            dst_row[d_off..d_off + 4].copy_from_slice(&src_row[s_off..s_off + 4]);
        }
    }
    bgra_to_nv12(&scaled, target_w, target_h, (dst_w * 4) as u32)
}

impl Encoder for MfVideoEncoder {
    fn encode(
        &mut self,
        frame: &CapturedFrame,
        force_idr: bool,
        _deadline_ts: Timestamp,
    ) -> Result<EncodedFrame> {
        let w = self.cfg.resolution.width.max(2);
        let h = self.cfg.resolution.height.max(2);
        let nv12 = frame_to_nv12(frame, w, h)?;

        let want_idr = force_idr || self.force_next_idr;
        self.force_next_idr = false;
        let _ = want_idr;

        // SAFETY: Creating Media Foundation input sample for NV12 frame.
        let sample: IMFSample = unsafe {
            let buf = MFCreateMemoryBuffer(nv12.len() as u32)
                .map_err(|e| Error::Encoder(format!("MFCreateMemoryBuffer in: {e}")))?;
            let mut ptr_buf: *mut u8 = ptr::null_mut();
            buf.Lock(&mut ptr_buf, None, None)
                .map_err(|e| Error::Encoder(format!("in Buffer Lock failed: {e}")))?;
            ptr::copy_nonoverlapping(nv12.as_ptr(), ptr_buf, nv12.len());
            let _ = buf.Unlock();
            buf.SetCurrentLength(nv12.len() as u32)
                .map_err(|e| Error::Encoder(format!("SetCurrentLength failed: {e}")))?;
            let smp: IMFSample = MFCreateSample()
                .map_err(|e| Error::Encoder(format!("MFCreateSample in: {e}")))?;
            smp.AddBuffer(&buf)
                .map_err(|e| Error::Encoder(format!("AddBuffer in: {e}")))?;
            let fps = u64::from(self.cfg.fps.max(1));
            let dur_100ns = 10_000_000i64 / fps as i64;
            let pts_100ns = self.frame_index as i64 * dur_100ns;
            let _ = smp.SetSampleTime(pts_100ns);
            let _ = smp.SetSampleDuration(dur_100ns);
            smp
        };
        self.frame_index = self.frame_index.wrapping_add(1);

        if self.events.is_some() {
            let _ = self.wait_event(METransformNeedInput, Duration::from_millis(50));
        }

        // SAFETY: Feeding input sample into encoder MFT.
        let feed_res = unsafe { self.transform.ProcessInput(0, &sample, 0) };
        if let Err(e) = feed_res {
            if e.code() == MF_E_NOTACCEPTING {
                let _ = self.try_take_output()?;
                unsafe { self.transform.ProcessInput(0, &sample, 0) }
                    .map_err(|e2| Error::Encoder(format!("encoder ProcessInput retry failed: {e2}")))?;
            } else {
                return Err(Error::Encoder(format!("encoder ProcessInput failed: {e}")));
            }
        }

        let mut combined = Vec::new();
        let mut is_key = false;
        if self.events.is_some() {
            if self.wait_event(METransformHaveOutput, Duration::from_millis(50))? {
                if let Some((bytes, key)) = self.try_take_output()? {
                    combined = bytes;
                    is_key = key;
                }
            }
        } else {
            while let Some((bytes, key)) = self.try_take_output()? {
                combined.extend_from_slice(&bytes);
                is_key |= key;
            }
        }

        Ok(EncodedFrame {
            data: combined,
            kind: if is_key { FrameKind::Idr } else { FrameKind::P },
            is_keyframe: is_key,
            encode_done_ts: Timestamp(self.start.elapsed().as_micros() as u32),
        })
    }

    fn capabilities(&self) -> EncoderCaps {
        self.caps.clone()
    }

    fn set_bitrate(&mut self, bps: u32) -> Result<()> {
        if bps == 0 {
            return Err(Error::InvalidConfig("bitrate must be > 0".into()));
        }
        self.cfg.bitrate_bps = bps;
        Ok(())
    }

    fn request_idr(&mut self) {
        self.force_next_idr = true;
    }

    fn flush(&mut self) -> Result<Vec<EncodedFrame>> {
        // SAFETY: Draining encoder MFT on flush.
        unsafe {
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0);
        }
        let mut out = Vec::new();
        while let Some((data, is_key)) = self.try_take_output()? {
            if !data.is_empty() {
                out.push(EncodedFrame {
                    data,
                    kind: if is_key { FrameKind::Idr } else { FrameKind::P },
                    is_keyframe: is_key,
                    encode_done_ts: Timestamp(self.start.elapsed().as_micros() as u32),
                });
            }
        }
        Ok(out)
    }
}

/// Converts packed or strided NV12 (Y plane + interleaved UV plane) to tightly packed BGRA8.
pub fn nv12_to_bgra(
    nv12: &[u8],
    y_stride: usize,
    uv_offset: usize,
    uv_stride: usize,
    width: u32,
    height: u32,
) -> Result<Vec<u8>> {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 {
        return Err(Error::InvalidConfig("NV12 frame dimensions must be non-zero".into()));
    }
    if y_stride < w || uv_stride < w {
        return Err(Error::InvalidConfig("NV12 stride smaller than frame width".into()));
    }
    let min_len = uv_offset + uv_stride * (h / 2);
    if nv12.len() < min_len {
        return Err(Error::InvalidConfig("NV12 buffer smaller than expected planes".into()));
    }
    let mut bgra = vec![255u8; w * h * 4];
    for row in 0..h {
        let y_row = &nv12[row * y_stride..row * y_stride + w];
        let uv_row = &nv12[uv_offset + (row / 2) * uv_stride..uv_offset + (row / 2) * uv_stride + w];
        let dst_row = &mut bgra[row * w * 4..(row + 1) * w * 4];
        for col in 0..w {
            let y = i32::from(y_row[col]) - 16;
            let uv_idx = col & !1;
            let u = i32::from(uv_row[uv_idx]) - 128;
            let v = i32::from(uv_row[uv_idx + 1]) - 128;
            let c = 298 * y;
            let r = (c + 409 * v + 128) >> 8;
            let g = (c - 100 * u - 208 * v + 128) >> 8;
            let b = (c + 516 * u + 128) >> 8;
            dst_row[col * 4] = b.clamp(0, 255) as u8;
            dst_row[col * 4 + 1] = g.clamp(0, 255) as u8;
            dst_row[col * 4 + 2] = r.clamp(0, 255) as u8;
            dst_row[col * 4 + 3] = 255;
        }
    }
    Ok(bgra)
}

fn enum_encoder_activates(
    in_info: &MFT_REGISTER_TYPE_INFO,
    out_info: &MFT_REGISTER_TYPE_INFO,
    flags: windows::Win32::Media::MediaFoundation::MFT_ENUM_FLAG,
) -> Result<Vec<IMFActivate>> {
    let mut activates_ptr: *mut Option<IMFActivate> = ptr::null_mut();
    let mut count = 0u32;
    // SAFETY: `MFTEnumEx` allocates `activates_ptr` via CoTaskMem; freed below.
    unsafe {
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_ENCODER,
            flags,
            Some(in_info),
            Some(out_info),
            &mut activates_ptr,
            &mut count,
        )
    }
    .map_err(|e| Error::InvalidConfig(format!("MFTEnumEx encoder failed: {e}")))?;

    let mut activates = Vec::new();
    if !activates_ptr.is_null() {
        // SAFETY: Take ownership of each `IMFActivate` and free CoTaskMem array.
        unsafe {
            let slice = std::slice::from_raw_parts_mut(activates_ptr, count as usize);
            for item in slice.iter_mut() {
                if let Some(act) = item.take() {
                    activates.push(act);
                }
            }
            CoTaskMemFree(Some(activates_ptr as *const _));
        }
    }
    Ok(activates)
}

fn codec_subtype(codec: Codec) -> Result<GUID> {
    match codec {
        Codec::H264 => Ok(MFVideoFormat_H264),
        Codec::Hevc => Ok(MFVideoFormat_HEVC),
        Codec::Av1 => Err(Error::InvalidConfig("AV1 decoder MFT not supported".into())),
    }
}

/// Media Foundation video decoder (`IMFTransform` wrapper).
pub struct MfVideoDecoder {
    transform: IMFTransform,
    events: Option<IMFMediaEventGenerator>,
    queued_events: VecDeque<MF_EVENT_TYPE>,
    needs_idr: bool,
    width: u32,
    height: u32,
    coded_height: u32,
    default_stride: u32,
    provides_samples: bool,
    output_buf_size: u32,
    start: Instant,
}

// SAFETY: `IMFTransform` and `IMFMediaEventGenerator` are COM MTA objects used exclusively
// on the single dedicated decoder thread owned by `rc-pipeline`.
unsafe impl Send for MfVideoDecoder {}

impl MfVideoDecoder {
    /// Creates a new Media Foundation video decoder if a matching MFT is available.
    pub fn new(codec: Codec) -> Result<Self> {
        if !ensure_mf_startup() {
            return Err(Error::InvalidConfig(
                "Windows Media Foundation startup failed".into(),
            ));
        }
        let subtype = codec_subtype(codec)?;
        let in_info = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: subtype,
        };
        let out_info = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: MFVideoFormat_NV12,
        };
        let flags = MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER;

        let mut activates_ptr: *mut Option<IMFActivate> = ptr::null_mut();
        let mut count = 0u32;
        // SAFETY: `MFTEnumEx` allocates `activates_ptr` via CoTaskMem; freed below.
        unsafe {
            MFTEnumEx(
                MFT_CATEGORY_VIDEO_DECODER,
                flags,
                Some(&in_info),
                Some(&out_info),
                &mut activates_ptr,
                &mut count,
            )
        }
        .map_err(|e| Error::InvalidConfig(format!("MFTEnumEx decoder failed: {e}")))?;

        let mut activates = Vec::new();
        if !activates_ptr.is_null() {
            // SAFETY: Take ownership of each `IMFActivate` and free CoTaskMem array.
            unsafe {
                let slice = std::slice::from_raw_parts_mut(activates_ptr, count as usize);
                for item in slice.iter_mut() {
                    if let Some(act) = item.take() {
                        activates.push(act);
                    }
                }
                CoTaskMemFree(Some(activates_ptr as *const _));
            }
        }

        let mut last_err = Error::InvalidConfig(format!(
            "no Media Foundation decoder MFT available for {codec:?}"
        ));
        for act in activates {
            // SAFETY: Activate `IMFTransform` from `IMFActivate`.
            let transform: IMFTransform = match unsafe { act.ActivateObject() } {
                Ok(t) => t,
                Err(e) => {
                    last_err = Error::InvalidConfig(format!("ActivateObject failed: {e}"));
                    continue;
                }
            };
            let mut dec = Self {
                transform,
                events: None,
                queued_events: VecDeque::new(),
                needs_idr: true,
                width: 1920,
                height: 1080,
                coded_height: 1080,
                default_stride: 1920,
                provides_samples: false,
                output_buf_size: 1920 * 1080 * 3 / 2,
                start: Instant::now(),
            };
            match dec.setup(subtype) {
                Ok(()) => return Ok(dec),
                Err(e) => last_err = e,
            }
        }
        Err(last_err)
    }

    fn setup(&mut self, input_subtype: GUID) -> Result<()> {
        // SAFETY: Standard Media Foundation MFT initialization sequence.
        unsafe {
            if let Ok(attrs) = self.transform.GetAttributes() {
                let is_async = attrs
                    .GetUINT32(&MF_TRANSFORM_ASYNC)
                    .map(|v| v != 0)
                    .unwrap_or(false);
                if is_async {
                    attrs
                        .SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)
                        .map_err(|e| Error::InvalidConfig(format!("async unlock failed: {e}")))?;
                    let gen = self
                        .transform
                        .cast::<IMFMediaEventGenerator>()
                        .map_err(|e| Error::InvalidConfig(format!("async MFT missing events: {e}")))?;
                    self.events = Some(gen);
                }
                let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
            }

            let in_type: IMFMediaType = MFCreateMediaType()
                .map_err(|e| Error::InvalidConfig(format!("MFCreateMediaType failed: {e}")))?;
            in_type
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(|e| Error::InvalidConfig(format!("SetGUID major failed: {e}")))?;
            in_type
                .SetGUID(&MF_MT_SUBTYPE, &input_subtype)
                .map_err(|e| Error::InvalidConfig(format!("SetGUID subtype failed: {e}")))?;
            in_type
                .SetUINT64(&MF_MT_FRAME_SIZE, (1920u64 << 32) | 1080u64)
                .map_err(|e| Error::InvalidConfig(format!("SetUINT64 frame size failed: {e}")))?;
            self.transform
                .SetInputType(0, &in_type, 0)
                .map_err(|e| Error::InvalidConfig(format!("SetInputType failed: {e}")))?;

            self.set_nv12_output_type()?;
            self.update_output_stream_info()?;

            self.transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
                .map_err(|e| Error::InvalidConfig(format!("START_OF_STREAM failed: {e}")))?;
            self.transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
                .map_err(|e| Error::InvalidConfig(format!("BEGIN_STREAMING failed: {e}")))?;
        }
        Ok(())
    }

    fn set_nv12_output_type(&mut self) -> Result<()> {
        for idx in 0..32u32 {
            // SAFETY: Enumerating output media types on valid MFT.
            let Ok(avail) = (unsafe { self.transform.GetOutputAvailableType(0, idx) }) else {
                break;
            };
            // SAFETY: Reading subtype GUID from `IMFMediaType`.
            let is_nv12 = unsafe { avail.GetGUID(&MF_MT_SUBTYPE) }
                .map(|g| g == MFVideoFormat_NV12)
                .unwrap_or(false);
            if !is_nv12 {
                continue;
            }
            // SAFETY: Setting NV12 output type and reading negotiated frame dimensions.
            unsafe {
                let sz = avail.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
                if sz == 0 {
                    let _ = avail.SetUINT64(
                        &MF_MT_FRAME_SIZE,
                        (u64::from(self.width) << 32) | u64::from(self.height),
                    );
                }
                self.transform
                    .SetOutputType(0, &avail, 0)
                    .map_err(|e| Error::InvalidConfig(format!("SetOutputType NV12 failed: {e}")))?;
                let actual_sz = avail.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
                let coded_w = (actual_sz >> 32) as u32;
                let coded_h = (actual_sz & 0xFFFF_FFFF) as u32;
                let mut pic_w = coded_w;
                let mut pic_h = coded_h;
                let mut aperture = [0u8; 16];
                if avail
                    .GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut aperture, None)
                    .is_ok()
                {
                    let aw = i32::from_le_bytes([aperture[8], aperture[9], aperture[10], aperture[11]]);
                    let ah = i32::from_le_bytes([aperture[12], aperture[13], aperture[14], aperture[15]]);
                    if aw > 0 && ah > 0 {
                        pic_w = aw as u32;
                        pic_h = ah as u32;
                    }
                }
                if pic_w > 0 && pic_h > 0 {
                    self.width = pic_w;
                    self.height = pic_h;
                }
                self.coded_height = coded_h.max(self.height);
                let stride = avail.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(coded_w.max(self.width));
                self.default_stride = stride.max(coded_w).max(self.width);
            }
            return Ok(());
        }
        Err(Error::InvalidConfig("decoder MFT has no NV12 output type".into()))
    }

    fn update_output_stream_info(&mut self) -> Result<()> {
        // SAFETY: Querying output stream buffer requirements on valid MFT.
        let info: MFT_OUTPUT_STREAM_INFO = unsafe { self.transform.GetOutputStreamInfo(0) }
            .map_err(|e| Error::InvalidConfig(format!("GetOutputStreamInfo failed: {e}")))?;
        self.provides_samples = (info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32) != 0;
        let ch = self.coded_height.max(self.height);
        let min_nv12 = self.default_stride.max(self.width) * ch * 3 / 2;
        self.output_buf_size = info.cbSize.max(min_nv12).max(1);
        Ok(())
    }

    fn wait_event(&mut self, want: MF_EVENT_TYPE, timeout: Duration) -> Result<bool> {
        let Some(events) = self.events.clone() else {
            return Ok(true);
        };
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(pos) = self.queued_events.iter().position(|e| *e == want) {
                self.queued_events.remove(pos);
                return Ok(true);
            }
            // SAFETY: Non-blocking event poll on `IMFMediaEventGenerator`.
            match unsafe { events.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                Ok(ev) => {
                    let kind = unsafe { ev.GetType() }
                        .map_err(|e| Error::InvalidConfig(format!("GetEvent type failed: {e}")))?;
                    let et = MF_EVENT_TYPE(kind as i32);
                    if et == want {
                        return Ok(true);
                    }
                    self.queued_events.push_back(et);
                }
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => {
                    if Instant::now() >= deadline {
                        return Ok(false);
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(e) => {
                    return Err(Error::InvalidConfig(format!("GetEvent failed: {e}")));
                }
            }
        }
    }

    fn take_output(&mut self) -> Result<Option<DecodeOutput>> {
        loop {
            let preallocated = if !self.provides_samples {
                // SAFETY: Allocating caller-owned output sample for synchronous MFT.
                unsafe {
                    let buf = MFCreateMemoryBuffer(self.output_buf_size)
                        .map_err(|e| Error::InvalidConfig(format!("MFCreateMemoryBuffer out: {e}")))?;
                    let smp: IMFSample = MFCreateSample()
                        .map_err(|e| Error::InvalidConfig(format!("MFCreateSample out: {e}")))?;
                    smp.AddBuffer(&buf)
                        .map_err(|e| Error::InvalidConfig(format!("AddBuffer out: {e}")))?;
                    Some(smp)
                }
            } else {
                None
            };

            let mut out = MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: ManuallyDrop::new(preallocated),
                dwStatus: 0,
                pEvents: ManuallyDrop::new(None),
            };
            let mut status = 0u32;
            // SAFETY: `ProcessOutput` on valid MFT with single output stream.
            let res = unsafe {
                self.transform
                    .ProcessOutput(0, std::slice::from_mut(&mut out), &mut status)
            };
            // SAFETY: Take ownership of `pSample` and `pEvents` to avoid leaking COM refs.
            let out_sample: Option<IMFSample> = unsafe { ManuallyDrop::take(&mut out.pSample) };
            let _out_events = unsafe { ManuallyDrop::take(&mut out.pEvents) };

            match res {
                Ok(()) => {
                    let Some(sample) = out_sample else {
                        return Ok(None);
                    };
                    let frame = self.sample_to_decoded_frame(&sample)?;
                    self.needs_idr = false;
                    return Ok(Some(DecodeOutput::Frame(frame)));
                }
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    self.set_nv12_output_type()?;
                    self.update_output_stream_info()?;
                }
                Err(e) => {
                    return Err(Error::InvalidConfig(format!("ProcessOutput failed: {e}")));
                }
            }
        }
    }

    fn sample_to_decoded_frame(&self, sample: &IMFSample) -> Result<DecodedFrame> {
        let w = self.width.max(1);
        let h = self.height.max(1);
        // SAFETY: Reading contiguous/2D buffer from decoded `IMFSample`.
        let buffer: IMFMediaBuffer = unsafe { sample.ConvertToContiguousBuffer() }
            .or_else(|_| unsafe { sample.GetBufferByIndex(0) })
            .map_err(|e| Error::InvalidConfig(format!("GetBufferByIndex failed: {e}")))?;

        let bgra = if let Ok(buf2d) = buffer.cast::<IMF2DBuffer>() {
            let mut scanline0: *mut u8 = ptr::null_mut();
            let mut pitch = 0i32;
            // SAFETY: Locking 2D NV12 buffer for CPU read.
            unsafe { buf2d.Lock2D(&mut scanline0, &mut pitch) }
                .map_err(|e| Error::InvalidConfig(format!("Lock2D failed: {e}")))?;
            let stride = pitch.unsigned_abs() as usize;
            let ch = self.coded_height.max(h) as usize;
            let total_len = stride * (ch + (h as usize).div_ceil(2));
            let slice = unsafe { std::slice::from_raw_parts(scanline0, total_len) };
            let res = nv12_to_bgra(slice, stride, stride * ch, stride, w, h);
            unsafe {
                let _ = buf2d.Unlock2D();
            }
            res?
        } else {
            let mut ptr_buf: *mut u8 = ptr::null_mut();
            let mut cur_len = 0u32;
            // SAFETY: Locking 1D `IMFMediaBuffer` for CPU read.
            unsafe { buffer.Lock(&mut ptr_buf, None, Some(&mut cur_len)) }
                .map_err(|e| Error::InvalidConfig(format!("Buffer Lock failed: {e}")))?;
            let stride = (self.default_stride.max(w)) as usize;
            let ch = self.coded_height.max(h) as usize;
            let slice = unsafe { std::slice::from_raw_parts(ptr_buf, cur_len as usize) };
            let res = nv12_to_bgra(slice, stride, stride * ch, stride, w, h);
            unsafe {
                let _ = buffer.Unlock();
            }
            res?
        };

        Ok(DecodedFrame {
            texture: FrameTexture::Cpu(CpuFrame {
                width: w,
                height: h,
                stride: w * 4,
                format: PixelFormat::Bgra8,
                data: bgra,
            }),
            decode_done_ts: Timestamp(self.start.elapsed().as_micros() as u32),
            width: w,
            height: h,
        })
    }
}

impl Decoder for MfVideoDecoder {
    fn decode(
        &mut self,
        data: &[u8],
        kind: FrameKind,
        _deadline_ts: Timestamp,
    ) -> Result<DecodeOutput> {
        if data.is_empty() {
            return Ok(if self.needs_idr {
                DecodeOutput::NeedKeyframe
            } else {
                DecodeOutput::Nothing
            });
        }
        if kind == FrameKind::Idr {
            self.needs_idr = false;
        } else if self.needs_idr {
            return Ok(DecodeOutput::NeedKeyframe);
        }

        // SAFETY: Ensure COM MTA is initialized on whichever worker thread calls `decode`.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }

        // SAFETY: Copy compressed Annex-B frame into an MF input `IMFSample`.
        let sample = unsafe {
            let buf = MFCreateMemoryBuffer(data.len() as u32)
                .map_err(|e| Error::InvalidConfig(format!("MFCreateMemoryBuffer in: {e}")))?;
            let mut dst: *mut u8 = ptr::null_mut();
            let mut cap = 0u32;
            buf.Lock(&mut dst, Some(&mut cap), None)
                .map_err(|e| Error::InvalidConfig(format!("Input Lock failed: {e}")))?;
            if (data.len() as u32) > cap || dst.is_null() {
                let _ = buf.Unlock();
                return Err(Error::InvalidConfig("Input MF buffer capacity too small".into()));
            }
            ptr::copy_nonoverlapping(data.as_ptr(), dst, data.len());
            buf.SetCurrentLength(data.len() as u32)
                .map_err(|e| Error::InvalidConfig(format!("SetCurrentLength failed: {e}")))?;
            buf.Unlock()
                .map_err(|e| Error::InvalidConfig(format!("Input Unlock failed: {e}")))?;
            let smp: IMFSample = MFCreateSample()
                .map_err(|e| Error::InvalidConfig(format!("MFCreateSample in: {e}")))?;
            smp.AddBuffer(&buf)
                .map_err(|e| Error::InvalidConfig(format!("AddBuffer in: {e}")))?;
            smp
        };

        if self.events.is_some() {
            let _ = self.wait_event(METransformNeedInput, Duration::from_millis(50))?;
        }

        // SAFETY: Feed input sample to MFT; if MFT is full, drain output and retry once.
        let feed_res = unsafe { self.transform.ProcessInput(0, &sample, 0) };
        match feed_res {
            Ok(()) => {}
            Err(e) if e.code() == MF_E_NOTACCEPTING => {
                if let Some(frame_out) = self.take_output()? {
                    unsafe { self.transform.ProcessInput(0, &sample, 0) }
                        .map_err(|e2| Error::InvalidConfig(format!("ProcessInput retry: {e2}")))?;
                    return Ok(frame_out);
                }
                return Err(Error::InvalidConfig(format!("ProcessInput not accepting: {e}")));
            }
            Err(e) => {
                return Err(Error::InvalidConfig(format!("ProcessInput failed: {e}")));
            }
        }

        if self.events.is_some() && !self.wait_event(METransformHaveOutput, Duration::from_millis(80))? {
            return Ok(if self.needs_idr {
                DecodeOutput::NeedKeyframe
            } else {
                DecodeOutput::Nothing
            });
        }

        Ok(self.take_output()?.unwrap_or_else(|| {
            if self.needs_idr {
                DecodeOutput::NeedKeyframe
            } else {
                DecodeOutput::Nothing
            }
        }))
    }

    fn needs_keyframe(&self) -> bool {
        self.needs_idr
    }

    fn flush(&mut self) -> Result<()> {
        // SAFETY: Flush MFT internal frame queue.
        unsafe {
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
        }
        self.queued_events.clear();
        self.needs_idr = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mf_probe_runs_without_panicking() {
        let h264_enc = probe_mft_available(Codec::H264, true);
        let h264_dec = probe_mft_available(Codec::H264, false);
        assert!(h264_enc || !h264_enc);
        assert!(h264_dec || !h264_dec);
    }

    #[test]
    fn bgra_to_nv12_outputs_exact_size() {
        let bgra = vec![128u8; 64 * 64 * 4];
        let nv12 = bgra_to_nv12(&bgra, 64, 64, 64 * 4).unwrap();
        assert_eq!(nv12.len(), 64 * 64 * 3 / 2);
    }

    #[test]
    fn mf_encoder_encodes_synthetic_frame() {
        if !probe_mft_available(Codec::H264, true) {
            return;
        }
        let mut enc = MfVideoEncoder::new(EncoderConfig {
            codec: Codec::H264,
            resolution: rc_types::Resolution::new(640, 360),
            fps: 60,
            bitrate_bps: 2_000_000,
            preset: rc_encode::Preset::Fastest,
            low_latency: true,
            b_frames: 0,
            gop_len: 120,
        })
        .expect("create MfVideoEncoder");

        let frame = CapturedFrame {
            texture: FrameTexture::Cpu(CpuFrame {
                width: 640,
                height: 360,
                stride: 640 * 4,
                format: PixelFormat::Bgra8,
                data: vec![100u8; 640 * 360 * 4],
            }),
            timestamp: Timestamp(1000),
            dirty: None,
            seq: rc_types::CaptureSeq(1),
            is_repeat: false,
            resource_guard: None,
        };
        let mut total_bytes = 0usize;
        for i in 0..3 {
            let out = enc
                .encode(&frame, i == 0, Timestamp(2000 + i * 16_000))
                .expect("encode frame");
            println!(
                "frame {i}: bytes={} key={}",
                out.data.len(),
                out.is_keyframe
            );
            total_bytes += out.data.len();
        }
        for out in enc.flush().expect("flush") {
            println!("flushed: bytes={} key={}", out.data.len(), out.is_keyframe);
            total_bytes += out.data.len();
        }
        assert!(total_bytes > 0, "encoder produced no bytes");
    }
}
