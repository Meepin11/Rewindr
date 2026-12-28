//! Supervises the FFmpeg capture process and maintains the rolling segment index.
//!
//! * FFmpeg writes 1-second MPEG-TS segments and a CSV list of finished segments.
//! * We tail the list, map every segment to wall-clock time, and prune old ones.
//! * If FFmpeg dies or stalls (GPU reset, display change, sleep/wake...) it is restarted
//!   with a new `epoch` so that clips never silently join footage across a discontinuity.

use crate::ffmpeg;
use crate::pipeline::{self, PipelineCfg};
use crate::timeline::{self, Segment};
use parking_lot::Mutex;
use serde::Serialize;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RecState {
    Idle,
    Starting,
    Recording,
    Recovering,
    Paused,
    Error,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecorderStatus {
    pub state: RecState,
    pub message: String,
    pub epoch: u32,
    pub restarts: u32,
    pub buffered_seconds: f64,
    pub encoder: String,
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub monitor: String,
    pub capture_backend: String,
}

impl Default for RecorderStatus {
    fn default() -> Self {
        Self {
            state: RecState::Idle,
            message: "Not recording".into(),
            epoch: 0,
            restarts: 0,
            buffered_seconds: 0.0,
            encoder: String::new(),
            codec: String::new(),
            width: 0,
            height: 0,
            fps: 0,
            monitor: String::new(),
            capture_backend: String::new(),
        }
    }
}

/// Resources tied to one FFmpeg run (audio feeders). Dropped when the run ends.
pub trait RunGuard: Send {}

impl RunGuard for () {}

/// Builds the pipeline for one run. Returns the config plus a guard that is dropped when
/// the run ends (used to tear down audio feeders tied to this FFmpeg instance).
pub type CfgFactory = Arc<dyn Fn(u32) -> Result<(PipelineCfg, Box<dyn RunGuard>), String> + Send + Sync>;
pub type StatusCallback = Arc<dyn Fn(&RecorderStatus) + Send + Sync>;

/// Live failures apply only to the current recording configuration.
#[derive(Default)]
struct EncoderRecovery {
    failed: Vec<(String, String)>,
    amf_download: bool,
    unexplained: Option<(String, String)>,
}

impl EncoderRecovery {
    fn resolve(&self, caps: &ffmpeg::Capabilities, requested: &str, codec: &str) -> (String, String, Option<String>) {
        if self.failed.is_empty() {
            return ffmpeg::resolve_encoder(caps, requested, codec);
        }
        let mut available = caps.clone();
        for (id, codec) in &self.failed {
            if let Some(info) = available.encoders.iter_mut().find(|e| &e.id == id) {
                if codec == "hevc" {
                    info.hevc = false;
                } else {
                    info.h264 = false;
                }
            }
        }
        let (encoder, codec, _) = ffmpeg::resolve_encoder(&available, requested, codec);
        let note = format!("Hardware recording failed. Using {} {} for this session.", encoder.to_uppercase(), codec.to_uppercase());
        (encoder, codec, Some(note))
    }

    fn on_failure(&mut self, cfg: &PipelineCfg, lines: &[String], produced_video: bool) -> Option<String> {
        if cfg.encoder == "cpu" {
            return None;
        }
        let error = lines.join("\n").to_ascii_lowercase();
        let pair = (cfg.encoder.clone(), cfg.codec.clone());
        // Avoid changing encoders on storage and device loss.
        if ["no space left", "permission denied", "access is denied", "access_lost", "broken pipe"]
            .iter().any(|s| error.contains(s))
        {
            self.unexplained = None;
            return None;
        }
        let encoder_error = ["error while opening encoder", "failed to create hardware device", "openencodesession",
            "failed to initialise", "failed to initialize", "error submitting a frame to the encoder",
            "amfrt64.dll", "no capable devices", "cannot load nvcuda", "unsupported codec", "could not open encoder"]
            .iter().any(|s| error.contains(s));
        if !encoder_error && (error.contains("ddagrab") || error.contains("audio")) {
            self.unexplained = None;
            return None;
        }
        // A silent crash or stall can also be a driver failure. Allow one retry first.
        if !encoder_error && (produced_video || self.unexplained.as_ref() != Some(&pair)) {
            self.unexplained = if produced_video { None } else { Some(pair) };
            return None;
        }
        self.unexplained = None;
        if cfg.encoder == "amf" && cfg.gpu_video.is_none() && !cfg.needs_scaling() && !self.amf_download
            && !error.contains("amfrt64.dll")
        {
            self.amf_download = true;
            return Some("AMF failed with desktop textures. Retrying with NV12 frames in system memory.".into());
        }
        self.failed.push(pair);
        Some(format!("{} {} failed during recording. Trying another encoder or codec.", cfg.encoder, cfg.codec))
    }
}

struct Shared {
    black: Mutex<BlackRecovery>,
    recovery: Mutex<EncoderRecovery>,
    segments: Mutex<Vec<Segment>>,
    status: Mutex<RecorderStatus>,
    epoch: AtomicU32,
    retention_ms: AtomicI64,
    pins: Mutex<Vec<(i64, i64)>>,
    stop: AtomicBool,
    shutting_down: AtomicBool,
    restart: AtomicBool,
    paused: AtomicBool,
    on_status: Mutex<Option<StatusCallback>>,
}

pub struct Recorder {
    shared: Arc<Shared>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

impl Default for Recorder {
    fn default() -> Self {
        Self::new()
    }
}

impl Recorder {
    pub fn new() -> Self {
        Self {
            shared: Arc::new(Shared {
                black: Mutex::new(BlackRecovery::default()),
                recovery: Mutex::new(EncoderRecovery::default()),
                segments: Mutex::new(Vec::new()),
                status: Mutex::new(RecorderStatus::default()),
                epoch: AtomicU32::new(0),
                retention_ms: AtomicI64::new(timeline::required_retention_ms(120, 1000)),
                pins: Mutex::new(Vec::new()),
                stop: AtomicBool::new(false),
                shutting_down: AtomicBool::new(false),
                restart: AtomicBool::new(false),
                paused: AtomicBool::new(false),
                on_status: Mutex::new(None),
            }),
            thread: Mutex::new(None),
        }
    }

    pub fn set_status_callback(&self, cb: StatusCallback) {
        *self.shared.on_status.lock() = Some(cb);
    }

    pub fn status(&self) -> RecorderStatus {
        self.shared.status.lock().clone()
    }

    pub(crate) fn set_monitor(&self, id: &str) {
        self.shared.status.lock().monitor = id.to_owned();
    }

    pub(crate) fn capture_recovery(&self) -> (bool, u32) {
        let black = self.shared.black.lock();
        (black.alternate, black.attempts)
    }

    pub(crate) fn resolve_encoder(&self, caps: &ffmpeg::Capabilities, requested: &str, codec: &str) -> (String, String, Option<String>) {
        self.shared.recovery.lock().resolve(caps, requested, codec)
    }

    pub fn segments(&self) -> Vec<Segment> {
        self.shared.segments.lock().clone()
    }

    /// Test hook: pretend FFmpeg produced these segments.
    #[doc(hidden)]
    pub fn inject_segments(&self, segs: Vec<Segment>) {
        self.shared.segments.lock().extend(segs);
    }

    /// Seconds of buffer to keep, i.e. the longest enabled replay preset.
    pub fn set_retention_for_pre_seconds(&self, max_pre_s: u32) {
        self.shared
            .retention_ms
            .store(timeline::required_retention_ms(max_pre_s, 1000), Ordering::Relaxed);
    }

    /// Wall-clock windows that must not be pruned (clips still collecting / exporting).
    pub fn set_pins(&self, pins: Vec<(i64, i64)>) {
        *self.shared.pins.lock() = pins;
    }

    pub fn is_running(&self) -> bool {
        self.thread.lock().as_ref().map(|t| !t.is_finished()).unwrap_or(false)
    }

    pub fn start(&self, ffmpeg_path: PathBuf, buffer_dir: PathBuf, factory: CfgFactory) {
        self.stop();
        let mut thread = self.thread.lock();
        self.shared.stop.store(false, Ordering::SeqCst);
        if self.shared.shutting_down.load(Ordering::SeqCst) {
            self.shared.stop.store(true, Ordering::SeqCst);
            return;
        }
        self.shared.restart.store(false, Ordering::SeqCst);
        *self.shared.black.lock() = BlackRecovery::default();
        *self.shared.recovery.lock() = EncoderRecovery::default();
        self.shared.paused.store(false, Ordering::SeqCst);
        let shared = self.shared.clone();
        let h = std::thread::Builder::new()
            .name("rewind-recorder".into())
            .spawn(move || supervise(shared, ffmpeg_path, buffer_dir, factory))
            .expect("spawn recorder thread");
        *thread = Some(h);
    }

    /// Signal the supervisor without joining a potentially stalled driver or pipe worker.
    pub(crate) fn begin_shutdown(&self) {
        self.shared.shutting_down.store(true, Ordering::SeqCst);
        self.shared.stop.store(true, Ordering::SeqCst);
    }

    pub(crate) fn stopped(&self) -> bool {
        self.thread.try_lock().is_some_and(|t| t.as_ref().is_none_or(|h| h.is_finished()))
    }

    /// Stop capturing during normal operation and wait for the supervisor to exit.
    pub fn stop(&self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.thread.lock().take() {
            let _ = h.join();
        }
        self.set_status(|s| {
            s.state = RecState::Idle;
            s.message = "Recording is off".into();
        });
    }

    /// Pipeline settings changed (monitor, resolution, audio...). Starts a fresh epoch.
    pub fn restart(&self) {
        self.shared.restart.store(true, Ordering::SeqCst);
    }

    pub fn pause(&self) {
        self.shared.paused.store(true, Ordering::SeqCst);
        self.shared.restart.store(true, Ordering::SeqCst);
    }

    pub fn resume(&self) {
        self.shared.paused.store(false, Ordering::SeqCst);
    }

    pub fn is_paused(&self) -> bool {
        self.shared.paused.load(Ordering::SeqCst)
    }

    fn set_status(&self, f: impl FnOnce(&mut RecorderStatus)) {
        set_status(&self.shared, f);
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if !self.shared.shutting_down.load(Ordering::SeqCst) {
            self.stop();
        }
    }
}

fn set_status(shared: &Shared, f: impl FnOnce(&mut RecorderStatus)) {
    let snap = {
        let mut s = shared.status.lock();
        f(&mut s);
        s.clone()
    };
    if let Some(cb) = shared.on_status.lock().clone() {
        cb(&snap);
    }
}

enum Exit {
    Stopped,
    RestartRequested,
    Died,
    Stalled,
    /// FFmpeg is running happily but the picture is solid black (capture silently broken).
    Black,
}

/// Keep a working alternate path across automatic restarts, but reset on a new configuration.
#[derive(Default)]
struct BlackRecovery {
    alternate: bool,
    attempts: u32,
}

impl BlackRecovery {
    fn switch_path(&mut self) {
        self.attempts += 1;
        self.alternate = !self.alternate;
    }
}

/// Pure-black picture for this long => restart capture. Later attempts wait longer so a game that
/// really is black (or genuinely blocks capture) isn't restarted in a loop.
const BLACK_FIRST_SECS: u64 = 15;
const BLACK_RETRY_SECS: u64 = 45;
/// After this many fruitless restarts, stop restarting and just tell the user.
const BLACK_MAX_STREAK: u32 = 6;
const BLACK_PROBE_EVERY: Duration = Duration::from_secs(3);
/// Brightest pixel (0-255) of a 32x18 average of the frame that still counts as black. The mouse cursor
/// drawn on an otherwise empty capture stays well under this.
const BLACK_LUMA_MAX: u8 = 24;

#[derive(Default)]
struct BlackWindow {
    since: Option<Instant>,
    last: Option<Instant>,
}

impl BlackWindow {
    fn observe(&mut self, sample: Option<bool>, now: Instant, attempts: u32) -> bool {
        if sample != Some(true) {
            self.since = None;
            self.last = None;
            return false;
        }
        if self.last.is_some_and(|prev| now.duration_since(prev) > BLACK_PROBE_EVERY * 2) {
            self.since = None;
        }
        self.last = Some(now);
        let since = *self.since.get_or_insert(now);
        let seconds = if attempts == 0 { BLACK_FIRST_SECS } else { BLACK_RETRY_SECS };
        now.duration_since(since) >= Duration::from_secs(seconds)
    }
}

/// Decode a few tiny frames of a finished segment. `Some(true)` = every one is black; `None` = couldn't tell.
fn segment_is_black(ffmpeg_path: &Path, seg: &Path, stop: &AtomicBool) -> Option<bool> {
    let mut child = ffmpeg::spawn(ffmpeg::command(ffmpeg_path)
        .args(["-hide_banner", "-loglevel", "error", "-an", "-protocol_whitelist", "file,pipe", "-i"])
        .arg(seg)
        .args(["-vf", "fps=3,scale=32:18:flags=area,format=gray", "-frames:v", "3", "-f", "rawvideo", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null()))
        .ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = std::io::Read::read_to_end(&mut out, &mut buf);
        buf
    });
    let t0 = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return None,
            Ok(None) if !stop.load(Ordering::SeqCst) && t0.elapsed() < Duration::from_secs(5) => {
                std::thread::sleep(Duration::from_millis(15))
            }
            _ => {
                let _ = child.kill();
                return None;
            }
        }
    }
    let px = reader.join().ok()?;
    if px.len() < 32 * 18 {
        return None;
    }
    Some(px.iter().all(|&b| b <= BLACK_LUMA_MAX))
}

