//! Clip requests: pre-roll from the rolling buffer + optional post-hotkey footage, exported
//! as ONE continuous file without re-encoding.

use crate::ffmpeg;
use crate::naming;
use crate::recorder::{now_ms, Recorder};
use crate::timeline::{self, Selection};
use chrono::{Local, TimeZone};
use parking_lot::Mutex;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Extra time we wait for the final segment after the nominal end before exporting what we have.
const END_GRACE_MS: i64 = 4_000;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "kind")]
pub enum ClipState {
    /// Waiting for post-hotkey footage. `remaining_ms` is for the UI countdown.
    Collecting { remaining_ms: i64 },
    Exporting,
    Done { path: String },
    Failed { message: String },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipJob {
    pub id: u64,
    pub hotkey_id: String,
    pub label: String,
    pub game: String,
    pub press_ms: i64,
    pub pre_seconds: u32,
    pub post_seconds: u32,
    pub state: ClipState,
    /// Human-readable caveat, e.g. "Only 40 s were available".
    pub note: Option<String>,
}

impl ClipJob {
    pub fn window(&self) -> (i64, i64) {
        timeline::clip_window(self.press_ms, self.pre_seconds, self.post_seconds)
    }
}

#[derive(Debug, Clone)]
pub struct ExportOptions {
    pub save_dir: PathBuf,
    /// "mp4" | "mkv"
    pub container: String,
    pub ffmpeg: PathBuf,
}

pub type ClipCallback = Arc<dyn Fn(&ClipJob) + Send + Sync>;

pub struct ClipManager {
    closing: AtomicBool,
    jobs: Arc<Mutex<Vec<ClipJob>>>,
    next_id: Mutex<u64>,
    recorder: Arc<Recorder>,
    on_change: ClipCallback,
}

impl ClipManager {
    pub fn new(recorder: Arc<Recorder>, on_change: ClipCallback) -> Arc<Self> {
        Arc::new(Self {
            closing: AtomicBool::new(false),
            jobs: Arc::new(Mutex::new(Vec::new())),
            next_id: Mutex::new(1),
            recorder,
            on_change,
        })
    }

    pub(crate) fn begin_shutdown(&self) {
        self.closing.store(true, Ordering::SeqCst);
    }

    pub(crate) fn has_pending(&self) -> bool {
        self.jobs.lock().iter().any(|j| matches!(j.state, ClipState::Collecting { .. } | ClipState::Exporting))
    }

    pub fn jobs(&self) -> Vec<ClipJob> {
        let now = now_ms();
        self.jobs
            .lock()
            .iter()
            .cloned()
            .map(|mut j| {
                if let ClipState::Collecting { .. } = j.state {
                    j.state = ClipState::Collecting { remaining_ms: (j.window().1 - now).max(0) };
                }
                j
            })
            .collect()
    }

    /// Windows that the recorder must keep on disk.
    pub fn pins(&self) -> Vec<(i64, i64)> {
        self.jobs
            .lock()
            .iter()
            .filter(|j| matches!(j.state, ClipState::Collecting { .. } | ClipState::Exporting))
            .map(|j| {
                let (a, b) = j.window();
                (a - 2000, b + 2000)
            })
            .collect()
    }

    fn publish_pins(&self) {
        self.recorder.set_pins(self.pins());
    }

