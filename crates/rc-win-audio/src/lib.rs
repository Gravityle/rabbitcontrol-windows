//! WASAPI loopback audio capture and low-latency audio playback for RabbitControl Windows.

use std::collections::VecDeque;
use std::time::Instant;

use rc_audio::{
    AudioBackendProvider, AudioCapture, AudioPlayer, PcmFrame, DEFAULT_CHANNELS,
    DEFAULT_SAMPLE_RATE, SAMPLES_PER_CHANNEL_20MS,
};
use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioCaptureClient, IAudioClient, IAudioRenderClient, IMMDeviceEnumerator,
    MMDeviceEnumerator, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
};

const WAVE_FORMAT_PCM: u16 = 1;
const REFTIMES_PER_SEC: i64 = 10_000_000;

fn ensure_com() {
    // SAFETY: Idempotent per-thread COM initialization; S_FALSE/RPC_E_CHANGED_MODE are harmless.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

fn pcm16_wave_format(sample_rate: u32, channels: u8) -> WAVEFORMATEX {
    let block_align = u16::from(channels) * 2;
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM,
        nChannels: u16::from(channels),
        nSamplesPerSec: sample_rate,
        nAvgBytesPerSec: sample_rate * u32::from(block_align),
        nBlockAlign: block_align,
        wBitsPerSample: 16,
        cbSize: 0,
    }
}

/// WASAPI system loopback [`AudioCapture`].
pub struct WasapiCapture {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    sample_rate: u32,
    channels: u8,
    pending: VecDeque<i16>,
    start: Instant,
    stopped: bool,
}

// SAFETY: Owned COM interfaces accessed only via `&mut self`.
unsafe impl Send for WasapiCapture {}

impl WasapiCapture {
    /// Opens default render endpoint in WASAPI loopback mode (`48kHz`, `2ch`, `PCM16`).
    pub fn open_default() -> Result<Self, String> {
        ensure_com();
        let sample_rate = DEFAULT_SAMPLE_RATE;
        let channels = DEFAULT_CHANNELS;
        let fmt = pcm16_wave_format(sample_rate, channels);

        // SAFETY: Standard WASAPI loopback initialization.
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .map_err(|e| format!("CoCreateInstance(MMDeviceEnumerator) failed: {e}"))?;
            let device = enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .map_err(|e| format!("GetDefaultAudioEndpoint failed: {e}"))?;
            let client: IAudioClient = device
                .Activate(CLSCTX_ALL, None)
                .map_err(|e| format!("IAudioClient Activate failed: {e}"))?;

            let buf_duration = REFTIMES_PER_SEC / 10; // 100 ms buffer
            client
                .Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_LOOPBACK
                        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                        | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                    buf_duration,
                    0,
                    &fmt,
                    None,
                )
                .map_err(|e| format!("IAudioClient::Initialize(loopback) failed: {e}"))?;

            let capture: IAudioCaptureClient = client
                .GetService()
                .map_err(|e| format!("GetService<IAudioCaptureClient> failed: {e}"))?;
            client
                .Start()
                .map_err(|e| format!("IAudioClient::Start failed: {e}"))?;

            Ok(Self {
                client,
                capture,
                sample_rate,
                channels,
                pending: VecDeque::new(),
                start: Instant::now(),
                stopped: false,
            })
        }
    }

    fn drain_packets(&mut self) {
        if self.stopped {
            return;
        }
        // SAFETY: Non-blocking `GetNextPacketSize` / `GetBuffer` / `ReleaseBuffer` loop.
        unsafe {
            loop {
                let Ok(packet_frames) = self.capture.GetNextPacketSize() else {
                    self.stopped = true;
                    break;
                };
                if packet_frames == 0 {
                    break;
                }
                let mut data_ptr = std::ptr::null_mut();
                let mut num_frames = 0u32;
                let mut flags = 0u32;
                if self
                    .capture
                    .GetBuffer(&mut data_ptr, &mut num_frames, &mut flags, None, None)
                    .is_err()
                {
                    self.stopped = true;
                    break;
                }
                let sample_cnt = (num_frames as usize) * usize::from(self.channels);
                if !data_ptr.is_null() && (flags & 0x2) == 0 {
                    // AUDCLNT_BUFFERFLAGS_SILENT == 0x2
                    let slice = std::slice::from_raw_parts(data_ptr as *const i16, sample_cnt);
                    self.pending.extend(slice.iter().copied());
                } else {
                    self.pending.extend(std::iter::repeat_n(0i16, sample_cnt));
                }
                let _ = self.capture.ReleaseBuffer(num_frames);
            }
        }
    }
}