/// Turn FFmpeg's stderr tail into something a gamer can act on.
pub fn friendly_error(lines: &[String]) -> String {
    let all = lines.join("\n").to_lowercase();
    let rules: [(&str, &str); 9] = [
        ("no space left", "The drive holding the replay buffer is full. Free some space or pick another buffer folder in Settings > Storage."),
        ("access is denied", "Windows denied access to the buffer folder. Pick a different buffer folder in Settings > Storage."),
        ("openencodesession", "The GPU's hardware encoder is busy (too many encoder sessions). Close other recording/streaming apps or choose another encoder."),
        ("nvenc", "The NVIDIA encoder couldn't start. Update your graphics driver, close other recording programs, or choose another encoder in Settings > Recording."),
        ("amf", "The AMD encoder couldn't start. Update your graphics driver or choose another encoder in Settings > Recording."),
        ("qsv", "The Intel encoder couldn't start. Update your graphics driver or choose another encoder in Settings > Recording."),
        ("access_lost", "The screen capture was interrupted (display mode change, secure desktop, or a driver reset). Rewind will keep retrying."),
        ("ddagrab", "Screen capture failed to start. This can happen on a locked screen, with protected content, or while the display is changing. Rewind will keep retrying."),
        ("audio", "An audio device problem interrupted recording. Rewind will keep retrying."),
    ];
    for (needle, msg) in rules {
        if all.contains(needle) {
            return msg.into();
        }
    }
    match lines.last() {
        Some(l) if !l.trim().is_empty() => format!("Capture stopped unexpectedly: {}", l.trim()),
        _ => "Capture stopped unexpectedly. Rewind will keep retrying.".into(),
    }
}

