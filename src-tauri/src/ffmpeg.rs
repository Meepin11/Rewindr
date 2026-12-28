//! Locating FFmpeg and finding out which hardware encoders really work on this PC.

use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

static STOPPING: AtomicBool = AtomicBool::new(false);

/// All media tools share the app's lifetime, including exports and background probes.
#[cfg(windows)]
mod job {
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    use std::sync::OnceLock;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::JobObjects::*;

    struct Job(HANDLE);
    // The kernel handle stays valid for the process lifetime and supports concurrent calls.
    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}
    static JOB: OnceLock<Option<Job>> = OnceLock::new();

    fn create() -> windows::core::Result<Job> {
        unsafe {
            let handle = CreateJobObjectW(None, None)?;
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if let Err(e) = SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                std::mem::size_of_val(&info) as u32,
            ) {
                let _ = CloseHandle(handle);
                return Err(e);
            }
            Ok(Job(handle))
        }
    }

    pub fn assign(child: &Child) {
        let job = JOB.get_or_init(|| create().map_err(|e| tracing::warn!("FFmpeg job creation failed: {e}")).ok());
        if let Some(job) = job {
            if let Err(e) = unsafe { AssignProcessToJobObject(job.0, HANDLE(child.as_raw_handle())) } {
                tracing::warn!("FFmpeg job assignment failed: {e}");
            }
        }
    }

    pub fn terminate() {
        if let Some(Some(job)) = JOB.get() {
            if let Err(e) = unsafe { TerminateJobObject(job.0, 1) } {
                tracing::warn!("FFmpeg job termination failed: {e}");
            }
        }
    }
}

pub(crate) fn spawn(cmd: &mut Command) -> std::io::Result<Child> {
    let stopped = || std::io::Error::new(std::io::ErrorKind::Interrupted, "Rewind is shutting down");
    if STOPPING.load(Ordering::SeqCst) {
        return Err(stopped());
    }
    let mut child = cmd.spawn()?;
    #[cfg(windows)]
    job::assign(&child);
    // A launch can race the final job termination.
    if STOPPING.load(Ordering::SeqCst) {
        let _ = child.kill();
        return Err(stopped());
    }
    Ok(child)
}

pub(crate) fn output(cmd: &mut Command) -> std::io::Result<Output> {
    spawn(cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()))?.wait_with_output()
}

pub(crate) fn stop_processes() {
    STOPPING.store(true, Ordering::SeqCst);
    #[cfg(windows)]
    job::terminate();
}

/// Build a `Command` that never flashes a console window.
pub fn command(program: &Path) -> Command {
    let mut c = Command::new(program);
    #[cfg(windows)]
    c.creation_flags(CREATE_NO_WINDOW);
    c
}

fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(|p| p.to_path_buf())
}

/// Finds `ffmpeg.exe` / `ffprobe.exe`. Order: env override, next to the app (installer),
/// `resources/` dir, PATH, then the winget install folder (development machines).
pub fn locate(tool: &str) -> Option<PathBuf> {
    let file = format!("{tool}.exe");
    if let Ok(dir) = std::env::var("REWIND_FFMPEG_DIR") {
        let p = PathBuf::from(dir).join(&file);
        if crate::storage::require_local(&p).is_ok() && p.is_file() {
            return Some(p);
        }
    }
    if let Some(d) = exe_dir() {
        for sub in ["", "resources", "bin"] {
            let p = d.join(sub).join(&file);
            if crate::storage::require_local(&p).is_ok() && p.is_file() {
                return Some(p);
            }
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        for d in std::env::split_paths(&path) {
            let p = d.join(&file);
            if crate::storage::require_local(&p).is_ok() && p.is_file() {
                return Some(p);
            }
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let pk = PathBuf::from(local).join("Microsoft").join("WinGet").join("Packages");
        if let Ok(rd) = std::fs::read_dir(&pk) {
            for e in rd.flatten() {
                if e.file_name().to_string_lossy().to_ascii_lowercase().contains("ffmpeg") {
                    for w in walkdir::WalkDir::new(e.path()).max_depth(4).into_iter().flatten() {
                        if w.file_name().to_string_lossy().eq_ignore_ascii_case(&file) {
                            return Some(w.path().to_path_buf());
                        }
                    }
                }
            }
        }
    }
    None
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EncoderInfo {
    /// "nvenc" | "amf" | "qsv" | "cpu"
    pub id: String,
    pub label: String,
    pub h264: bool,
    pub hevc: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    pub ffmpeg_path: Option<String>,
    pub ffmpeg_version: Option<String>,
    pub encoders: Vec<EncoderInfo>,
    pub has_ddagrab: bool,
}

fn try_encode(ff: &Path, encoder: &str, codec: &str) -> bool {
    // Match the raw NV12 recording path and encoder options without capturing the desktop.
    let mut cmd = command(ff);
    cmd.args([
        "-hide_banner", "-loglevel", "error", "-abort_on", "empty_output",
        "-f", "lavfi", "-i", "color=c=black:s=1280x720:r=30",
        "-frames:v", "10", "-pix_fmt", "nv12",
    ])
    .args(crate::pipeline::video_codec_args(encoder, codec, 30, 8_000))
    .args(["-f", "null", "-"])
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::piped());
    let mut child = match spawn(&mut cmd) {
        Ok(child) => child,
        Err(e) => {
            tracing::warn!("encoder probe {encoder}/{codec} could not start: {e}");
            return false;
        }
    };
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    tracing::info!("encoder probe {encoder}/{codec} passed (720p30 NV12)");
                    return true;
                }
                let detail = child.wait_with_output().map(|o| {
                    String::from_utf8_lossy(&o.stderr).lines().take(3).collect::<Vec<_>>().join(" | ")
                }).unwrap_or_default();
                tracing::warn!("encoder probe {encoder}/{codec} failed ({status}): {detail}");
                return false;
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            result => {
                let _ = child.kill();
                tracing::warn!("encoder probe {encoder}/{codec} timed out or failed: {result:?}");
                return false;
            }
        }
    }
}