impl AudioCapture for WasapiCapture {
    fn try_recv_frame(&mut self) -> Option<PcmFrame> {
        self.drain_packets();
        let needed = SAMPLES_PER_CHANNEL_20MS * usize::from(self.channels);
        if self.pending.len() < needed {
            return None;
        }
        let samples: Vec<i16> = self.pending.drain(..needed).collect();
        Some(PcmFrame {
            sample_rate: self.sample_rate,
            channels: self.channels,
            timestamp_us: self.start.elapsed().as_micros() as u32,
            samples,
        })
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn channels(&self) -> u8 {
        self.channels
    }

    fn stop(&mut self) {
        if !self.stopped {
            self.stopped = true;
            // SAFETY: Stopping active WASAPI audio client.
            unsafe {
                let _ = self.client.Stop();
            }
        }
    }

    fn is_stopped(&self) -> bool {
        self.stopped
    }
}

/// WASAPI low-latency shared-mode [`AudioPlayer`].
pub struct WasapiPlayer {
    client: IAudioClient,
    render: IAudioRenderClient,
    buffer_frames: u32,
    channels: u8,
    muted: bool,
    stopped: bool,
}

// SAFETY: Owned COM interfaces accessed only via `&mut self`.
unsafe impl Send for WasapiPlayer {}

impl WasapiPlayer {
    /// Opens default render endpoint for PCM16 playback at `(sample_rate, channels)`.
    pub fn open_default(sample_rate: u32, channels: u8) -> Result<Self, String> {
        ensure_com();
        let fmt = pcm16_wave_format(sample_rate, channels);

        // SAFETY: Standard WASAPI render initialization.
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .map_err(|e| format!("CoCreateInstance(MMDeviceEnumerator) failed: {e}"))?;
            let device = enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .map_err(|e| format!("GetDefaultAudioEndpoint failed: {e}"))?;
            let client: IAudioClient = device
                .Activate(CLSCTX_ALL, None)
                .map_err(|e| format!("IAudioClient Activate failed: {e}"))?;

            let buf_duration = REFTIMES_PER_SEC / 10; // 100 ms buffer
            client
                .Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                    buf_duration,
                    0,
                    &fmt,
                    None,
                )
                .map_err(|e| format!("IAudioClient::Initialize(render) failed: {e}"))?;

            let buffer_frames = client
                .GetBufferSize()
                .map_err(|e| format!("GetBufferSize failed: {e}"))?;
            let render: IAudioRenderClient = client
                .GetService()
                .map_err(|e| format!("GetService<IAudioRenderClient> failed: {e}"))?;
            client
                .Start()
                .map_err(|e| format!("IAudioClient::Start failed: {e}"))?;

            Ok(Self {
                client,
                render,
                buffer_frames,
                channels,
                muted: false,
                stopped: false,
            })
        }
    }
}

impl AudioPlayer for WasapiPlayer {
    fn push_frame(&mut self, frame: &PcmFrame) -> Result<(), String> {
        if self.stopped {
            return Err("audio player is stopped".to_string());
        }
        let ch = usize::from(self.channels);
        if ch == 0 || frame.samples.is_empty() {
            return Ok(());
        }
        let req_frames = (frame.samples.len() / ch) as u32;
        if req_frames == 0 {
            return Ok(());
        }
        // SAFETY: Non-blocking `GetCurrentPadding` / `GetBuffer` / `ReleaseBuffer`.
        unsafe {
            let padding = self
                .client
                .GetCurrentPadding()
                .map_err(|e| format!("GetCurrentPadding failed: {e}"))?;
            let available = self.buffer_frames.saturating_sub(padding);
            if available < req_frames {
                // Drop frame when buffer is full to keep latency bounded.
                return Ok(());
            }
            let ptr = self
                .render
                .GetBuffer(req_frames)
                .map_err(|e| format!("GetBuffer failed: {e}"))?;
            let dst = std::slice::from_raw_parts_mut(ptr as *mut i16, (req_frames as usize) * ch);
            if self.muted {
                dst.fill(0);
            } else {
                dst.copy_from_slice(&frame.samples[..(req_frames as usize) * ch]);
            }
            self.render
                .ReleaseBuffer(req_frames, 0)
                .map_err(|e| format!("ReleaseBuffer failed: {e}"))?;
        }
        Ok(())
    }

    fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
    }

    fn is_muted(&self) -> bool {
        self.muted
    }

    fn stop(&mut self) {
        if !self.stopped {
            self.stopped = true;
            // SAFETY: Stopping active WASAPI render client.
            unsafe {
                let _ = self.client.Stop();
            }
        }
    }
}

/// Windows WASAPI implementation of [`AudioBackendProvider`].
#[derive(Debug, Default)]
pub struct WinWasapiProvider;

impl AudioBackendProvider for WinWasapiProvider {
    fn create_system_audio_capture(&self) -> Result<Box<dyn AudioCapture>, String> {
        Ok(Box::new(WasapiCapture::open_default()?))
    }

    fn create_audio_player(
        &self,
        sample_rate: u32,
        channels: u8,
    ) -> Result<Box<dyn AudioPlayer>, String> {
        Ok(Box::new(WasapiPlayer::open_default(sample_rate, channels)?))
    }
}