fn parse_list_line(line: &str) -> Option<(String, f64, f64)> {
    let mut it = line.trim().rsplitn(3, ',');
    let end: f64 = it.next()?.trim().parse().ok()?;
    let start: f64 = it.next()?.trim().parse().ok()?;
    let name = it.next()?.trim().trim_matches('"').to_string();
    if name.is_empty() {
        return None;
    }
    Some((name, start, end))
}

fn supervise(shared: Arc<Shared>, ffmpeg_path: PathBuf, buffer_dir: PathBuf, factory: CfgFactory) {
    if let Err(message) = crate::storage::require_local(&buffer_dir) {
        set_status(&shared, |s| {
            s.state = RecState::Error;
            s.message = message;
        });
        return;
    }
    let _ = std::fs::create_dir_all(&buffer_dir);
    clean_buffer_dir(&buffer_dir);

    let mut backoff = Duration::from_secs(1);
    let mut restarts = 0u32;

    while !shared.stop.load(Ordering::SeqCst) {
        if shared.restart.swap(false, Ordering::SeqCst) {
            *shared.black.lock() = BlackRecovery::default();
            *shared.recovery.lock() = EncoderRecovery::default();
        }
        if shared.paused.load(Ordering::SeqCst) {
            set_status(&shared, |s| {
                s.state = RecState::Paused;
                s.message = "Recording is paused".into();
            });
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }
        let epoch = shared.epoch.fetch_add(1, Ordering::SeqCst) + 1;
        set_status(&shared, |s| {
            s.state = if restarts == 0 { RecState::Starting } else { RecState::Recovering };
            s.epoch = epoch;
            if restarts == 0 {
                s.message = "Starting capture...".into();
            }
        });

        let (cfg, guard) = match factory(epoch) {
            Ok(v) => v,
            Err(e) => {
                tracing::error!("cannot build capture pipeline: {e}");
                set_status(&shared, |s| {
                    s.state = RecState::Error;
                    s.message = e.clone();
                });
                if wait_or_stop(&shared, backoff) {
                    break;
                }
                backoff = (backoff * 2).min(Duration::from_secs(10));
                continue;
            }
        };
        if shared.stop.load(Ordering::SeqCst) {
            break;
        }
        let amf_download = shared.recovery.lock().amf_download;
        let args = pipeline::build_capture_args(&cfg, amf_download);
        tracing::info!("starting ffmpeg (epoch {epoch}): {} {}", ffmpeg_path.display(), args.join(" "));

        let mut child = match ffmpeg::spawn(ffmpeg::command(&ffmpeg_path)
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped()))
        {
            Ok(c) => c,
            Err(e) => {
                tracing::error!("could not launch ffmpeg: {e}");
                set_status(&shared, |s| {
                    s.state = RecState::Error;
                    s.message = format!("Could not start FFmpeg: {e}");
                });
                drop(guard);
                if wait_or_stop(&shared, backoff) {
                    break;
                }
                backoff = (backoff * 2).min(Duration::from_secs(10));
                continue;
            }
        };

        let tail: Arc<Mutex<VecDeque<String>>> = Arc::new(Mutex::new(VecDeque::new()));
        if let Some(err) = child.stderr.take() {
            let tail = tail.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    tracing::warn!(target: "ffmpeg", "{line}");
                    let mut t = tail.lock();
                    t.push_back(line);
                    if t.len() > 25 {
                        t.pop_front();
                    }
                }
            });
        }

        set_status(&shared, |s| {
            s.encoder = cfg.encoder.clone();
            s.codec = cfg.codec.clone();
            s.capture_backend = cfg.capture_backend().into();
            s.width = cfg.out_w;
            s.height = cfg.out_h;
            s.fps = cfg.fps;
        });

        let started = Instant::now();
        let exit = run_until_exit(&shared, &mut child, &cfg, &ffmpeg_path);
        let ran_for = started.elapsed();
        if !matches!(exit, Exit::Stopped) {
            let _ = child.kill();
            if !shared.shutting_down.load(Ordering::SeqCst) {
                let _ = child.wait();
            }
        }
        drop(guard);
        std::thread::sleep(Duration::from_millis(50)); // let stderr thread drain

        match exit {
            Exit::Stopped => break,
            Exit::RestartRequested => {
                tracing::info!("pipeline restart requested");
                backoff = Duration::from_secs(1);
                // Intentional restarts are not "recoveries".
            }
            Exit::Black => {
                let mut black = shared.black.lock();
                black.switch_path();
                let n = black.attempts;
                drop(black);
                restarts += 1;
                tracing::warn!("epoch {epoch} solid black after {:?} (attempt {n}); switching capture path", ran_for);
                set_status(&shared, |s| {
                    s.state = RecState::Recovering;
                    s.restarts = restarts;
                    s.message = "The screen was captured as solid black. Trying another capture path...".into();
                });
                backoff = Duration::from_secs(1);
                if wait_or_stop(&shared, backoff) {
                    break;
                }
            }
            Exit::Died | Exit::Stalled => {
                restarts += 1;
                let lines: Vec<String> = tail.lock().iter().cloned().collect();
                let produced_video = shared.segments.lock().last().is_some_and(|s| s.epoch == epoch);
                let fallback = shared.recovery.lock().on_failure(&cfg, &lines, produced_video);
                let why = if let Some(reason) = fallback {
                    backoff = Duration::from_secs(1);
                    reason
                } else if matches!(exit, Exit::Stalled) {
                    "Capture stopped producing video (display change, sleep/wake, or driver reset). Restarting capture...".to_string()
                } else {
                    friendly_error(&lines)
                };
                tracing::error!("capture epoch {epoch} ({}/{}) ended after {:?}, footage={produced_video}: {why}", cfg.encoder, cfg.codec, ran_for);
                set_status(&shared, |s| {
                    s.state = RecState::Recovering;
                    s.restarts = restarts;
                    s.message = why;
                });
                if ran_for > Duration::from_secs(30) {
                    backoff = Duration::from_secs(1);
                }
                if wait_or_stop(&shared, backoff) {
                    break;
                }
                backoff = (backoff * 2).min(Duration::from_secs(10));
            }
        }
    }
    // Pending jobs still need the index and files. The next launch clears any leftovers.
    if shared.shutting_down.load(Ordering::SeqCst) && !shared.pins.lock().is_empty() {
        return;
    }
    clean_buffer_dir(&buffer_dir);
    shared.segments.lock().clear();
}

