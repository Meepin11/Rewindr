//! Audio capture straight from WASAPI (system loopback + microphone).
//!
//! Each source runs in its own thread and feeds a Windows named pipe that FFmpeg reads as raw
//! 48 kHz stereo float PCM. The thread paces its output against the wall clock and fills gaps with
//! silence: WASAPI loopback delivers *nothing* while nothing is playing, which would otherwise
//! make FFmpeg's audio fall behind the video.

use parking_lot::Mutex;
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Media::Audio::*;
use windows::Win32::Storage::FileSystem::{
    CreateFileW, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_SHARE_NONE, OPEN_EXISTING,
    PIPE_ACCESS_OUTBOUND,
};
use windows::Win32::System::Com::*;
use windows::Win32::System::Pipes::*;

pub const RATE: u32 = 48_000;
pub const CHANNELS: u32 = 2;
/// Output runs this far behind the wall clock so scheduling jitter never causes clicks.
const JITTER_FRAMES: u64 = (RATE as u64) * 40 / 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// What you hear (game, Discord, music): loopback of a playback device.
    System,
    Microphone,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AudioDevices {
    pub outputs: Vec<AudioDevice>,
    pub inputs: Vec<AudioDevice>,
}

struct ComGuard;
impl ComGuard {
    fn new() -> Self {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        ComGuard
    }
}
impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn device_id(d: &IMMDevice) -> String {
    unsafe {
        match d.GetId() {
            Ok(p) => {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as *const _));
                s
            }
            Err(_) => String::new(),
        }
    }
}

fn device_name(d: &IMMDevice) -> String {
    unsafe {
        let Ok(store) = d.OpenPropertyStore(STGM_READ) else { return "Audio device".into() };
        let Ok(v) = store.GetValue(&PKEY_Device_FriendlyName) else { return "Audio device".into() };
        let name = v.to_string();
        if name.trim().is_empty() { "Audio device".into() } else { name }
    }
}

fn list_flow(e: &IMMDeviceEnumerator, flow: EDataFlow) -> Vec<AudioDevice> {
    let mut out = Vec::new();
    unsafe {
        let default_id = e.GetDefaultAudioEndpoint(flow, eConsole).ok().map(|d| device_id(&d));
        let Ok(col) = e.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) else { return out };
        let n = col.GetCount().unwrap_or(0);
        for i in 0..n {
            if let Ok(d) = col.Item(i) {
                let id = device_id(&d);
                out.push(AudioDevice { is_default: default_id.as_deref() == Some(id.as_str()), name: device_name(&d), id });
            }
        }
    }
    out
}

/// Active playback and recording devices right now.
pub fn list_devices() -> AudioDevices {
    let _com = ComGuard::new();
    let Ok(e) = enumerator() else { return AudioDevices::default() };
    AudioDevices { outputs: list_flow(&e, eRender), inputs: list_flow(&e, eCapture) }
}

struct Capture {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    opened_id: String,
    followed_default: bool,
}

fn open_capture(kind: Kind, wanted_id: &str) -> Result<Capture, String> {
    unsafe {
        let e = enumerator().map_err(|e| e.to_string())?;
        let flow = if kind == Kind::System { eRender } else { eCapture };
        let followed_default = wanted_id.is_empty();
        let dev = if followed_default {
            e.GetDefaultAudioEndpoint(flow, eConsole).map_err(|_| match kind {
                Kind::System => "No playback device found.".to_string(),
                Kind::Microphone => "No microphone found.".to_string(),
            })?
        } else {
            let wide: Vec<u16> = wanted_id.encode_utf16().chain(std::iter::once(0)).collect();
            e.GetDevice(PCWSTR(wide.as_ptr())).map_err(|_| "The selected audio device isn't available.".to_string())?
        };
        let opened_id = device_id(&dev);
        let client: IAudioClient = dev.Activate(CLSCTX_ALL, None).map_err(|e| e.to_string())?;
        let wfx = WAVEFORMATEX {
            wFormatTag: 3, // WAVE_FORMAT_IEEE_FLOAT
            nChannels: CHANNELS as u16,
            nSamplesPerSec: RATE,
            nAvgBytesPerSec: RATE * CHANNELS * 4,
            nBlockAlign: (CHANNELS * 4) as u16,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        let mut flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        if kind == Kind::System {
            flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
        }
        client
            .Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 10_000_000, 0, &wfx, None)
            .map_err(|e| format!("Couldn't open the audio device: {e}"))?;
        let capture: IAudioCaptureClient = client.GetService().map_err(|e| e.to_string())?;
        client.Start().map_err(|e| e.to_string())?;
        Ok(Capture { client, capture, opened_id, followed_default })
    }
}