    /// Register a hotkey press. Returns the job id. The press time is captured *now*; the
    /// export happens later (immediately if `post_seconds == 0`).
    pub fn request(
        self: &Arc<Self>,
        hotkey_id: &str,
        label: &str,
        pre_seconds: u32,
        post_seconds: u32,
        game: String,
        opts: ExportOptions,
    ) -> u64 {
        let press_ms = now_ms();
        let id = {
            let mut n = self.next_id.lock();
            let id = *n;
            *n += 1;
            id
        };
        let job = ClipJob {
            id,
            hotkey_id: hotkey_id.into(),
            label: label.into(),
            game,
            press_ms,
            pre_seconds,
            post_seconds,
            state: ClipState::Collecting { remaining_ms: post_seconds as i64 * 1000 },
            note: None,
        };
        {
            let mut v = self.jobs.lock();
            if self.closing.load(Ordering::SeqCst) {
                return 0;
            }
            v.push(job.clone());
            // Keep the list bounded: drop old finished entries.
            let finished: Vec<usize> = v
                .iter()
                .enumerate()
                .filter(|(_, j)| matches!(j.state, ClipState::Done { .. } | ClipState::Failed { .. }))
                .map(|(i, _)| i)
                .collect();
            if finished.len() > 30 {
                for i in finished.iter().take(finished.len() - 30).rev() {
                    v.remove(*i);
                }
            }
        }
        self.publish_pins();
        (self.on_change)(&job);

        let me = self.clone();
        if let Err(e) = std::thread::Builder::new()
            .name(format!("rewind-clip-{id}"))
            .spawn(move || me.run_job(id, opts))
        {
            self.update(id, |j| j.state = ClipState::Failed { message: e.to_string() });
        }
        id
    }

    fn update(&self, id: u64, f: impl FnOnce(&mut ClipJob)) {
        let snap = {
            let mut v = self.jobs.lock();
            let Some(j) = v.iter_mut().find(|j| j.id == id) else { return };
            f(j);
            j.clone()
        };
        self.publish_pins();
        (self.on_change)(&snap);
    }