/// Sleep up to `d`, returning true early if a stop was requested.
fn wait_or_stop(shared: &Shared, d: Duration) -> bool {
    let end = Instant::now() + d;
    while Instant::now() < end {
        if shared.stop.load(Ordering::SeqCst) {
            return true;
        }
        if shared.restart.load(Ordering::SeqCst) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    shared.stop.load(Ordering::SeqCst)
}

/// Ask FFmpeg to flush its last segment. A blocked input may prevent it from reading stdin.
fn finish_capture(child: &mut std::process::Child) {
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(b"q");
    }
    let deadline = Instant::now() + Duration::from_millis(500);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                tracing::warn!("FFmpeg did not stop cleanly, terminating capture");
                let _ = child.kill();
                return;
            }
        }
    }
}

fn run_until_exit(shared: &Arc<Shared>, child: &mut std::process::Child, cfg: &PipelineCfg, ffmpeg_path: &Path) -> Exit {
    let list = cfg.list_path();
    let mut consumed_lines = 0usize;
    let started = Instant::now();
    let mut last_seg = Instant::now();
    let mut got_any = false;
    let mut last_prune = Instant::now();
    let mut last_probe = Instant::now();
    let mut probed: Option<PathBuf> = None;
    let mut window = BlackWindow::default();

    loop {
        if shared.stop.load(Ordering::SeqCst) {
            finish_capture(child);
            ingest(shared, cfg, &list, &mut consumed_lines, &mut got_any, &mut last_seg);
            return Exit::Stopped;
        }
        if shared.restart.load(Ordering::SeqCst) {
            return Exit::RestartRequested;
        }
        match child.try_wait() {
            Ok(Some(st)) => {
                // Pick up any final entries first.
                ingest(shared, cfg, &list, &mut consumed_lines, &mut got_any, &mut last_seg);
                tracing::warn!("ffmpeg exited: {st}");
                return Exit::Died;
            }
            Ok(None) => {}
            Err(e) => {
                tracing::warn!("wait error: {e}");
                return Exit::Died;
            }
        }
        ingest(shared, cfg, &list, &mut consumed_lines, &mut got_any, &mut last_seg);

        let first_timeout = Duration::from_secs(15);
        if (!got_any && started.elapsed() > first_timeout) || (got_any && last_seg.elapsed() > Duration::from_secs(6)) {
            return Exit::Stalled;
        }
        if last_probe.elapsed() >= BLACK_PROBE_EVERY {
            last_probe = Instant::now();
            let newest = shared.segments.lock().iter().rev().find(|s| s.epoch == cfg.epoch).map(|s| s.file.clone());
            if let Some(f) = newest.filter(|f| probed.as_ref() != Some(f)) {
                let sample = segment_is_black(ffmpeg_path, &f, &shared.stop);
                #[cfg(debug_assertions)]
                let sample = if std::env::var_os("REWIND_FAKE_BLACK").is_some() {
                    Some(!shared.black.lock().alternate)
                } else {
                    sample
                };
                let mut black = shared.black.lock();
                let elapsed = window.observe(sample, Instant::now(), black.attempts);
                let can_retry = black.attempts < BLACK_MAX_STREAK && !cfg.gpu_video.as_ref().is_some_and(|g| g.tone_mapped);
                if sample == Some(false) && black.attempts > 0 {
                    black.attempts = 0;
                    tracing::info!("epoch {} picture returned after black-frame recovery", cfg.epoch);
                }
                drop(black);
                if sample.is_none() && !shared.stop.load(Ordering::SeqCst) {
                    tracing::warn!("epoch {} could not check segment for black frames", cfg.epoch);
                }
                if elapsed {
                    if can_retry {
                        return Exit::Black;
                    }
                    set_status(shared, |s| {
                        s.message = "The screen is being captured as solid black. Check the selected monitor and try borderless mode.".into();
                    });
                    window = BlackWindow::default();
                }
                probed = Some(f);
            }
        }
        if last_prune.elapsed() > Duration::from_secs(2) {
            prune(shared);
            last_prune = Instant::now();
            let secs = timeline::contiguous_tail_ms(&shared.segments.lock()) as f64 / 1000.0;
            set_status(shared, |s| s.buffered_seconds = secs);
        }
        std::thread::sleep(Duration::from_millis(120));
    }
}