impl Capture {
    /// Move all available frames into `out` (interleaved f32). Err = device lost.
    fn drain(&mut self, out: &mut VecDeque<f32>) -> Result<(), ()> {
        unsafe {
            loop {
                let n = self.capture.GetNextPacketSize().map_err(|_| ())?;
                if n == 0 {
                    return Ok(());
                }
                let mut data: *mut u8 = std::ptr::null_mut();
                let mut frames = 0u32;
                let mut flags = 0u32;
                self.capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None).map_err(|_| ())?;
                let count = frames as usize * CHANNELS as usize;
                if flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data.is_null() {
                    out.extend(std::iter::repeat(0.0f32).take(count));
                } else {
                    let s = std::slice::from_raw_parts(data as *const f32, count);
                    out.extend(s.iter().copied());
                }
                self.capture.ReleaseBuffer(frames).map_err(|_| ())?;
            }
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

struct PipeHandle(HANDLE);
unsafe impl Send for PipeHandle {}

/// Live-adjustable controls and meters shared with the UI.
pub struct Controls {
    gain_bits: AtomicU32,
    pub muted: AtomicBool,
    peak_bits: AtomicU32,
    /// Wall-clock ms at which the first sample was written (for A/V sync calibration). 0 = not yet.
    pub started_wall_ms: AtomicI64,
}

impl Controls {
    fn new(gain: f32, muted: bool) -> Arc<Self> {
        Arc::new(Self {
            gain_bits: AtomicU32::new(gain.to_bits()),
            muted: AtomicBool::new(muted),
            peak_bits: AtomicU32::new(0),
            started_wall_ms: AtomicI64::new(0),
        })
    }
    pub fn set_gain(&self, g: f32) {
        self.gain_bits.store(g.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
    }
    pub fn set_muted(&self, m: bool) {
        self.muted.store(m, Ordering::Relaxed);
    }
    fn gain(&self) -> f32 {
        if self.muted.load(Ordering::Relaxed) { 0.0 } else { f32::from_bits(self.gain_bits.load(Ordering::Relaxed)) }
    }
    /// Peak level 0..1 since the last call (for the UI meter).
    pub fn take_peak(&self) -> f32 {
        f32::from_bits(self.peak_bits.swap(0, Ordering::Relaxed))
    }
}

pub struct Feeder {
    pub pipe_name: String,
    pub kind: Kind,
    pub controls: Arc<Controls>,
    status: Arc<Mutex<String>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Feeder {
    /// Create the pipe (so FFmpeg can open it) and start capturing. `device_id` empty = default.
    pub fn spawn(kind: Kind, device: &str, pipe_name: String, gain: f32, muted: bool) -> Result<Feeder, String> {
        let wide: Vec<u16> = pipe_name.encode_utf16().chain(std::iter::once(0)).collect();
        let h = unsafe {
            CreateNamedPipeW(
                PCWSTR(wide.as_ptr()),
                PIPE_ACCESS_OUTBOUND,
                PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                8192, // tiny on purpose: audio FFmpeg isn't consuming yet must not pile up
                0,
                0,
                None,
            )
        };
        if h == INVALID_HANDLE_VALUE || h.is_invalid() {
            return Err("Couldn't create the audio pipe.".into());
        }
        let controls = Controls::new(gain, muted);
        let stop = Arc::new(AtomicBool::new(false));
        let status = Arc::new(Mutex::new(String::new()));
        let (c2, s2, st2, name2, dev) = (controls.clone(), stop.clone(), status.clone(), pipe_name.clone(), device.to_string());
        let ph = PipeHandle(h);
        let thread = std::thread::Builder::new()
            .name(format!("rewind-audio-{kind:?}"))
            .spawn(move || run(kind, dev, ph, name2, c2, s2, st2))
            .map_err(|e| e.to_string())?;
        Ok(Feeder { pipe_name, kind, controls, status, stop, thread: Some(thread) })
    }

    /// Last problem (device missing, etc.). Empty = fine.
    pub fn status(&self) -> String {
        self.status.lock().clone()
    }
}

impl Drop for Feeder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // If FFmpeg never connected, unblock ConnectNamedPipe by connecting ourselves.
        unblock(&self.pipe_name);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn unblock(name: &str) {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        if let Ok(h) = CreateFileW(PCWSTR(wide.as_ptr()), FILE_GENERIC_READ.0, FILE_SHARE_NONE, None, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, None) {
            let _ = CloseHandle(h);
        }
    }
}

fn now_ms() -> i64 {
    crate::recorder::now_ms()
}

fn write_all(h: HANDLE, bytes: &[u8]) -> bool {
    let mut off = 0usize;
    while off < bytes.len() {
        let mut written = 0u32;
        let r = unsafe { WriteFile(h, Some(&bytes[off..]), Some(&mut written), None) };
        if r.is_err() || written == 0 {
            return false;
        }
        off += written as usize;
    }
    true
}

fn run(kind: Kind, device: String, pipe: PipeHandle, name: String, ctl: Arc<Controls>, stop: Arc<AtomicBool>, status: Arc<Mutex<String>>) {
    let _com = ComGuard::new();
    let h = pipe.0;
    // Wait for FFmpeg to open the pipe.
    unsafe {
        let _ = ConnectNamedPipe(h, None); // ERROR_PIPE_CONNECTED (already connected) is fine too
    }
    if stop.load(Ordering::SeqCst) {
        unsafe {
            let _ = CloseHandle(h);
        }
        return;
    }
    let _ = &name;

    let start = Instant::now();
    ctl.started_wall_ms.store(now_ms(), Ordering::SeqCst);
    let mut written_frames: u64 = 0;
    let mut pending: VecDeque<f32> = VecDeque::new();
    let mut cap: Option<Capture> = None;
    let mut next_open = Instant::now();
    let mut last_default_check = Instant::now();
    let mut captured_frames: u64 = 0;
    let mut last_stat = Instant::now();
    let mut stat_base: u64 = 0;

    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        // (Re)open the device when needed; keep writing silence while it is gone.
        if cap.is_none() && Instant::now() >= next_open {
            match open_capture(kind, &device) {
                Ok(c) => {
                    status.lock().clear();
                    cap = Some(c);
                }
                Err(e) => {
                    *status.lock() = e;
                    next_open = Instant::now() + Duration::from_secs(2);
                }
            }
        }
        // Follow the Windows default device if the user changes it.
        if let Some(c) = &cap {
            if c.followed_default && last_default_check.elapsed() > Duration::from_secs(2) {
                last_default_check = Instant::now();
                if let Ok(e) = enumerator() {
                    let flow = if kind == Kind::System { eRender } else { eCapture };
                    if let Ok(d) = unsafe { e.GetDefaultAudioEndpoint(flow, eConsole) } {
                        if device_id(&d) != c.opened_id {
                            tracing::info!("default audio device changed; re-opening");
                            cap = None;
                            next_open = Instant::now();
                        }
                    }
                }
            }
        }
        if let Some(c) = cap.as_mut() {
            let before = pending.len();
            let drained = c.drain(&mut pending);
            captured_frames += ((pending.len().saturating_sub(before)) / CHANNELS as usize) as u64;
            if drained.is_err() {
                tracing::warn!("audio device lost; will retry");
                *status.lock() = "Audio device disconnected. Waiting for it to come back...".into();
                cap = None;
                next_open = Instant::now() + Duration::from_millis(500);
            }
        }

        if last_stat.elapsed() > Duration::from_secs(10) {
            let secs = last_stat.elapsed().as_secs_f64();
            tracing::info!("audio {kind:?}: captured {:.0} frames/s (nominal {RATE}), buffered {} frames", (captured_frames - stat_base) as f64 / secs, pending.len() / CHANNELS as usize);
            stat_base = captured_frames;
            last_stat = Instant::now();
        }
        // How many frames the wall clock says we owe FFmpeg (minus the jitter allowance).
        let elapsed_frames = (start.elapsed().as_secs_f64() * RATE as f64) as u64;
        let mut owed = elapsed_frames.saturating_sub(JITTER_FRAMES).saturating_sub(written_frames);
        // We were blocked (FFmpeg still starting up, or paused): that audio is stale. FFmpeg stamps
        // data with the wall clock when it reads it, so skip ahead instead of delivering it late.
        if owed > RATE as u64 / 4 {
            written_frames += owed - JITTER_FRAMES.min(owed);
            owed = JITTER_FRAMES.min(owed);
            pending.clear();
        }
        if owed > 0 {
            let avail = (pending.len() / CHANNELS as usize) as u64;
            // Bound latency: if capture ran ahead (clock drift), discard the oldest excess.
            let max_ahead = RATE as u64 / 5;
            if avail > owed + max_ahead {
                let drop_frames = (avail - owed - max_ahead / 2) as usize;
                pending.drain(..drop_frames * CHANNELS as usize);
            }
            let take = owed.min((pending.len() / CHANNELS as usize) as u64);
            let mut buf: Vec<f32> = Vec::with_capacity(owed as usize * CHANNELS as usize);
            buf.extend(pending.drain(..take as usize * CHANNELS as usize));
            buf.resize(owed as usize * CHANNELS as usize, 0.0); // silence for any gap
            let g = ctl.gain();
            let mut peak = 0f32;
            for s in buf.iter_mut() {
                *s = (*s * g).clamp(-1.0, 1.0);
                peak = peak.max(s.abs());
            }
            ctl.peak_bits.fetch_max(peak.to_bits(), Ordering::Relaxed); // valid for non-negative floats
            let bytes: Vec<u8> = buf.iter().flat_map(|f| f.to_le_bytes()).collect();
            if !write_all(h, &bytes) {
                break; // FFmpeg went away
            }
            written_frames += owed;
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    drop(cap);
    unsafe {
        let _ = DisconnectNamedPipe(h);
        let _ = CloseHandle(h);
    }
}

pub fn pipe_name(tag: &str, run: u32) -> String {
    format!("\\\\.\\pipe\\rewind-{}-{}-{}", tag, std::process::id(), run)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipe_names_are_unique_per_run() {
        assert_ne!(pipe_name("sys", 1), pipe_name("sys", 2));
        assert!(pipe_name("mic", 1).starts_with("\\\\.\\pipe\\rewind-mic-"));
    }

    #[test]
    fn controls_gain_and_mute() {
        let c = Controls::new(1.0, false);
        assert_eq!(c.gain(), 1.0);
        c.set_gain(5.0);
        assert_eq!(c.gain(), 2.0); // clamped
        c.set_muted(true);
        assert_eq!(c.gain(), 0.0);
        c.set_muted(false);
        assert_eq!(c.gain(), 2.0);
    }

    #[test]
    fn lists_devices_without_crashing() {
        // Hardware dependent contents; just make sure enumeration is safe.
        let d = list_devices();
        println!("{} outputs, {} inputs", d.outputs.len(), d.inputs.len());
    }
}
