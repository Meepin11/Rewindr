//! Application state and the glue between the engine modules and the Tauri shell.

use crate::audio::{self, Controls, Feeder, Kind};
use crate::clips::{ClipJob, ClipManager, ClipState, ExportOptions};
use crate::ffmpeg::{self, Capabilities};
use crate::games::GameDetector;
use crate::hotkeys::Binding;
use crate::library::{self, Library};
use crate::monitors::{self, Monitor};
use crate::gpuscale::{ScalerCfg, ScalerHandle};
use crate::pipeline::{AudioInput, GpuVideoInput, PipelineCfg};
use crate::recorder::{now_ms, CfgFactory, RecState, Recorder, RecorderStatus, RunGuard};
use crate::settings::{self, ClipHotkey, GameSettings, Settings};
use crate::storage;
use parking_lot::Mutex;
use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};
use tauri_plugin_notification::NotificationExt;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyStatus {
    pub id: String,
    pub accelerator: String,
    pub registered: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub version: String,
    pub updates: crate::updates::Status,
    pub settings: Settings,
    pub effective_save_dir: String,
    pub effective_buffer_dir: String,
    pub caps: Capabilities,
    pub monitors: Vec<Monitor>,
    pub active_monitor_id: String,
    pub audio_devices: audio::AudioDevices,
    pub recorder: RecorderStatus,
    pub save_storage: storage::StorageInfo,
    pub buffer_storage: storage::StorageInfo,
    pub hotkeys: Vec<HotkeyStatus>,
    pub jobs: Vec<ClipJob>,
    pub notes: Vec<String>,
    pub library_count: i64,
    pub library_progress: library::ScanProgress,
    pub current_app: Option<CurrentApp>,
    pub log_dir: String,
    pub data_dir: String,
    pub autostart_note: Option<String>,
    pub voice_active: bool,
    pub voice_note: Option<String>,
    pub clean_note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CurrentApp {
    pub name: String,
    pub exe: String,
    pub is_game: bool,
    pub fullscreen: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveResult {
    pub ok: bool,
    pub issues: Vec<settings::ValidationIssue>,
}

/// Everything tied to one FFmpeg run: audio feeders and (optionally) the GPU resizer.
struct RunResources {
    _feeders: Vec<Feeder>,
    gpu: Option<ScalerHandle>,
    gpu_failures: Arc<AtomicU32>,
    started: Instant,
}
impl RunGuard for RunResources {}
impl Drop for RunResources {
    fn drop(&mut self) {
        if let Some(g) = &self.gpu {
            if g.error.lock().is_some() {
                self.gpu_failures.fetch_add(1, Ordering::SeqCst);
            } else if self.started.elapsed() > Duration::from_secs(60) {
                self.gpu_failures.store(0, Ordering::SeqCst);
            }
        }
    }
}

/// After this many GPU-resize runs in a row that ended with an error, fall back to CPU resizing.
const GPU_RESIZE_MAX_FAILURES: u32 = 2;

/// Empirical (flash+beep rig): puts GPU-resized video in step with audio; see pipeline.rs AUDIO_PIPELINE_LATENCY_MS.
const GPU_STAMP_SHIFT_MS: i32 = -50;

pub struct AppState {
    pub app: AppHandle,
    pub updates: Mutex<crate::updates::Status>,
    pub data_dir: PathBuf,
    pub log_dir: PathBuf,
    pub settings_path: PathBuf,
    pub settings: Arc<Mutex<Settings>>,
    pub game_cfg: Arc<Mutex<GameSettings>>,
    pub caps: Mutex<Capabilities>,
    pub recorder: Arc<Recorder>,
    pub clips: Mutex<Option<Arc<ClipManager>>>,
    pub library: Arc<Library>,
    pub games: Arc<GameDetector>,
    watcher: Mutex<Option<library::Watcher>>,
    watched_root: Mutex<String>,
    pub audio_ctl: Arc<Mutex<Vec<(Kind, Arc<Controls>)>>>,
    pub hotkey_status: Mutex<Vec<HotkeyStatus>>,
    bindings: Mutex<Vec<Arc<Binding>>>,
    pub monitors: Mutex<Vec<Monitor>>,
    pub notes: Arc<Mutex<Vec<String>>>,
    active_monitor: Arc<Mutex<String>>,
    notified: Mutex<HashSet<u64>>,
    /// When the banner shown at key-press ends; a later error/note banner waits for this so it appears AFTER it.
    clip_banner_until: Mutex<Option<Instant>>,
    quitting: AtomicBool,
    pub last_audio_error: Arc<Mutex<String>>,
    gpu_failures: Arc<AtomicU32>,
    /// Why "Start with Windows" isn't fully working (shown under the switch); None = fine or off.
    autostart_note: Mutex<Option<String>>,
    /// Running voice-command listener, and why it isn't (shown under the voice settings).
    voice: Mutex<Option<crate::voice::Listener>>,
    voice_note: Mutex<Option<String>>,
    /// Last automatic storage cleanup, in words (shown under the storage limit).
    pub clean_note: Mutex<Option<String>>,
    voice_last: Mutex<Option<Instant>>,
    voice_gen: AtomicU32,
}

pub fn default_save_dir(app: &AppHandle) -> PathBuf {
    app.path().video_dir().unwrap_or_else(|_| PathBuf::from("C:\\Users\\Public\\Videos")).join("Rewind Clips")
}

impl AppState {
    pub fn new(app: &AppHandle) -> anyhow::Result<Arc<AppState>> {
        let data_dir = app.path().app_data_dir()?;
        let log_dir = app.path().app_log_dir().unwrap_or_else(|_| data_dir.join("logs"));
        std::fs::create_dir_all(&data_dir)?;
        let settings_path = data_dir.join("settings.json");
        let first_run = !settings_path.exists();
        let mut s = settings::load(&settings_path);
        if s.storage.save_dir.trim().is_empty() {
            s.storage.save_dir = default_save_dir(app).to_string_lossy().into();
        }
        if first_run {
            let _ = settings::save(&settings_path, &s);
        }
        let library = Library::open(data_dir.join("library.db"), data_dir.join("thumbs"))?;
        let game_cfg = Arc::new(Mutex::new(s.games.clone()));
        let st = Arc::new(AppState {
            app: app.clone(),
            data_dir,
            log_dir,
            settings_path,
            settings: Arc::new(Mutex::new(s)),
            game_cfg,
            caps: Mutex::new(Capabilities::default()),
            recorder: Arc::new(Recorder::new()),
            clips: Mutex::new(None),
            library,
            games: GameDetector::new(),
            watcher: Mutex::new(None),
            watched_root: Mutex::new(String::new()),
            audio_ctl: Arc::new(Mutex::new(Vec::new())),
            hotkey_status: Mutex::new(Vec::new()),
            updates: Mutex::new(crate::updates::Status::Idle),
            bindings: Mutex::new(Vec::new()),
            monitors: Mutex::new(Vec::new()),
            notes: Arc::new(Mutex::new(Vec::new())),
            active_monitor: Arc::new(Mutex::new(String::new())),
            notified: Mutex::new(HashSet::new()),
            clip_banner_until: Mutex::new(None),
            quitting: AtomicBool::new(false),
            last_audio_error: Arc::new(Mutex::new(String::new())),
            gpu_failures: Arc::new(AtomicU32::new(0)),
            autostart_note: Mutex::new(None),
            voice: Mutex::new(None),
            voice_note: Mutex::new(None),
            clean_note: Mutex::new(None),
            voice_last: Mutex::new(None),
            voice_gen: AtomicU32::new(0),
        });
        Ok(st)
    }

    // ------------------------------------------------------------------ paths

    /// The user's own chime, if one is chosen and its converted copy still exists.
    pub fn custom_sound(&self, s: &Settings) -> Option<PathBuf> {
        let p = crate::sound::custom_path(&self.data_dir);
        (!s.app.custom_sound_name.trim().is_empty() && p.is_file()).then_some(p)
    }

    pub fn save_dir(&self, s: &Settings) -> PathBuf {
        if s.storage.save_dir.trim().is_empty() { default_save_dir(&self.app) } else { PathBuf::from(&s.storage.save_dir) }
    }

    pub fn buffer_dir(&self, s: &Settings) -> PathBuf {
        if s.storage.temp_dir.trim().is_empty() {
            self.app.path().app_local_data_dir().unwrap_or_else(|_| self.data_dir.clone()).join("buffer")
        } else {
            PathBuf::from(&s.storage.temp_dir)
        }
    }

    // ------------------------------------------------------------------ startup

    /// Make Windows' startup list match the setting (also run at every launch, so a lost entry is repaired).
    pub fn sync_autostart(&self, enabled: bool) {
        *self.autostart_note.lock() = crate::autostart::sync(enabled);
    }

    pub fn boot(self: &Arc<Self>) {
        let enabled = self.settings.lock().app.launch_at_startup;
        self.sync_autostart(enabled);
        self.restart_voice();
        // Clip manager + callbacks
        let me = self.clone();
        let cm = ClipManager::new(self.recorder.clone(), Arc::new(move |job| me.on_clip_job(job)));
        *self.clips.lock() = Some(cm);

        let me = self.clone();
        self.recorder.set_status_callback(Arc::new(move |s| me.on_recorder_status(s)));

        let me = self.clone();
        let me2 = self.clone();
        self.library.set_callbacks(
            Arc::new(move |p| {
                let _ = me.app.emit("library-progress", p);
            }),
            Arc::new(move || {
                let _ = me2.app.emit("library-changed", ());
            }),
        );

        prune_playback_cache(&self.data_dir.join("playback"));
        self.games.spawn_poller(self.game_cfg.clone());

        *self.monitors.lock() = monitors::list();

        // Heavy probing off the main thread; recording starts once we know what the GPU can do.
        let me = self.clone();
        std::thread::Builder::new()
            .name("rewind-boot".into())
            .spawn(move || {
                let caps = ffmpeg::probe();
                tracing::info!(
                    "capabilities: ffmpeg={:?} encoders={:?} ddagrab={}",
                    caps.ffmpeg_version,
                    caps.encoders.iter().map(|e| (&e.id, e.h264, e.hevc)).collect::<Vec<_>>(),
                    caps.has_ddagrab
                );
                *me.caps.lock() = caps;
                me.library.refresh_tools();
                me.apply_library_root();
                me.start_recording_if_enabled();
                let _ = me.app.emit("state-changed", ());
            })
            .ok();

        // Storage limit: shortly after start, then every 30 minutes (other recorders add files too).
        let me = self.clone();
        std::thread::Builder::new()
            .name("rewind-retention".into())
            .spawn(move || {
                std::thread::sleep(Duration::from_secs(45));
                loop {
                    crate::retention::run(&me, false);
                    std::thread::sleep(Duration::from_secs(30 * 60));
                }
            })
            .ok();

        self.register_hotkeys();
        self.watch_hotkeys();
        self.spawn_watchdogs();
        self.refresh_tray();
    }

    pub fn shutdown(&self) {
        if self.quitting.swap(true, Ordering::SeqCst) {
            return;
        }
        tracing::info!("shutting down");
        self.bindings.lock().clear();
        self.games.stop();
        let clips = self.clip_manager();
        if let Some(manager) = &clips {
            manager.begin_shutdown();
        }
        self.recorder.begin_shutdown();

        // One budget for all workers, even with overlapping exports or a stuck driver.
        let deadline = Instant::now() + Duration::from_secs(2);
        let pending = || !self.recorder.stopped() || clips.as_ref().is_some_and(|m| m.has_pending());
        while pending() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        if pending() {
            tracing::warn!("shutdown deadline reached, terminating media processes");
        }
        ffmpeg::stop_processes();
        // Allow interrupted exports to remove their temporary files.
        let cleanup = Instant::now() + Duration::from_millis(150);
        while pending() && Instant::now() < cleanup {
            std::thread::sleep(Duration::from_millis(10));
        }
        if let Err(e) = self.app.global_shortcut().unregister_all() {
            tracing::warn!("hotkey cleanup failed: {e}");
        }
    }

    pub fn is_quitting(&self) -> bool {
        self.quitting.load(Ordering::SeqCst)
    }

    // ------------------------------------------------------------------ recording

    pub fn ffmpeg_path(&self) -> Option<PathBuf> {
        self.caps.lock().ffmpeg_path.as_ref().map(PathBuf::from).or_else(|| ffmpeg::locate("ffmpeg"))
    }

    pub fn start_recording_if_enabled(self: &Arc<Self>) {
        if self.is_quitting() {
            return;
        }
        let s = self.settings.lock().clone();
        self.recorder.set_retention_for_pre_seconds(s.max_pre_seconds());
        if !s.recording.recording_enabled {
            self.recorder.stop();
            return;
        }
        let Some(ff) = self.ffmpeg_path() else {
            tracing::error!("ffmpeg not found");
            self.notify_error("FFmpeg is missing", "Rewind can't find its recording engine (ffmpeg.exe). Reinstall Rewind to fix this.");
            return;
        };
        let buffer = self.buffer_dir(&s);
        self.recorder.start(ff, buffer, self.make_factory());
    }

    fn make_factory(self: &Arc<Self>) -> CfgFactory {
        let me = self.clone();
        Arc::new(move |epoch| {
            let s = me.settings.lock().clone();
            let caps = me.caps.lock().clone();
            let mut notes: Vec<String> = Vec::new();

            let all = monitors::list();
            *me.monitors.lock() = all.clone();
            let (m, fell_back) = monitors::resolve(&all, &s.recording.monitor_id)
                .ok_or_else(|| "No monitor was found to record. Check your display connections.".to_string())?;
            if fell_back {
                notes.push(format!("The monitor you chose isn't connected, so Rewind is recording the primary display (Monitor {}) instead.", m.number));
            }
            *me.active_monitor.lock() = monitors::signature(m);
            me.recorder.set_monitor(&m.id);

            let (encoder, codec, note) = me.recorder.resolve_encoder(&caps, &s.recording.encoder, &s.recording.codec);
            if let Some(n) = note {
                tracing::info!("recording encoder selection: {n}");
                notes.push(n);
            }
            if !caps.has_ddagrab && m.hdr_white.is_none() {
                return Err("This copy of FFmpeg can't capture the screen (ddagrab is missing). Reinstall Rewind.".into());
            }

            let (out_w, out_h) = monitors::output_size(m, &s.recording.resolution);
            if s.recording.resolution != "auto" {
                let want_h = match s.recording.resolution.as_str() { "720p" => 720, "1080p" => 1080, "1440p" => 1440, _ => 2160 };
                if want_h > m.height {
                    notes.push(format!(
                        "Monitor {} is {}x{}, so {} isn't possible without fake upscaling. Recording at the real {}x{} instead.",
                        m.number, m.width, m.height, s.recording.resolution, out_w, out_h
                    ));
                }
            }
            let scaled = (out_w, out_h) != (m.width & !1, m.height & !1);
            let mut gpu: Option<ScalerHandle> = None;
            let mut gpu_video: Option<GpuVideoInput> = None;
            let (alternate, black) = me.recorder.capture_recovery();
            let alt_path = alternate || std::env::var_os("REWIND_ALT_CAPTURE").is_some();
            let failures = me.gpu_failures.load(Ordering::SeqCst);
            let default_gpu = scaled && s.recording.gpu_resize;
            // ddagrab's 8-bit output discards HDR headroom. Keep scRGB until tone mapping.
            let use_gpu = m.hdr_white.is_some() || ((default_gpu != alt_path) && failures < GPU_RESIZE_MAX_FAILURES);
            if scaled || use_gpu {
                if use_gpu {
                    let pipe = audio::pipe_name("vid", epoch);
                    let scfg = ScalerCfg {
                        hdr_white: m.hdr_white,
                        adapter_index: m.adapter_index,
                        output_index: m.output_index,
                        origin_x: m.x,
                        origin_y: m.y,
                        out_w,
                        out_h,
                        fps: s.recording.fps,
                        cursor: s.recording.capture_cursor,
                        start: Instant::now(),
                    };
                    match ScalerHandle::spawn(scfg, pipe.clone()) {
                        Ok(h) => {
                            gpu_video = Some(GpuVideoInput {
                                tone_mapped: m.hdr_white.is_some(),
                                pipe,
                                width: out_w,
                                height: out_h,
                                start_epoch_us: h.start_epoch_us,
                                stamp_shift_ms: std::env::var("REWIND_GPU_SHIFT_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(GPU_STAMP_SHIFT_MS),
                            });
                            gpu = Some(h);
                        }
                        Err(e) if m.hdr_white.is_some() => return Err(format!("HDR capture could not start: {e}")),
                        Err(e) => notes.push(format!("GPU resizing couldn't start ({e}); using the CPU to resize instead.")),
                    }
                } else if alt_path && default_gpu && failures < GPU_RESIZE_MAX_FAILURES {
                    // (already explained above)
                } else if s.recording.gpu_resize {
                    notes.push("GPU resizing stopped working on this PC, so Rewind is resizing on the CPU instead. This uses more processing power; recording at your screen's native resolution avoids it.".into());
                } else {
                    notes.push(format!(
                        "Recording {}x{} from a {}x{} screen with GPU resizing turned off makes the CPU resize every frame (about one CPU core).",
                        out_w, out_h, m.width, m.height
                    ));
                }
            }
            let backend = if m.hdr_white.is_some() { "DXGI scRGB → SDR BT.709" } else if gpu_video.is_some() { "DXGI/D3D11 NV12" } else { "FFmpeg ddagrab" };
            tracing::info!(
                "capture epoch {epoch}: requested={:?} selected={} adapter={} ({}) output={} origin=({}, {}) native={}x{} @{}Hz backend={backend} black_retries={black} gpu_failures={failures}",
                s.recording.monitor_id, m.id, m.adapter_index, m.adapter, m.output_index, m.x, m.y, m.width, m.height, m.refresh_hz
            );
            if m.hdr_white.is_some() {
                notes.push("Windows HDR is enabled. Rewind tone maps this display to SDR BT.709.".into());
            } else if alternate && gpu_video.is_some() != default_gpu {
                notes.push(format!("Rewind switched capture paths after detecting black frames. Using {backend}."));
            }
            if m.refresh_hz > 0 && m.refresh_hz < s.recording.fps {
                notes.push(format!("Monitor {} only refreshes at {} Hz, so {} FPS can't be fully used.", m.number, m.refresh_hz, s.recording.fps));
            }
            let bitrate = settings::target_bitrate_kbps(&s.recording.quality, s.recording.custom_bitrate_kbps, out_h, s.recording.fps, codec == "hevc");

            // Buffer drive sanity (fail early with a useful message rather than a cryptic ffmpeg error).
            let buf = me.buffer_dir(&s);
            storage::require_local(&buf)?;
            if let Err(e) = std::fs::create_dir_all(&buf) {
                return Err(format!("Can't use the buffer folder {}: {e}", buf.display()));
            }
            if let Some(free) = storage::free_bytes(&buf) {
                if free < 2 * 1024 * 1024 * 1024 {
                    return Err(format!("The buffer drive is almost full ({} free). Free some space or choose another buffer folder in Settings > Storage.", storage::human(free)));
                }
            }

            // Audio
            let mut audio_inputs = Vec::new();
            let mut feeders = Vec::new();
            let mut ctls: Vec<(Kind, Arc<Controls>)> = Vec::new();
            me.last_audio_error.lock().clear();
            for (kind, on, dev, vol, tag, label) in [
                (Kind::System, s.audio.system_enabled, s.audio.system_device.clone(), s.audio.system_volume, "sys", "Game / System"),
                (Kind::Microphone, s.audio.mic_enabled, s.audio.mic_device.clone(), s.audio.mic_volume, "mic", "Microphone"),
            ] {
                if !on {
                    continue;
                }
                let name = audio::pipe_name(tag, epoch);
                match Feeder::spawn(kind, &dev, name.clone(), vol, false) {
                    Ok(f) => {
                        ctls.push((kind, f.controls.clone()));
                        audio_inputs.push(AudioInput { pipe: name, sample_rate: audio::RATE, channels: audio::CHANNELS, label: label.into() });
                        feeders.push(f);
                    }
                    Err(e) => {
                        notes.push(format!("{label} audio couldn't start: {e}"));
                    }
                }
            }
            *me.audio_ctl.lock() = ctls;
            *me.notes.lock() = notes;

            Ok((
                PipelineCfg {
                    adapter_index: m.adapter_index,
                    output_index: m.output_index,
                    native_w: m.width & !1,
                    native_h: m.height & !1,
                    out_w,
                    out_h,
                    fps: s.recording.fps,
                    encoder,
                    codec,
                    bitrate_kbps: bitrate,
                    capture_cursor: s.recording.capture_cursor,
                    audio: audio_inputs,
                    gpu_video,
                    audio_delay_ms: s.audio.sync_offset_ms,
                    seg_dir: buf,
                    epoch,
                },
                Box::new(RunResources { _feeders: feeders, gpu, gpu_failures: me.gpu_failures.clone(), started: Instant::now() }) as Box<dyn RunGuard>,
            ))
        })
    }

    fn on_recorder_status(self: &Arc<Self>, s: &RecorderStatus) {
        if self.is_quitting() {
            return;
        }
        let _ = self.app.emit("recorder-status", s);
        self.refresh_tray();
    }

    // ------------------------------------------------------------------ clips

    fn clip_manager(&self) -> Option<Arc<ClipManager>> {
        self.clips.lock().clone()
    }

    pub fn trigger_clip(self: &Arc<Self>, hotkey_id: &str) {
        let s = self.settings.lock().clone();
        let Some(h) = s.hotkeys.iter().find(|h| h.id == hotkey_id) else {
            tracing::warn!("clip request ignored: unknown shortcut id={hotkey_id}");
            return;
        };
        self.save_clip(&s, h);
    }

    fn save_clip(self: &Arc<Self>, s: &Settings, h: &ClipHotkey) {
        if self.is_quitting() {
            tracing::warn!("clip request ignored: shutting down");
            return;
        }
        let st = self.recorder.status();
        if st.state != RecState::Recording {
            let why = match st.state {
                RecState::Paused => "Recording is paused. Resume it from the tray icon first.".to_string(),
                RecState::Idle => "Recording is turned off. Turn it on in Rewind first.".to_string(),
                _ => format!("Rewind isn't recording right now: {}", st.message),
            };
            self.notify_error("No clip saved", &why);
            return;
        }
        let (Some(ff), Some(cm)) = (self.ffmpeg_path(), self.clip_manager()) else {
            self.notify_error("No clip saved", "The clip engine isn't ready. Check the recording status and try again.");
            return;
        };
        let game = self.games.name_for_press(&s.games, now_ms());
        if let Some(fg) = self.games.current() {
            let game_display = fg.monitor_id.as_deref().unwrap_or("unknown");
            tracing::info!(
                "clip request: epoch={} capture={} backend={} foreground={} display={} covers_screen={} game={}",
                st.epoch, st.monitor, st.capture_backend, fg.exe_name, game_display, fg.fullscreen, fg.is_game
            );
            if fg.is_game && fg.monitor_id.is_some() && !game_display.eq_ignore_ascii_case(&st.monitor) {
                tracing::warn!("game is on {game_display}, but Rewind is recording {}", st.monitor);
            }
        }
        let opts = ExportOptions { save_dir: self.save_dir(s), container: s.recording.container.clone(), ffmpeg: ff };
        let job = cm.request(&h.id, &h.label, h.pre_seconds, h.post_seconds, game, opts);
        if job == 0 {
            tracing::warn!("clip request rejected during shutdown: id={}", h.id);
            return;
        }
        tracing::info!("clip request accepted: id={} job={job}", h.id);
        // Instant feedback at the key press, whatever happens to the clip afterwards. Problems are shown later,
        // after this banner (see on_clip_job).
        let body = format!("{} seconds", h.pre_seconds + h.post_seconds);
        if s.app.overlay_banner {
            self.show_banner("success", "Clipped", &body);
            *self.clip_banner_until.lock() = Some(Instant::now() + Duration::from_millis(BANNER_MS));
        } else if s.app.notifications {
            self.notify("Clipped", &body);
        }
        if s.app.confirm_sound {
            crate::sound::play(self.custom_sound(&s).as_deref());
        }
    }

    /// Run `f` once the banner from the key press has gone (immediately if it already has).
    pub(crate) fn after_clip_banner(self: &Arc<Self>, f: impl FnOnce(&Arc<Self>) + Send + 'static) {
        let wait = self.clip_banner_until.lock().map(|t| t.saturating_duration_since(Instant::now())).unwrap_or_default();
        let me = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(wait + Duration::from_millis(150));
            f(&me);
        });
    }

    fn on_clip_job(self: &Arc<Self>, job: &ClipJob) {
        if self.is_quitting() {
            return;
        }
        let _ = self.app.emit("clip-job", job);
        match &job.state {
            ClipState::Done { path } => {
                if !self.notified.lock().insert(job.id) {
                    return;
                }
                tracing::info!("clip completed: id={} job={}", job.hotkey_id, job.id);
                let s = self.settings.lock().clone();
                let root = self.save_dir(&s);
                let lib = self.library.clone();
                let p = PathBuf::from(path);
                let me = self.clone();
                std::thread::spawn(move || {
                    lib.index_file(&root, &p);
                    crate::retention::run(&me, false);
                });
                // The "Clipped" banner and chime already played at the key press.
                if job.note.is_some() {
                    self.after_clip_banner(|me| {
                        me.notify("Clip saved", "It's shorter than requested (not enough footage was recorded yet).");
                    });
                }
            }
            ClipState::Failed { message } => {
                if !self.notified.lock().insert(job.id) {
                    return;
                }
                tracing::warn!("clip failed: id={} job={}", job.hotkey_id, job.id);
                let message = message.clone();
                self.after_clip_banner(move |me| me.notify_error("Clip failed", &message));
            }
            _ => {}
        }
    }

    pub fn notify(&self, title: &str, body: &str) {
        if !self.show_banner("info", title, body) {
            let _ = self.app.notification().builder().title(title).body(body).show();
        }
    }

    /// Pop a small banner in the top-left corner of the recorded monitor (click-through, never takes focus).
    /// Returns false if banners are off or the window couldn't be made (caller falls back to a Windows notification).
    pub fn show_banner(&self, kind: &str, title: &str, body: &str) -> bool {
        let settings = self.settings.lock();
        if !settings.app.overlay_banner {
            return false;
        }
        let theme = settings.app.theme.clone();
        let want = settings.recording.monitor_id.clone();
        drop(settings);
        fn enc(s: &str) -> String {
            s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
        }
        let all = self.monitors.lock().clone();
        let (mx, my) = monitors::resolve(&all, &want).map(|(m, _)| (m.x, m.y)).unwrap_or((0, 0));
        let url = format!("index.html?overlay=1&theme={}&kind={}&title={}&body={}", enc(&theme), enc(kind), enc(title), enc(body));
        let app = self.app.clone();
        // Replace any banner still on screen.
        if let Some(old) = app.get_webview_window("banner") {
            let _ = old.destroy();
        }
        std::thread::spawn(move || {
            let built = tauri::WebviewWindowBuilder::new(&app, "banner", tauri::WebviewUrl::App(url.into()))
                .title("Rewind banner")
                .inner_size(420.0, 110.0)
                .decorations(false)
                .transparent(true)
                .shadow(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .resizable(false)
                .focused(false)
                .visible(false)
                .build();
            match built {
                Ok(w) => {
                    let _ = w.set_ignore_cursor_events(true);
                    let _ = w.set_position(tauri::PhysicalPosition::new(mx + 24, my + 24));
                    let _ = w.show();
                    std::thread::sleep(Duration::from_millis(BANNER_MS));
                    let _ = w.destroy();
                }
                Err(e) => tracing::warn!("could not show the banner: {e}"),
            }
        });
        true
    }

    /// Errors are always shown (a failed save must never look like a success).
    pub fn notify_error(&self, title: &str, body: &str) {
        tracing::error!("{title}: {body}");
        let _ = self.app.emit("app-error", serde_json::json!({ "title": title, "message": body }));
        if !self.show_banner("error", title, body) {
            let _ = self.app.notification().builder().title(title).body(body).show();
        }
    }

    // ------------------------------------------------------------------ hotkeys

    pub fn register_hotkeys(self: &Arc<Self>) {
        let wanted = hotkey_bindings(&self.settings.lock());
        let gs = self.app.global_shortcut();
        let previous = self.hotkey_status.lock().clone();
        let mut statuses = Vec::new();
        let mut bindings = Vec::new();
        // Keep working shortcuts live during settings edits and retries. Release changed
        // bindings first so two actions can exchange keys in a single save.
        for old in previous.iter().filter(|h| h.registered) {
            if wanted.iter().any(|(id, key, _)| *id == old.id && *key == old.accelerator) {
                continue;
            }
            let result = native_shortcut(&old.accelerator)
                .and_then(|shortcut| gs.unregister(shortcut).map_err(|e| e.to_string()));
            if let Err(e) = result {
                tracing::warn!("hotkey unregister failed: {}: {e}", old.accelerator);
            }
        }

        for (id, accelerator, action) in wanted {
            if let Some(active) = previous.iter().find(|h| h.registered && h.id == id && h.accelerator == accelerator) {
                if let Some(binding) = self.bindings.lock().iter().find(|b| b.id == id && b.key == accelerator) {
                    bindings.push(binding.clone());
                }
                statuses.push(active.clone());
                continue;
            }
            let result = native_shortcut(&accelerator).and_then(|shortcut| {
                let binding = Arc::new(Binding::new(id.clone(), accelerator.clone(), action, shortcut));
                let listener = binding.clone();
                let me = self.clone();
                gs.on_shortcut(shortcut, move |_, _, event| {
                    if event.state() == ShortcutState::Pressed && listener.native_press() {
                        me.handle_hotkey(&listener, "WM_HOTKEY");
                    }
                }).map_err(|e| e.to_string())?;
                bindings.push(binding);
                Ok(())
            });
            let message = match result {
                Ok(()) => {
                    tracing::info!("hotkey registered: id={id} key={accelerator}");
                    String::new()
                }
                Err(e) => {
                    tracing::warn!("hotkey registration failed: id={id} key={accelerator}: {e}");
                    registration_message(&accelerator, &e)
                }
            };
            statuses.push(HotkeyStatus { id, accelerator, registered: message.is_empty(), message });
        }
        let failure = statuses.iter().find(|h| !h.registered).map(|h| h.message.clone());
        *self.bindings.lock() = bindings;
        *self.hotkey_status.lock() = statuses;
        if let Some(message) = failure {
            self.notify_error("Hotkey unavailable", &message);
        }
    }

    fn watch_hotkeys(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let result = std::thread::Builder::new().name("rewind-shortcuts".into()).spawn(move || {
            while let Some(me) = weak.upgrade() {
                if me.is_quitting() {
                    break;
                }
                let bindings = me.bindings.lock();
                let interval = if bindings.is_empty() { 250 } else { 16 };
                for binding in bindings.iter() {
                    if binding.sample() {
                        me.handle_hotkey(binding, "sample");
                    }
                }
                drop(bindings);
                drop(me);
                std::thread::sleep(Duration::from_millis(interval));
            }
        });
        match result {
            Ok(_) => tracing::info!("hotkey listener started: WM_HOTKEY and registered-key sampling"),
            Err(e) => tracing::warn!("hotkey sampling unavailable: {e}"),
        }
    }

    fn handle_hotkey(self: &Arc<Self>, binding: &Arc<Binding>, source: &'static str) {
        let id = &binding.id;
        let key = &binding.key;
        tracing::info!("hotkey pressed: id={id} key={key} source={source}");
        if self.is_quitting() {
            tracing::warn!("hotkey ignored during shutdown: {key}");
            return;
        }
        let me = self.clone();
        let binding = binding.clone();
        let result = std::thread::Builder::new().name("rewind-hotkey".into()).spawn(move || {
            let id = &binding.id;
            let key = &binding.key;
            let s = me.settings.lock().clone();
            let current = hotkey_bindings(&s).into_iter().any(|(i, k, a)| i == *id && k == *key && a == binding.action);
            if me.is_quitting() || !current {
                tracing::warn!("hotkey ignored after settings change or shutdown: id={id} key={key}");
                return;
            }
            let window = me.app.get_webview_window("main");
            tracing::info!("hotkey command: id={id} main_window={} minimized={:?}", window.is_some(), window.and_then(|w| w.is_minimized().ok()));
            match binding.action {
                HotkeyAction::Clip => {
                    if let Some(h) = s.hotkeys.iter().find(|h| h.id == *id) {
                        me.save_clip(&s, h);
                    }
                }
                HotkeyAction::Pause => me.toggle_pause(),
                HotkeyAction::SwitchMonitor => me.switch_monitor(),
            }
        });
        if let Err(e) = result {
            tracing::error!("hotkey worker failed to start: id={id} key={key}: {e}");
            self.notify_error("Shortcut failed", "Rewind couldn't start the shortcut worker. Try again.");
        }
    }

    /// (Re)start listening for the voice phrases in the current settings; stops listening when voice is off.
    pub fn restart_voice(self: &Arc<Self>) {
        // Drop the old listener first (joins its thread) so two never hold the microphone at once.
        let gen = self.voice_gen.fetch_add(1, Ordering::SeqCst) + 1;
        *self.voice.lock() = None;
        *self.voice_note.lock() = None;
        let s = self.settings.lock().clone();
        if !s.app.voice_commands {
            return;
        }
        let commands: Vec<crate::voice::Command> = s
            .hotkeys
            .iter()
            .filter(|h| h.enabled && !h.accelerator.trim().is_empty() && crate::voice::phrase_problem(&h.voice_phrase).is_none())
            .map(|h| crate::voice::Command { id: h.id.clone(), phrase: h.voice_phrase.clone() })
            .collect();
        if commands.is_empty() {
            *self.voice_note.lock() = Some("Type a phrase on at least one hotkey below and Rewind will listen for it.".into());
            return;
        }
        let me = self.clone();
        let on_match: crate::voice::OnMatch = Arc::new(move |id| {
            // One utterance can be reported twice; ignore anything right after a voice clip.
            {
                let mut last = me.voice_last.lock();
                if last.map_or(false, |t| t.elapsed() < Duration::from_millis(2500)) {
                    return;
                }
                *last = Some(Instant::now());
            }
            me.trigger_clip(id);
        });
        let me = self.clone();
        // Starting the recognizer can take a moment; keep it off the caller's thread.
        // Test hook (debug builds only): listen to a recording instead of the microphone.
        #[allow(unused_mut)]
        let mut source = crate::voice::Source::DefaultMic;
        #[cfg(debug_assertions)]
        if let Some(f) = std::env::var_os("REWIND_VOICE_FILE") {
            source = crate::voice::Source::File(f.into());
        }
        #[cfg(debug_assertions)]
        let delay_ms: u64 = std::env::var("REWIND_VOICE_DELAY_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        #[cfg(not(debug_assertions))]
        let delay_ms: u64 = 0;
        std::thread::spawn(move || match {
            std::thread::sleep(Duration::from_millis(delay_ms));
            crate::voice::Listener::start(commands, source, on_match)
        } {
            Ok(l) => {
                tracing::info!("voice commands: listening for voice phrases ({} not learned)", l.rejected.len());
                if me.voice_gen.load(Ordering::SeqCst) != gen {
                    return; // settings changed again while this was starting; the newer listener owns the microphone
                }
                if !l.rejected.is_empty() {
                    *me.voice_note.lock() = Some(format!(
                        "Windows couldn't learn: {}. Try different words (plain dictionary words work best).",
                        l.rejected.iter().map(|p| format!("\"{p}\"")).collect::<Vec<_>>().join(", ")
                    ));
                }
                *me.voice.lock() = Some(l);
            }
            Err(e) => {
                tracing::warn!("voice commands couldn't start: {e}");
                if me.voice_gen.load(Ordering::SeqCst) == gen {
                    *me.voice_note.lock() = Some(e);
                }
            }
        });
    }

    pub fn toggle_pause(self: &Arc<Self>) {
        if self.recorder.is_paused() {
            self.recorder.resume();
            self.notify("Recording resumed", "Rewind is capturing again.");
        } else if self.recorder.is_running() {
            self.recorder.pause();
            self.notify("Recording paused", "Nothing is being captured until you resume.");
        }
        self.refresh_tray();
    }

    /// Cycle to the next monitor. The replay buffer restarts (clips never mix monitors).
    pub fn switch_monitor(self: &Arc<Self>) {
        let all = monitors::list();
        if all.len() < 2 {
            self.notify("Only one monitor", "There is no other monitor to switch to.");
            return;
        }
        let mut s = self.settings.lock().clone();
        let cur = monitors::resolve(&all, &s.recording.monitor_id).map(|(m, _)| m.id.clone()).unwrap_or_default();
        let idx = all.iter().position(|m| m.id == cur).unwrap_or(0);
        let next = &all[(idx + 1) % all.len()];
        s.recording.monitor_id = next.id.clone();
        *self.settings.lock() = s.clone();
        let _ = settings::save(&self.settings_path, &s);
        self.recorder.restart();
        self.notify(
            &format!("Now recording Monitor {}", next.number),
            "The replay buffer was reset, so your next clip only contains footage from this monitor.",
        );
        let _ = self.app.emit("state-changed", ());
    }

    // ------------------------------------------------------------------ settings

    pub fn apply_settings(self: &Arc<Self>, new: Settings) -> SaveResult {
        let issues = new.validate();
        if !issues.is_empty() {
            return SaveResult { ok: false, issues };
        }
        let old = self.settings.lock().clone();
        if let Err(e) = settings::save(&self.settings_path, &new) {
            return SaveResult {
                ok: false,
                issues: vec![settings::ValidationIssue { field: "".into(), message: format!("Couldn't save settings: {e}") }],
            };
        }
        *self.settings.lock() = new.clone();
        *self.game_cfg.lock() = new.games.clone();

        // Live audio controls (no restart needed)
        for (kind, ctl) in self.audio_ctl.lock().iter() {
            match kind {
                Kind::System => ctl.set_gain(new.audio.system_volume),
                Kind::Microphone => ctl.set_gain(new.audio.mic_volume),
            }
        }

        if hotkey_bindings(&old) != hotkey_bindings(&new) || self.hotkey_status.lock().iter().any(|h| !h.registered) {
            self.register_hotkeys();
        }
        if voice_differs(&old, &new) {
            self.restart_voice();
        }
        if old.app.launch_at_startup != new.app.launch_at_startup {
            self.sync_autostart(new.app.launch_at_startup);
        }
        if old.storage.save_dir != new.storage.save_dir {
            self.apply_library_root();
        }
        if pipeline_relevant(&old) != pipeline_relevant(&new) || old.storage.temp_dir != new.storage.temp_dir {
            self.gpu_failures.store(0, Ordering::SeqCst);
            if old.recording.recording_enabled != new.recording.recording_enabled || old.storage.temp_dir != new.storage.temp_dir || !self.recorder.is_running() {
                self.start_recording_if_enabled();
            } else {
                self.recorder.restart();
            }
        }
        self.recorder.set_retention_for_pre_seconds(new.max_pre_seconds());
        self.refresh_tray();
        let _ = self.app.emit("state-changed", ());
        SaveResult { ok: true, issues: vec![] }
    }

    pub fn apply_library_root(self: &Arc<Self>) {
        let s = self.settings.lock().clone();
        let root = self.save_dir(&s);
        if let Err(e) = storage::require_local(&root) {
            tracing::warn!("library unavailable: {e}");
            return;
        }
        let _ = std::fs::create_dir_all(&root);
        {
            let mut cur = self.watched_root.lock();
            if *cur != root.to_string_lossy() {
                *self.watcher.lock() = library::watch(self.library.clone(), root.clone());
                *cur = root.to_string_lossy().into();
            }
        }
        self.library.scan(root);
    }

    pub fn rescan_library(self: &Arc<Self>) {
        let s = self.settings.lock().clone();
        self.library.scan(self.save_dir(&s));
    }

    // ------------------------------------------------------------------ watchdogs

    fn spawn_watchdogs(self: &Arc<Self>) {
        let me = self.clone();
        std::thread::Builder::new()
            .name("rewind-watchdog".into())
            .spawn(move || {
                let mut last_mon_sig = String::new();
                let mut last_save_ok = true;
                loop {
                    std::thread::sleep(Duration::from_secs(2));
                    if me.is_quitting() {
                        break;
                    }
                    // Display hot-plug / resolution change
                    let all = monitors::list();
                    let sig: String = all.iter().map(monitors::signature).collect::<Vec<_>>().join(";");
                    if sig != last_mon_sig {
                        let first = last_mon_sig.is_empty();
                        last_mon_sig = sig;
                        *me.monitors.lock() = all.clone();
                        if !first {
                            let _ = me.app.emit("monitors-changed", ());
                        }
                        let want = me.settings.lock().recording.monitor_id.clone();
                        let desired = monitors::resolve(&all, &want).map(|(m, _)| monitors::signature(m)).unwrap_or_default();
                        let current = me.active_monitor.lock().clone();
                        if !current.is_empty() && me.recorder.is_running() && !me.recorder.is_paused() && desired != current {
                            tracing::info!("display configuration changed from {current} to {desired}; restarting capture");
                            me.gpu_failures.store(0, Ordering::SeqCst);
                            me.recorder.restart();
                        }
                    }
                    // Save drive present? (external drive unplugged)
                    let s = me.settings.lock().clone();
                    let dir = me.save_dir(&s);
                    let ok = drive_ok(&dir);
                    if ok != last_save_ok {
                        last_save_ok = ok;
                        if !ok {
                            me.notify_error("Save drive disconnected", &format!("{} isn't available. Reconnect the drive; Rewind will not save clips anywhere else.", dir.display()));
                        } else {
                            me.notify("Save drive is back", "Clips can be saved again.");
                            me.rescan_library();
                        }
                        let _ = me.app.emit("state-changed", ());
                    }
                }
            })
            .ok();
    }

    // ------------------------------------------------------------------ snapshot

    pub fn snapshot(self: &Arc<Self>) -> Snapshot {
        let s = self.settings.lock().clone();
        let all = self.monitors.lock().clone();
        let active = monitors::resolve(&all, &s.recording.monitor_id).map(|(m, _)| m.id.clone()).unwrap_or_default();
        let cur = self.games.current().map(|o| CurrentApp { name: o.display_name, exe: o.exe_name, is_game: o.is_game, fullscreen: o.fullscreen });
        let jobs = self.clip_manager().map(|c| c.jobs()).unwrap_or_default();
        Snapshot {
            version: env!("CARGO_PKG_VERSION").into(),
            updates: self.updates.lock().clone(),
            effective_save_dir: self.save_dir(&s).to_string_lossy().into(),
            effective_buffer_dir: self.buffer_dir(&s).to_string_lossy().into(),
            caps: self.caps.lock().clone(),
            monitors: all,
            active_monitor_id: active,
            audio_devices: audio::list_devices(),
            recorder: self.recorder.status(),
            save_storage: storage::inspect(&self.save_dir(&s)),
            buffer_storage: storage::inspect(&self.buffer_dir(&s)),
            hotkeys: self.hotkey_status.lock().clone(),
            jobs,
            notes: self.notes.lock().clone(),
            library_count: self.library.count(),
            library_progress: self.library.progress.lock().clone(),
            current_app: cur,
            log_dir: self.log_dir.to_string_lossy().into(),
            data_dir: self.data_dir.to_string_lossy().into(),
            autostart_note: self.autostart_note.lock().clone(),
            voice_active: self.voice.lock().is_some(),
            voice_note: self.voice_note.lock().clone(),
            clean_note: self.clean_note.lock().clone(),
            settings: s,
        }
    }

    pub fn diagnostics(self: &Arc<Self>) -> String {
        let snap = self.snapshot();
        let mut out = String::new();
        out.push_str(&format!("Rewind {}\n", snap.version));
        out.push_str(&format!("Windows: {}\n", std::env::consts::OS));
        out.push_str(&format!("FFmpeg: {:?}\n", snap.caps.ffmpeg_version));
        out.push_str(&format!("Encoders: {}\n", snap.caps.encoders.iter().map(|e| format!("{}(h264:{}, hevc:{})", e.id, e.h264, e.hevc)).collect::<Vec<_>>().join(", ")));
        for m in &snap.monitors {
            out.push_str(&format!("Monitor {}: {} {}x{} @{}Hz on {}{} (adapter {}, output {}, origin {}, {}) HDR white={:?}\n", m.number, m.id, m.width, m.height, m.refresh_hz, m.adapter, if m.primary { " (primary)" } else { "" }, m.adapter_index, m.output_index, m.x, m.y, m.hdr_white));
        }
        let (_, black) = self.recorder.capture_recovery();
        out.push_str(&format!("Capture: epoch {} on {} via {} (black retries: {})\n", snap.recorder.epoch, snap.recorder.monitor, snap.recorder.capture_backend, black));
        if let Some(fg) = self.games.current() {
            out.push_str(&format!("Foreground display: {} (covers screen: {})\n", fg.monitor_id.as_deref().unwrap_or("unknown"), fg.fullscreen));
        }
        out.push_str(&format!("Recorder: {:?} - {} (restarts: {}, buffered {:.0}s)\n", snap.recorder.state, snap.recorder.message, snap.recorder.restarts, snap.recorder.buffered_seconds));
        out.push_str(&format!("Output: {}x{}@{} {} {}\n", snap.recorder.width, snap.recorder.height, snap.recorder.fps, snap.recorder.encoder, snap.recorder.codec));
        out.push_str(&format!("Save folder: {} (connected: {}, writable: {}, free: {})\n", snap.save_storage.path, snap.save_storage.drive_connected, snap.save_storage.writable, snap.save_storage.free_human));
        out.push_str(&format!("Buffer folder: {} (free: {})\n", snap.buffer_storage.path, snap.buffer_storage.free_human));
        out.push_str(&format!("Rewind elevated: {:?}\n", crate::games::rewind_elevated()));
        if let Some(game) = self.games.last_game() {
            out.push_str(&format!("Last detected game: {} (covers screen: {}, elevated: {:?})\n", game.exe_name, game.fullscreen, game.elevated));
        }
        for h in &snap.hotkeys {
            out.push_str(&format!("Hotkey {} [{}]: {}\n", h.accelerator, h.id, if h.registered { "registered".to_string() } else { format!("NOT registered - {}", h.message) }));
        }
        for n in &snap.notes {
            out.push_str(&format!("Note: {n}\n"));
        }
        out.push_str(&format!("Library: {} clips\n", snap.library_count));
        out.push_str(&format!("Logs: {}\n", snap.log_dir));
        out
    }

    // ------------------------------------------------------------------ tray

    pub fn refresh_tray(self: &Arc<Self>) {
        crate::tray::update(self);
    }
}

/// Temporary playback copies older than 3 days are removed.
fn prune_playback_cache(dir: &Path) {
    let cutoff = std::time::SystemTime::now() - Duration::from_secs(3 * 86400);
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let name = e.file_name();
            let Some(key) = name.to_str().and_then(|n| n.strip_suffix(".part.mp4").or_else(|| n.strip_suffix(".mp4"))) else {
                continue;
            };
            if key.len() != 16 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            if e.metadata().and_then(|m| m.modified()).map(|m| m < cutoff).unwrap_or(false) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

fn drive_ok(dir: &Path) -> bool {
    if storage::require_local(dir).is_err() { return false; }
    match dir.ancestors().last() {
        Some(r) if !r.as_os_str().is_empty() => r.exists(),
        _ => true,
    }
}

fn voice_differs(a: &Settings, b: &Settings) -> bool {
    let phrases = |s: &Settings| s.hotkeys.iter().map(|h| (h.id.clone(), h.enabled, h.voice_phrase.clone())).collect::<Vec<_>>();
    a.app.voice_commands != b.app.voice_commands || phrases(a) != phrases(b)
}

#[derive(PartialEq, Clone, Copy)]
pub(crate) enum HotkeyAction {
    Clip,
    Pause,
    SwitchMonitor,
}

fn canonical_key(key: &str) -> String {
    settings::normalize_accelerator(key).unwrap_or_else(|| key.to_owned())
}

fn hotkey_bindings(s: &Settings) -> Vec<(String, String, HotkeyAction)> {
    let mut bindings = Vec::new();
    for h in s.hotkeys.iter().filter(|h| h.enabled && !h.accelerator.trim().is_empty()) {
        bindings.push((h.id.clone(), canonical_key(&h.accelerator), HotkeyAction::Clip));
    }
    if !s.pause_hotkey.trim().is_empty() {
        bindings.push(("pause".into(), canonical_key(&s.pause_hotkey), HotkeyAction::Pause));
    }
    if !s.switch_monitor_hotkey.trim().is_empty() {
        bindings.push(("switch-monitor".into(), canonical_key(&s.switch_monitor_hotkey), HotkeyAction::SwitchMonitor));
    }
    bindings
}

fn native_shortcut(key: &str) -> Result<Shortcut, String> {
    // Settings use Meta for the Windows key. The native parser calls it Super.
    key.replace("Meta+", "Super+").parse::<Shortcut>().map_err(|e| e.to_string())
}

fn registration_message(key: &str, error: &str) -> String {
    if error.starts_with("HotKey already registered:") {
        format!("{key} is already in use by Windows or another app. Close the conflicting app and save settings again, or choose another shortcut.")
    } else {
        format!("Rewind couldn't register {key}. Choose another shortcut or check the logs for details.")
    }
}

/// Settings that change what FFmpeg is asked to do (volume/mute are applied live and excluded).
fn pipeline_relevant(s: &Settings) -> String {
    format!(
        "{:?}|{}|{}|{}|{}|{}|{}|{}",
        s.recording, s.audio.system_enabled, s.audio.mic_enabled, s.audio.system_device, s.audio.mic_device, s.audio.sync_offset_ms, s.storage.temp_dir, ""
    )
}


/// Satisfying "clipped" chime (generated rising bell arpeggio, bundled in the app).
const BANNER_MS: u64 = 5200;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_changes_do_not_restart_the_pipeline() {
        let a = Settings::default();
        let mut b = a.clone();
        b.audio.system_volume = 0.5;
        b.audio.mic_volume = 1.5;
        assert_eq!(pipeline_relevant(&a), pipeline_relevant(&b));
        b.recording.fps = 30;
        assert_ne!(pipeline_relevant(&a), pipeline_relevant(&b));
        let mut c = a.clone();
        c.audio.mic_enabled = true;
        assert_ne!(pipeline_relevant(&a), pipeline_relevant(&c));
    }

    #[test]
    fn hotkey_change_detection() {
        let a = Settings::default();
        let mut b = a.clone();
        assert!(hotkey_bindings(&a) == hotkey_bindings(&b));
        b.hotkeys[0].post_seconds = 10;
        assert!(hotkey_bindings(&a) == hotkey_bindings(&b));
        b.hotkeys[0].enabled = false;
        assert!(hotkey_bindings(&a) != hotkey_bindings(&b));
        b.hotkeys[0].enabled = true;
        b.hotkeys[0].accelerator = "Alt+F7".into();
        assert!(hotkey_bindings(&a) != hotkey_bindings(&b));
    }

    #[test]
    fn hotkey_native_bindings_match_settings() {
        use tauri_plugin_global_shortcut::{Code, Modifiers};
        let bindings = hotkey_bindings(&Settings::default());
        for (_, key, _) in &bindings {
            assert!(native_shortcut(key).is_ok(), "{key}");
        }
        assert_eq!(native_shortcut(&canonical_key("alt + f8")).unwrap(), Shortcut::new(Some(Modifiers::ALT), Code::F8));
        assert_eq!(native_shortcut(&canonical_key("Win+F7")).unwrap(), Shortcut::new(Some(Modifiers::SUPER), Code::F7));
        assert!(native_shortcut("Alt+Banana").is_err());
    }

    #[test]
    fn hotkey_registration_error_distinguishes_conflicts() {
        assert!(registration_message("Alt+F8", "HotKey already registered: ...").contains("already in use"));
        assert!(registration_message("Alt+F8", "Access denied").contains("couldn't register"));
    }

    #[test]
    fn hotkey_elevation_check_handles_current_process() {
        assert!(crate::games::rewind_elevated().is_some());
    }

    #[test]
    fn drive_presence() {
        assert!(drive_ok(Path::new("C:\\Users")));
        if !Path::new("Q:\\").exists() {
            assert!(!drive_ok(Path::new("Q:\\Clips")));
        }
    }
}