fn ingest(
    shared: &Arc<Shared>,
    cfg: &PipelineCfg,
    list: &Path,
    consumed: &mut usize,
    got_any: &mut bool,
    last_seg: &mut Instant,
) {
    let Ok(text) = std::fs::read_to_string(list) else { return };
    // Only fully terminated lines.
    let complete = match text.rfind('\n') {
        Some(i) => &text[..=i],
        None => return,
    };
    let lines: Vec<&str> = complete.lines().collect();
    if lines.len() <= *consumed {
        return;
    }
    let mut added = Vec::new();
    for line in &lines[*consumed..] {
        let Some((name, start_s, end_s)) = parse_list_line(line) else { continue };
        let path = if Path::new(&name).is_absolute() { PathBuf::from(&name) } else { cfg.seg_dir.join(&name) };
        // FFmpeg reports the very first segment's start as 0; every other time is the absolute wall
        // clock (seconds since 1970) because the streams are stamped with it. A segment without a
        // trustworthy start can't be placed on the timeline, so it is discarded.
        if start_s < 1.0e9 || end_s < 1.0e9 {
            let _ = std::fs::remove_file(&path);
            continue;
        }
        added.push(Segment {
            file: path,
            start_ms: (start_s * 1000.0).round() as i64,
            dur_ms: ((end_s - start_s) * 1000.0).round() as i64,
            epoch: cfg.epoch,
        });
    }
    *consumed = lines.len();
    if !added.is_empty() {
        shared.recovery.lock().unexplained = None;
        *got_any = true;
        *last_seg = Instant::now();
        shared.segments.lock().extend(added);
        let first = !matches!(shared.status.lock().state, RecState::Recording);
        if first {
            set_status(shared, |s| {
                s.state = RecState::Recording;
                s.message = "Recording".into();
            });
        }
    }
}

