//! Integration tests for the clip pipeline and recorder supervision. They use the real FFmpeg on
//! synthetic 1-second segments, so no screen or GPU is needed. (Skipped when FFmpeg is missing.)

use parking_lot::Mutex;
use rewind_lib::clips::{ClipJob, ClipManager, ClipState, ExportOptions};
use rewind_lib::ffmpeg;
use rewind_lib::pipeline::PipelineCfg;
use rewind_lib::recorder::{now_ms, CfgFactory, RecState, Recorder, RunGuard};
use rewind_lib::timeline::Segment;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Rig {
    ff: PathBuf,
    dir: tempfile::TempDir,
    seed: PathBuf,
}

fn rig() -> Option<Rig> {
    let ff = ffmpeg::locate("ffmpeg")?;
    let dir = tempfile::tempdir().unwrap();
    let seed = dir.path().join("seed.ts");
    let ok = ffmpeg::command(&ff)
        .args([
            "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=size=320x180:rate=30:duration=1", "-f", "lavfi", "-i", "sine=duration=1", "-c:v",
            "libx264", "-preset", "ultrafast", "-g", "30", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest", "-f", "mpegts",
        ])
        .arg(&seed)
        .status()
        .ok()?
        .success();
    ok.then_some(Rig { ff, dir, seed })
}

impl Rig {
    fn segment(&self, name: &str, start_ms: i64, epoch: u32) -> Segment {
        let f = self.dir.path().join(format!("{name}.ts"));
        std::fs::copy(&self.seed, &f).unwrap();
        Segment { file: f, start_ms, dur_ms: 1000, epoch }
    }
    fn opts(&self, container: &str) -> ExportOptions {
        ExportOptions { save_dir: self.dir.path().join("clips"), container: container.into(), ffmpeg: self.ff.clone() }
    }
}

fn duration_of(p: &Path) -> f64 {
    let probe = ffmpeg::locate("ffprobe").unwrap();
    let o = ffmpeg::command(&probe).args(["-v", "error", "-show_entries", "format=duration", "-of", "default=nw=1:nk=1"]).arg(p).output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().parse().unwrap_or(0.0)
}

fn video_streams(p: &Path) -> usize {
    let probe = ffmpeg::locate("ffprobe").unwrap();
    let o = ffmpeg::command(&probe).args(["-v", "error", "-select_streams", "v", "-show_entries", "stream=index", "-of", "csv=p=0"]).arg(p).output().unwrap();
    String::from_utf8_lossy(&o.stdout).lines().filter(|l| !l.trim().is_empty()).count()
}