/// Probe what this machine can do. Takes ~1-2 s; call it off the UI thread.
pub fn probe() -> Capabilities {
    let Some(ff) = locate("ffmpeg") else { return Capabilities::default() };
    let version = output(command(&ff).arg("-version"))
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).lines().next().map(|l| l.to_string()));
    let filters = output(command(&ff).args(["-hide_banner", "-filters"])).ok();
    let has_ddagrab = filters
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("ddagrab"))
        .unwrap_or(false);

    let mut encoders = Vec::new();
    for (id, label) in [
        ("nvenc", "NVIDIA NVENC"),
        ("amf", "AMD AMF"),
        ("qsv", "Intel Quick Sync"),
    ] {
        let (a, b) = (try_encode(&ff, id, "h264"), try_encode(&ff, id, "hevc"));
        if a || b {
            encoders.push(EncoderInfo { id: id.into(), label: label.into(), h264: a, hevc: b });
        }
    }
    // CPU is always offered as the safe fallback (libx264 / libx265 are in the bundled build).
    encoders.push(EncoderInfo { id: "cpu".into(), label: "CPU (x264 / x265)".into(), h264: true, hevc: true });
    Capabilities {
        ffmpeg_path: Some(ff.to_string_lossy().into()),
        ffmpeg_version: version,
        encoders,
        has_ddagrab,
    }
}

/// Resolve the user's encoder/codec choice against what works. Returns
/// `(encoder_id, codec, note)` where `note` explains any substitution.
pub fn resolve_encoder(caps: &Capabilities, enc: &str, codec: &str) -> (String, String, Option<String>) {
    let supports = |e: &EncoderInfo, c: &str| if c == "hevc" { e.hevc } else { e.h264 };
    let mut note = None;
    let want_codec = codec.to_string();

    let pick = |want: &str, c: &str| -> Option<String> {
        if want == "auto" {
            caps.encoders.iter().find(|e| e.id != "cpu" && supports(e, c)).map(|e| e.id.clone())
        } else {
            caps.encoders.iter().find(|e| e.id == want && supports(e, c)).map(|e| e.id.clone())
        }
    };

    if let Some(e) = pick(enc, &want_codec) {
        return (e, want_codec, None);
    }
    // Requested encoder can't do this codec (or doesn't exist).
    if enc != "auto" {
        note = Some(format!(
            "{} is not available for {} on this PC.",
            enc.to_uppercase(),
            want_codec.to_uppercase()
        ));
    }
    if let Some(e) = pick("auto", &want_codec) {
        note = note.map(|n| format!("{n} Using {} instead.", e.to_uppercase()));
        return (e, want_codec, note);
    }
    if want_codec == "hevc" {
        if let Some(e) = pick("auto", "h264") {
            return (
                e,
                "h264".into(),
                Some("HEVC hardware encoding isn't available on this PC. Using H.264.".into()),
            );
        }
        // Real-time x265 on the CPU would hurt game performance; use x264 instead.
        return (
            "cpu".into(),
            "h264".into(),
            Some("No working GPU encoder was found. Using the CPU (x264 H.264, since HEVC on the CPU is too heavy while gaming). This uses more processing power.".into()),
        );
    }
    (
        "cpu".into(),
        want_codec,
        Some("No working GPU encoder was found. Using the CPU (x264), which uses more processing power while gaming.".into()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps(list: &[(&str, bool, bool)]) -> Capabilities {
        let mut encoders: Vec<EncoderInfo> = list
            .iter()
            .map(|(id, a, b)| EncoderInfo { id: id.to_string(), label: id.to_string(), h264: *a, hevc: *b })
            .collect();
        encoders.push(EncoderInfo { id: "cpu".into(), label: "cpu".into(), h264: true, hevc: true });
        Capabilities { encoders, ..Default::default() }
    }

    #[test]
    fn recording_options_encode_nv12_with_bundled_x264() {
        let ff = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/ffmpeg.exe");
        if ff.is_file() {
            assert!(try_encode(&ff, "cpu", "h264"));
        }
    }

    #[test]
    fn auto_prefers_hardware() {
        let c = caps(&[("nvenc", true, true)]);
        assert_eq!(resolve_encoder(&c, "auto", "h264"), ("nvenc".into(), "h264".into(), None));
        assert_eq!(resolve_encoder(&c, "auto", "hevc").0, "nvenc");
    }

    #[test]
    fn falls_back_to_h264_when_hevc_unavailable() {
        let c = caps(&[("amf", true, false)]);
        let (e, codec, note) = resolve_encoder(&c, "auto", "hevc");
        assert_eq!((e.as_str(), codec.as_str()), ("amf", "h264"));
        assert!(note.unwrap().contains("HEVC"));
    }

    #[test]
    fn explains_missing_requested_encoder() {
        let c = caps(&[("nvenc", true, true)]);
        let (e, _, note) = resolve_encoder(&c, "qsv", "h264");
        assert_eq!(e, "nvenc");
        assert!(note.unwrap().contains("QSV"));
    }

    #[test]
    fn cpu_fallback_when_no_gpu() {
        let c = caps(&[]);
        let (e, codec, note) = resolve_encoder(&c, "auto", "hevc");
        assert_eq!((e.as_str(), codec.as_str()), ("cpu", "h264"));
        assert!(note.unwrap().contains("CPU"));
    }
}