fn prune(shared: &Arc<Shared>) {
    let keep = shared.retention_ms.load(Ordering::Relaxed);
    let pins = shared.pins.lock().clone();
    let snapshot = shared.segments.lock().clone();
    let doomed = timeline::prunable(&snapshot, now_ms(), keep, &pins);
    if doomed.is_empty() {
        return;
    }
    for s in &doomed {
        if let Err(e) = std::fs::remove_file(&s.file) {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!("could not delete old segment {}: {e}", s.file.display());
            }
        }
    }
    let gone: std::collections::HashSet<_> = doomed.iter().map(|s| s.file.clone()).collect();
    shared.segments.lock().retain(|s| !gone.contains(&s.file));
}

/// Match the numeric epoch and segment counter emitted by PipelineCfg.
fn buffer_file(name: &str) -> bool {
    if let Some(epoch) = name.strip_prefix("list_").and_then(|s| s.strip_suffix(".csv")) {
        return epoch.parse::<u32>().is_ok();
    }
    let Some((epoch, number)) = name.strip_prefix("seg_").and_then(|s| s.strip_suffix(".ts")).and_then(|s| s.split_once('_')) else {
        return false;
    };
    epoch.parse::<u32>().is_ok() && number.len() >= 6 && number.bytes().all(|b| b.is_ascii_digit())
}