fn wait_done(jobs: &Arc<Mutex<Vec<ClipJob>>>, id: u64, secs: u64) -> ClipJob {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(secs) {
        if let Some(j) = jobs.lock().iter().rev().find(|j| j.id == id) {
            if matches!(j.state, ClipState::Done { .. } | ClipState::Failed { .. }) {
                return j.clone();
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("clip {id} did not finish in {secs}s");
}

fn manager(rec: &Arc<Recorder>) -> (Arc<ClipManager>, Arc<Mutex<Vec<ClipJob>>>) {
    let jobs: Arc<Mutex<Vec<ClipJob>>> = Arc::new(Mutex::new(Vec::new()));
    let j2 = jobs.clone();
    let cm = ClipManager::new(
        rec.clone(),
        Arc::new(move |j| {
            let mut v = j2.lock();
            match v.iter_mut().find(|x| x.id == j.id) {
                Some(x) => *x = j.clone(),
                None => v.push(j.clone()),
            }
        }),
    );
    (cm, jobs)
}

#[test]
fn pre_roll_clip_has_the_requested_length() {
    let Some(r) = rig() else {
        eprintln!("ffmpeg missing: skipped");
        return;
    };
    let rec = Arc::new(Recorder::new());
    let now = now_ms();
    rec.inject_segments((0..30).map(|i| r.segment(&format!("a{i}"), now - 30_000 + i * 1000, 1)).collect());
    let (cm, jobs) = manager(&rec);
    let id = cm.request("k", "Last 10 s", 10, 0, "Test Game".into(), r.opts("mp4"));
    let j = wait_done(&jobs, id, 30);
    let ClipState::Done { path } = &j.state else { panic!("{:?}", j.state) };
    assert!(path.contains("Test Game"), "file goes in the game's folder: {path}");
    assert!(path.ends_with(".mp4"));
    let d = duration_of(Path::new(path));
    assert!((10.0..=11.3).contains(&d), "expected ~10s (+<1s head), got {d}");
    assert_eq!(video_streams(Path::new(path)), 1);
    let leftovers: Vec<_> = std::fs::read_dir(Path::new(path).parent().unwrap())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains(".part"))
        .collect();
    assert!(leftovers.is_empty(), "no half-written leftovers");
}

#[test]
fn post_hotkey_footage_is_joined_into_one_continuous_clip() {
    let Some(r) = rig() else { return };
    let rec = Arc::new(Recorder::new());
    let now = now_ms();
    // 20 s of history ending exactly now...
    rec.inject_segments((0..20).map(|i| r.segment(&format!("h{i}"), now - 20_000 + i * 1000, 1)).collect());
    let (cm, jobs) = manager(&rec);
    let id = cm.request("k", "Last 5 s + 3 s", 5, 3, "Desktop".into(), r.opts("mp4"));
    // ...then "recording" continues: one new segment per second, like the real recorder.
    let rec2 = rec.clone();
    let seed = r.seed.clone();
    let dir = r.dir.path().to_path_buf();
    let feeder = std::thread::spawn(move || {
        for i in 0..8 {
            std::thread::sleep(Duration::from_millis(1000));
            let f = dir.join(format!("live{i}.ts"));
            std::fs::copy(&seed, &f).unwrap();
            rec2.inject_segments(vec![Segment { file: f, start_ms: now + i * 1000, dur_ms: 1000, epoch: 1 }]);
        }
    });
    std::thread::sleep(Duration::from_millis(500));
    assert!(matches!(cm.jobs()[0].state, ClipState::Collecting { .. }), "{:?}", cm.jobs()[0].state);
    assert!(!cm.pins().is_empty(), "the window must be pinned so pruning can't eat it");
    let j = wait_done(&jobs, id, 40);
    feeder.join().unwrap();
    let ClipState::Done { path } = &j.state else { panic!("{:?}", j.state) };
    let d = duration_of(Path::new(path));
    assert!((8.0..=9.4).contains(&d), "5 s before + 3 s after = ~8 s (+<1 s head), got {d}");
    assert_eq!(video_streams(Path::new(path)), 1, "one continuous video stream, not two files glued");
    assert!(cm.pins().is_empty(), "pins released once finished");
}

#[test]
fn overlapping_requests_each_get_their_own_correct_clip() {
    let Some(r) = rig() else { return };
    let rec = Arc::new(Recorder::new());
    let now = now_ms();
    rec.inject_segments((0..40).map(|i| r.segment(&format!("o{i}"), now - 40_000 + i * 1000, 1)).collect());
    let (cm, jobs) = manager(&rec);
    let a = cm.request("a", "A", 20, 0, "Game A".into(), r.opts("mp4"));
    let b = cm.request("b", "B", 8, 0, "Game B".into(), r.opts("mkv"));
    let c = cm.request("c", "C", 8, 0, "Game A".into(), r.opts("mp4")); // same game, same second as A
    let (ja, jb, jc) = (wait_done(&jobs, a, 40), wait_done(&jobs, b, 40), wait_done(&jobs, c, 40));
    let paths: Vec<String> = [&ja, &jb, &jc]
        .iter()
        .map(|j| match &j.state {
            ClipState::Done { path } => path.clone(),
            s => panic!("{s:?}"),
        })
        .collect();
    assert!((20.0..=21.3).contains(&duration_of(Path::new(&paths[0]))));
    assert!((8.0..=9.3).contains(&duration_of(Path::new(&paths[1]))));
    assert!(paths[1].ends_with(".mkv"));
    assert!((8.0..=9.3).contains(&duration_of(Path::new(&paths[2]))));
    let unique: std::collections::HashSet<_> = paths.iter().collect();
    assert_eq!(unique.len(), 3, "no file may overwrite another: {paths:?}");
}

#[test]
fn clip_never_joins_footage_across_a_capture_restart() {
    let Some(r) = rig() else { return };
    let rec = Arc::new(Recorder::new());
    let now = now_ms();
    // 10 s from before a restart (epoch 1), then 6 s after (epoch 2), time-contiguous.
    let mut segs: Vec<Segment> = (0..10).map(|i| r.segment(&format!("e1_{i}"), now - 16_000 + i * 1000, 1)).collect();
    segs.extend((0..6).map(|i| r.segment(&format!("e2_{i}"), now - 6_000 + i * 1000, 2)));
    rec.inject_segments(segs);
    let (cm, jobs) = manager(&rec);
    let id = cm.request("k", "Last 15 s", 15, 0, "Desktop".into(), r.opts("mp4"));
    let j = wait_done(&jobs, id, 40);
    let ClipState::Done { path } = &j.state else { panic!("{:?}", j.state) };
    let d = duration_of(Path::new(path));
    assert!(d <= 7.3, "only the post-restart footage may be used, got {d}s");
    assert!(j.note.as_deref().unwrap_or("").contains("Only"), "the user must be told the clip is shorter: {:?}", j.note);
}

#[test]
fn no_footage_fails_loudly_instead_of_pretending() {
    let Some(r) = rig() else { return };
    let rec = Arc::new(Recorder::new());
    let (cm, jobs) = manager(&rec);
    let id = cm.request("k", "Last 10 s", 10, 0, "Desktop".into(), r.opts("mp4"));
    let j = wait_done(&jobs, id, 40);
    let ClipState::Failed { message } = &j.state else { panic!("must fail, got {:?}", j.state) };
    assert!(message.contains("no recorded footage"), "{message}");
    assert!(
        !r.dir.path().join("clips").exists() || std::fs::read_dir(r.dir.path().join("clips")).unwrap().next().is_none(),
        "nothing should be written"
    );
}

#[test]
fn unwritable_destination_reports_a_clear_error_and_leaves_no_files() {
    let Some(r) = rig() else { return };
    let rec = Arc::new(Recorder::new());
    let now = now_ms();
    rec.inject_segments((0..10).map(|i| r.segment(&format!("w{i}"), now - 10_000 + i * 1000, 1)).collect());
    let (cm, jobs) = manager(&rec);
    // A *file* where the save folder should be: creating the game folder inside it must fail.
    let blocker = r.dir.path().join("not_a_folder");
    std::fs::write(&blocker, b"x").unwrap();
    let mut opts = r.opts("mp4");
    opts.save_dir = blocker.clone();
    let id = cm.request("k", "Last 5 s", 5, 0, "Desktop".into(), opts);
    let j = wait_done(&jobs, id, 30);
    assert!(matches!(j.state, ClipState::Failed { .. }), "{:?}", j.state);
    assert!(blocker.is_file(), "the blocking file must be untouched");
}

struct NoGuard;
impl RunGuard for NoGuard {}

#[test]
fn recorder_survives_a_failing_encoder_and_stops_promptly() {
    let dir = tempfile::tempdir().unwrap();
    let rec = Recorder::new();
    let statuses: Arc<Mutex<Vec<(RecState, String)>>> = Arc::new(Mutex::new(Vec::new()));
    let s2 = statuses.clone();
    rec.set_status_callback(Arc::new(move |s| s2.lock().push((s.state, s.message.clone()))));
    let calls = Arc::new(Mutex::new(0u32));
    let c2 = calls.clone();
    let factory: CfgFactory = Arc::new(move |epoch| {
        *c2.lock() += 1;
        if epoch == 1 {
            return Err("No monitor was found to record.".into());
        }
        Ok((
            PipelineCfg {
                adapter_index: 0,
                output_index: 99,
                native_w: 1920,
                native_h: 1080,
                out_w: 1920,
                out_h: 1080,
                fps: 60,
                encoder: "cpu".into(),
                codec: "h264".into(),
                bitrate_kbps: 5000,
                capture_cursor: false,
                audio: vec![],
                gpu_video: None,
                audio_delay_ms: 0,
                seg_dir: std::env::temp_dir(),
                epoch,
            },
            Box::new(NoGuard) as Box<dyn RunGuard>,
        ))
    });
    // Pretend FFmpeg is a program that exits immediately with an error.
    let bogus = PathBuf::from(std::env::var("ComSpec").unwrap_or_else(|_| "C:\\Windows\\System32\\cmd.exe".into()));
    rec.start(bogus, dir.path().join("buf"), factory);
    let t = Instant::now();
    loop {
        let st = statuses.lock().clone();
        let saw_error = st.iter().any(|(s, m)| *s == RecState::Error && m.contains("No monitor"));
        let saw_recover = st.iter().any(|(s, _)| *s == RecState::Recovering);
        if saw_error && saw_recover {
            break;
        }
        assert!(t.elapsed() < Duration::from_secs(25), "never saw error+recovery states: {st:?}");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(*calls.lock() >= 2, "supervisor must keep retrying");
    let t = Instant::now();
    rec.stop();
    assert!(t.elapsed() < Duration::from_secs(5), "stop() must not hang");
    assert_eq!(rec.status().state, RecState::Idle);
}