    fn run_job(self: Arc<Self>, id: u64, opts: ExportOptions) {
        let Some(job) = self.jobs.lock().iter().find(|j| j.id == id).cloned() else { return };
        let (start_ms, end_ms) = job.window();

        // 1. Wait until the buffer contains footage up to the end of the window.
        loop {
            if self.closing.load(Ordering::SeqCst) && self.recorder.stopped() {
                // Include the final flushed segment, then shorten any remaining post-roll.
                break;
            }
            let segs = self.recorder.segments();
            if timeline::covers_end(&segs, end_ms) {
                break;
            }
            if now_ms() > end_ms + END_GRACE_MS + 1_000 && !self.recorder.is_running() {
                break;
            }
            // Capture is still dead well after the window closed: export what exists.
            if now_ms() > end_ms + END_GRACE_MS + 10_000 {
                break;
            }
            if now_ms() > end_ms + END_GRACE_MS && segs.last().map(|s| s.end_ms() >= end_ms - 1500).unwrap_or(false) {
                break;
            }
            let remaining = (end_ms - now_ms()).max(0);
            self.update(id, |j| j.state = ClipState::Collecting { remaining_ms: remaining });
            std::thread::sleep(Duration::from_millis(if remaining > 0 { 250 } else { 150 }));
        }

        // 2. Select segments.
        self.update(id, |j| j.state = ClipState::Exporting);
        let segs = self.recorder.segments();
        let Some(sel) = timeline::select_segments(&segs, start_ms, end_ms, job.press_ms) else {
            self.update(id, |j| {
                j.state = ClipState::Failed {
                    message: "There was no recorded footage for that moment. Make sure recording is on (see the status in the tray), then try again.".into(),
                }
            });
            return;
        };

        // 3. Export (no re-encode).
        let when = Local.timestamp_millis_opt(job.press_ms).single().unwrap_or_else(Local::now);
        let game_dir = opts.save_dir.join(naming::sanitize_component(&job.game));
        if let Err(message) = check_destination(&game_dir, 0) {
            self.update(id, |j| j.state = ClipState::Failed { message });
            return;
        }
        let target = match naming::reserve_clip_path(&opts.save_dir, &job.game, when, &opts.container) {
            Ok(p) => p,
            Err(e) => {
                self.update(id, |j| j.state = ClipState::Failed { message: format!("Can't create the clip file in {}: {e}", game_dir.display()) });
                return;
            }
        };
        match export(&opts.ffmpeg, &sel, &target, &opts.container) {
            Ok(()) => {
                let note = shortfall_note(&sel);
                tracing::info!("clip saved: {} ({} ms)", target.display(), sel.duration_ms);
                self.update(id, |j| {
                    j.note = note;
                    j.state = ClipState::Done { path: target.to_string_lossy().into() };
                });
            }
            Err(e) => {
                tracing::error!("clip export failed: {e}");
                self.update(id, |j| j.state = ClipState::Failed { message: e });
            }
        }
    }
}

fn shortfall_note(sel: &Selection) -> Option<String> {
    let mut parts = Vec::new();
    if sel.short_at_start_ms > 1500 {
        parts.push(format!(
            "Only {} s of footage was available (the buffer hadn't filled yet, or capture restarted).",
            sel.duration_ms / 1000
        ));
    }
    if sel.short_at_end_ms > 1500 {
        parts.push(format!("The last {} s after your key press could not be captured.", sel.short_at_end_ms / 1000));
    }
    if parts.is_empty() { None } else { Some(parts.join(" ")) }
}

fn concat_escape(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/").replace('\'', "'\\''")
}

/// Check that `dir` (or the nearest existing parent) is on a connected, writable drive and has room.
pub fn check_destination(dir: &Path, needed_bytes: u64) -> Result<(), String> {
    crate::storage::require_local(dir)?;
    // Drive root must exist (external drive unplugged => root missing).
    if let Some(root) = dir.ancestors().last() {
        if !root.as_os_str().is_empty() && !root.exists() {
            return Err(format!(
                "The save drive {} isn't connected. Reconnect it or choose another folder in Settings > Storage. Rewind will not save elsewhere without asking.",
                root.display()
            ));
        }
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("Can't create the save folder {}: {e}", dir.display()))?;
    if let Some(free) = crate::storage::free_bytes(dir) {
        if free < needed_bytes {
            return Err(format!(
                "Not enough free space on the save drive ({} free, about {} needed).",
                crate::storage::human(free),
                crate::storage::human(needed_bytes)
            ));
        }
    }
    Ok(())
}

/// Stream-copy the selected segments into `target` via a `.part` file, then rename.
pub fn export(ffmpeg_path: &Path, sel: &Selection, target: &Path, container: &str) -> Result<(), String> {
    let dir = target.parent().ok_or("Bad output path")?;
    let est: u64 = sel.segments.iter().filter_map(|s| std::fs::metadata(&s.file).ok()).map(|m| m.len()).sum();
    check_destination(dir, est + est / 5 + 32 * 1024 * 1024)?;

    // Segments might have been pruned by a bug or antivirus; fail loudly instead of making a short clip.
    for s in &sel.segments {
        if !s.file.exists() {
            return Err(format!("Part of the replay buffer ({}) is missing from disk.", s.file.display()));
        }
    }

    let part = PathBuf::from(format!("{}.part", target.display()));
    let list = part.with_extension("txt");
    let body: String = sel.segments.iter().map(|s| format!("file '{}'\n", concat_escape(&s.file))).collect();
    std::fs::write(&list, body).map_err(|e| format!("Couldn't write the temporary clip list: {e}"))?;

    let fmt = if container == "mkv" { "matroska" } else { "mp4" };
    let mut args: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y", "-f", "concat", "-safe", "0", "-protocol_whitelist", "file,pipe", "-i"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    args.push(list.to_string_lossy().into());
    for a in ["-map", "0", "-c", "copy", "-avoid_negative_ts", "make_zero"] {
        args.push(a.into());
    }
    if container != "mkv" {
        args.extend(["-movflags", "+faststart+write_colr"].iter().map(|s| s.to_string()));
    }
    args.extend(["-f", fmt].iter().map(|s| s.to_string()));
    args.push(part.to_string_lossy().into());

    let result = ffmpeg::output(ffmpeg::command(ffmpeg_path).args(&args));
    let _ = std::fs::remove_file(&list);
    let out = result.map_err(|e| {
        let _ = std::fs::remove_file(&part);
        format!("Couldn't start FFmpeg to save the clip: {e}")
    })?;

    let size = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if !out.status.success() || size == 0 {
        let _ = std::fs::remove_file(&part);
        let err = String::from_utf8_lossy(&out.stderr);
        let tail: Vec<&str> = err.lines().rev().take(3).collect();
        let lower = err.to_lowercase();
        let reason = if lower.contains("no space left") {
            "The save drive ran out of space.".to_string()
        } else if lower.contains("permission denied") || lower.contains("access is denied") {
            "Windows denied permission to write in the save folder.".to_string()
        } else {
            format!("FFmpeg couldn't build the clip: {}", tail.into_iter().rev().collect::<Vec<_>>().join(" | "))
        };
        return Err(reason);
    }
    std::fs::rename(&part, target).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        format!("Couldn't finalize the clip file: {e}")
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::Segment;

    fn sel(short_start: i64, short_end: i64) -> Selection {
        Selection {
            segments: vec![Segment { file: "a.ts".into(), start_ms: 0, dur_ms: 1000, epoch: 1 }],
            trim_start_ms: 0,
            duration_ms: 40_000,
            short_at_start_ms: short_start,
            short_at_end_ms: short_end,
        }
    }

    #[test]
    fn shutdown_shortens_post_roll_and_cleans_failed_export() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("buffer.ts");
        std::fs::write(&file, b"segment").unwrap();
        let recorder = Arc::new(Recorder::new());
        recorder.inject_segments(vec![Segment { file, start_ms: now_ms() - 1000, dur_ms: 1000, epoch: 1 }]);
        let manager = ClipManager::new(recorder.clone(), Arc::new(|_| {}));
        let opts = ExportOptions {
            save_dir: dir.path().to_owned(),
            container: "mp4".into(),
            ffmpeg: dir.path().join("missing.exe"),
        };
        let existing = dir.path().join("Game").join("saved.mp4");
        std::fs::create_dir_all(existing.parent().unwrap()).unwrap();
        std::fs::write(&existing, b"saved").unwrap();
        manager.request("a", "A", 5, 30, "Game".into(), opts.clone());
        manager.begin_shutdown();
        recorder.begin_shutdown();
        assert_eq!(manager.request("b", "B", 5, 0, "Game".into(), opts), 0);
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while manager.has_pending() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let jobs = manager.jobs();
        assert!(matches!(&jobs[0].state, ClipState::Failed { message } if message.contains("start FFmpeg")));
        assert_eq!(std::fs::read(&existing).unwrap(), b"saved");
        assert_eq!(std::fs::read_dir(existing.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn notes_only_for_meaningful_shortfalls() {
        assert!(shortfall_note(&sel(0, 0)).is_none());
        assert!(shortfall_note(&sel(900, 900)).is_none());
        assert!(shortfall_note(&sel(20_000, 0)).unwrap().contains("Only 40 s"));
        assert!(shortfall_note(&sel(0, 5_000)).unwrap().contains("last 5 s"));
    }

    #[test]
    fn concat_paths_are_escaped() {
        assert_eq!(concat_escape(Path::new("C:\\buf\\it's.ts")), "C:/buf/it'\\''s.ts");
    }

    #[test]
    fn missing_drive_is_reported_not_redirected() {
        // Z: is very unlikely to exist on the test machine; if it does, skip.
        let p = Path::new("Q:\\definitely\\not\\here");
        if !Path::new("Q:\\").exists() {
            let e = check_destination(p, 1).unwrap_err();
            assert!(e.contains("isn't connected"));
            assert!(e.contains("will not save elsewhere"));
        }
    }
}