/// Remove leftovers of previous runs without treating unrelated TS or CSV files as cache.
pub fn clean_buffer_dir(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().to_lowercase();
        if buffer_file(&n) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hardware_caps(ids: &[&str]) -> ffmpeg::Capabilities {
        ffmpeg::Capabilities {
            encoders: ids.iter().map(|id| ffmpeg::EncoderInfo {
                id: id.to_string(), label: id.to_string(), h264: true, hevc: true,
            }).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn amf_failure_retries_download_then_h264_then_cpu() {
        let caps = hardware_caps(&["amf"]);
        let mut recovery = EncoderRecovery::default();
        let mut cfg = pipeline::tests::cfg();
        cfg.encoder = "amf".into();
        cfg.codec = "hevc".into();
        let error = ["[hevc_amf] Error while opening encoder".into()];
        assert!(recovery.on_failure(&cfg, &error, false).is_some());
        assert!(recovery.amf_download);
        assert_eq!(recovery.resolve(&caps, "auto", "hevc").1, "hevc");
        recovery.on_failure(&cfg, &error, false);
        let (encoder, codec, _) = recovery.resolve(&caps, "auto", "hevc");
        assert_eq!((encoder.as_str(), codec.as_str()), ("amf", "h264"));
        cfg.codec = codec;
        recovery.on_failure(&cfg, &error, false);
        let (encoder, codec, note) = recovery.resolve(&caps, "auto", "hevc");
        assert_eq!((encoder.as_str(), codec.as_str()), ("cpu", "h264"));
        assert!(note.unwrap().contains("CPU"));
        assert!(caps.encoders[0].hevc);
    }

    #[test]
    fn amf_missing_runtime_uses_next_gpu_and_respects_cpu_choice() {
        let caps = hardware_caps(&["nvenc", "amf", "cpu"]);
        let mut recovery = EncoderRecovery::default();
        let mut cfg = pipeline::tests::cfg();
        cfg.encoder = "amf".into();
        recovery.on_failure(&cfg, &["DLL amfrt64.dll failed to open".into()], false);
        assert!(!recovery.amf_download);
        assert_eq!(recovery.resolve(&caps, "amf", "h264").0, "nvenc");
        assert_eq!(recovery.resolve(&caps, "cpu", "h264").0, "cpu");
    }

    #[test]
    fn repeated_startup_failures_fall_back_but_storage_errors_do_not() {
        let cfg = pipeline::tests::cfg();
        let mut recovery = EncoderRecovery::default();
        for _ in 0..2 {
            assert!(recovery.on_failure(&cfg, &["No space left on device".into()], false).is_none());
        }
        assert!(recovery.on_failure(&cfg, &[], false).is_none());
        assert!(recovery.on_failure(&cfg, &[], true).is_none());
        assert!(recovery.on_failure(&cfg, &[], false).is_none());
        assert!(recovery.on_failure(&cfg, &[], false).is_some());
        assert_eq!(recovery.resolve(&hardware_caps(&["nvenc", "amf"]), "auto", "h264").0, "amf");
    }

    #[test]
    fn shutdown_stops_capture_and_prevents_restart() {
        let rec = Recorder::new();
        let dir = tempfile::tempdir().unwrap();
        rec.begin_shutdown();
        rec.start("unused.exe".into(), dir.path().to_path_buf(), Arc::new(|_| panic!("started during shutdown")));
        assert!(rec.stopped());
        assert!(rec.shared.stop.load(Ordering::SeqCst));
    }

    #[test]
    fn parses_segment_list_lines() {
        let (n, s, e) = parse_list_line("seg_1_000003.ts,3.000000,4.000000").unwrap();
        assert_eq!(n, "seg_1_000003.ts");
        assert_eq!((s, e), (3.0, 4.0));
        let (n, _, _) = parse_list_line("\"C:\\buf\\seg_1_000004.ts\",4.0,5.0").unwrap();
        assert_eq!(n, "C:\\buf\\seg_1_000004.ts");
        assert!(parse_list_line("garbage").is_none());
        assert!(parse_list_line("").is_none());
    }

    #[test]
    fn friendly_errors_cover_common_failures() {
        let l = |s: &str| vec![s.to_string()];
        assert!(friendly_error(&l("Error writing: No space left on device")).contains("full"));
        assert!(friendly_error(&l("[h264_nvenc] OpenEncodeSessionEx failed")).contains("busy"));
        assert!(friendly_error(&l("something weird")).contains("something weird"));
        assert!(friendly_error(&[]).contains("retrying"));
    }

    #[test]
    fn black_recovery_switches_once_then_keeps_working_backend() {
        let mut recovery = BlackRecovery::default();
        let mut window = BlackWindow::default();
        let start = Instant::now();
        for sec in [0, 3, 6, 9, 12] {
            assert!(!window.observe(Some(true), start + Duration::from_secs(sec), recovery.attempts));
        }
        assert!(window.observe(Some(true), start + Duration::from_secs(15), recovery.attempts));
        recovery.switch_path();
        assert!(recovery.alternate);
        assert_eq!(recovery.attempts, 1);
        assert!(!window.observe(Some(false), start + Duration::from_secs(18), recovery.attempts));
        recovery.attempts = 0;
        assert!(recovery.alternate);
    }

    #[test]
    fn black_recovery_requires_continuous_decodable_samples() {
        let mut window = BlackWindow::default();
        let start = Instant::now();
        for sec in [0, 3, 6, 9, 12] {
            assert!(!window.observe(Some(true), start + Duration::from_secs(sec), 0));
        }
        assert!(!window.observe(None, start + Duration::from_secs(15), 0));
        for sec in [18, 21, 24, 27, 30, 42] {
            assert!(!window.observe(Some(true), start + Duration::from_secs(sec), 0));
        }
        for sec in (45..87).step_by(3) {
            assert!(!window.observe(Some(true), start + Duration::from_secs(sec), 1));
        }
        assert!(window.observe(Some(true), start + Duration::from_secs(87), 1));
    }

    #[test]
    fn black_detector_tells_black_from_picture() {
        let Some(ff) = ffmpeg::locate("ffmpeg") else { return };
        let d = tempfile::tempdir().unwrap();
        let make = |name: &str, src: &str| {
            let p = d.path().join(name);
            let ok = ffmpeg::command(&ff)
                .args(["-v", "error", "-y", "-f", "lavfi", "-i", src, "-t", "1", "-c:v", "libx264", "-f", "mpegts"])
                .arg(&p)
                .status()
                .unwrap()
                .success();
            assert!(ok);
            p
        };
        assert_eq!(segment_is_black(&ff, &make("b.ts", "color=c=black:s=640x360:r=30"), &AtomicBool::new(false)), Some(true));
        assert_eq!(segment_is_black(&ff, &make("v.ts", "testsrc2=s=640x360:r=30"), &AtomicBool::new(false)), Some(false));
        // A dim but real picture (dark game scene) must not count as black.
        assert_eq!(segment_is_black(&ff, &make("d.ts", "color=c=0x303030:s=640x360:r=30"), &AtomicBool::new(false)), Some(false));
        assert_eq!(segment_is_black(&ff, &d.path().join("missing.ts"), &AtomicBool::new(false)), None);
    }

    #[test]
    fn clean_buffer_only_removes_own_files() {
        let d = tempfile::tempdir().unwrap();
        for f in ["seg_1_000001.ts", "list_1.csv", "keep.txt", "movie.ts", "seg_game.ts", "list_notes.csv", "seg_1_1.ts"] {
            std::fs::write(d.path().join(f), b"x").unwrap();
        }
        clean_buffer_dir(d.path());
        assert!(!d.path().join("seg_1_000001.ts").exists());
        assert!(!d.path().join("list_1.csv").exists());
        assert!(d.path().join("keep.txt").exists());
        assert!(d.path().join("movie.ts").exists());
        assert!(d.path().join("seg_game.ts").exists());
        assert!(d.path().join("list_notes.csv").exists());
        assert!(d.path().join("seg_1_1.ts").exists());
    }
}


