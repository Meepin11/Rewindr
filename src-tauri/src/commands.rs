//! Functions the React UI calls (`invoke`). Each one does real work; none are stubs.

use crate::audio;
use crate::library::{Clip, GameCount, Query, QueryResult};
use crate::naming;
use crate::settings::Settings;
use crate::state::{AppState, SaveResult, Snapshot};
use crate::storage;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::State;

type St<'a> = State<'a, Arc<AppState>>;

#[tauri::command]
pub fn check_updates(state: St<'_>) {
    crate::updates::start(state.inner(), true);
}

#[tauri::command]
pub fn open_update_release(state: St<'_>) -> Result<(), String> {
    let status = state.updates.lock().clone();
    crate::updates::open(&status)
}

#[tauri::command]
pub async fn get_snapshot(state: St<'_>) -> Result<Snapshot, String> {
    let s = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || s.snapshot()).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn save_settings(state: St<'_>, settings: Settings) -> Result<SaveResult, String> {
    let s = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || s.apply_settings(settings)).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub fn validate_settings(settings: Settings) -> Vec<crate::settings::ValidationIssue> {
    settings.validate()
}

#[tauri::command]
pub fn storage_info(path: String) -> storage::StorageInfo {
    storage::inspect(Path::new(&path))
}

#[tauri::command]
pub fn normalize_hotkey(accelerator: String) -> Option<String> {
    crate::settings::normalize_accelerator(&accelerator)
}

#[tauri::command]
pub fn trigger_clip(state: St<'_>, hotkey_id: String) {
    let s = state.inner().clone();
    std::thread::spawn(move || s.trigger_clip(&hotkey_id));
}

#[tauri::command]
pub fn toggle_pause(state: St<'_>) {
    state.inner().toggle_pause();
}

#[tauri::command]
pub fn switch_monitor(state: St<'_>) {
    let s = state.inner().clone();
    std::thread::spawn(move || s.switch_monitor());
}

#[tauri::command]
pub fn list_audio_devices() -> audio::AudioDevices {
    audio::list_devices()
}

/// Live meters for the audio settings page: (system peak, mic peak), 0..1.
#[tauri::command]
pub fn audio_levels(state: St<'_>) -> (f32, f32) {
    let (mut sys, mut mic) = (0.0, 0.0);
    for (kind, ctl) in state.audio_ctl.lock().iter() {
        let p = ctl.take_peak();
        match kind {
            audio::Kind::System => sys = p,
            audio::Kind::Microphone => mic = p,
        }
    }
    (sys, mic)
}

/// Quick mute toggles that take effect immediately without restarting capture.
#[tauri::command]
pub fn set_mute(state: St<'_>, system: bool, mic: bool) {
    for (kind, ctl) in state.audio_ctl.lock().iter() {
        match kind {
            audio::Kind::System => ctl.set_muted(system),
            audio::Kind::Microphone => ctl.set_muted(mic),
        }
    }
}

/// A small JPEG screenshot (data URL) of one monitor so the user can see which screen is which.
#[tauri::command]
pub async fn monitor_preview(state: St<'_>, monitor_id: String) -> Result<String, String> {
    let s = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mons = s.monitors.lock().clone();
        let m = mons.iter().find(|m| m.id == monitor_id).ok_or("That monitor isn't connected any more.")?;
        let ff = s.ffmpeg_path().ok_or("FFmpeg is missing.")?;
        let out = crate::ffmpeg::output(crate::ffmpeg::command(&ff)
            .args(["-v", "error", "-f", "gdigrab", "-draw_mouse", "0", "-offset_x", &m.x.to_string(), "-offset_y", &m.y.to_string(), "-video_size", &format!("{}x{}", m.width, m.height), "-i", "desktop", "-frames:v", "1", "-vf", "scale=480:-2", "-q:v", "6", "-f", "mjpeg", "-"]))
            .map_err(|e| e.to_string())?;
        if out.stdout.is_empty() {
            return Err("Couldn't take a preview of that monitor.".to_string());
        }
        Ok(format!("data:image/jpeg;base64,{}", base64(&out.stdout)))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len() * 4 / 3 + 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

// ---------------------------------------------------------------- library

#[tauri::command]
pub async fn library_query(state: St<'_>, mut query: Query) -> Result<QueryResult, String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        if query.favorites_only {
            query.only_keys = Some(crate::favorites::load(&st).into_iter().collect());
        }
        st.library.query(&query).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn library_games(state: St<'_>) -> Result<Vec<GameCount>, String> {
    let lib = state.library.clone();
    tauri::async_runtime::spawn_blocking(move || lib.games().map_err(|e| e.to_string())).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn library_rescan(state: St<'_>) {
    state.inner().rescan_library();
}

#[tauri::command]
pub fn reveal_in_explorer(path: String) -> Result<(), String> {
    let p = PathBuf::from(&path);
    storage::require_local(&p)?;
    if !p.exists() {
        return Err("That file no longer exists.".into());
    }
    // `explorer /select,` must receive one argument with the path as-is.
    std::process::Command::new("explorer").arg(format!("/select,{}", p.display())).spawn().map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn open_folder(path: String) -> Result<(), String> {
    let p = PathBuf::from(&path);
    storage::require_local(&p)?;
    std::fs::create_dir_all(&p).map_err(|e| e.to_string())?;
    std::process::Command::new("explorer").arg(p).spawn().map_err(|e| e.to_string())?;
    Ok(())
}

/// Rename a clip on disk (extension kept). Only ever called by an explicit user action.
#[tauri::command]
pub fn clip_rename(state: St<'_>, id: i64, new_name: String) -> Result<Clip, String> {
    let clip = state.library.get(id).map_err(|e| e.to_string())?.ok_or("That clip isn't in the library any more.")?;
    let old = PathBuf::from(&clip.path);
    storage::require_local(&old)?;
    if !old.exists() {
        return Err("The file is missing from disk.".into());
    }
    let ext = old.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
    let stem_in = new_name.trim().trim_end_matches(&format!(".{ext}")).to_string();
    let stem = naming::sanitize_component(&stem_in);
    if stem_in.trim().is_empty() {
        return Err("The name can't be empty.".into());
    }
    let target = old.with_file_name(if ext.is_empty() { stem.clone() } else { format!("{stem}.{ext}") });
    if target != old && target.exists() {
        return Err("A file with that name already exists in this folder.".into());
    }
    if target != old {
        std::fs::rename(&old, &target).map_err(|e| format!("Couldn't rename: {e}"))?;
        let s = state.settings.lock().clone();
        state.library.update_path(id, &target, &state.save_dir(&s));
        crate::favorites::path_changed(&state, &old, &target);
    }
    state.library.get(id).map_err(|e| e.to_string())?.ok_or_else(|| "Clip vanished".into())
}

/// Delete = move to the Recycle Bin (recoverable). The UI asks for confirmation first.
#[tauri::command]
pub async fn clip_delete(state: St<'_>, id: i64) -> Result<(), String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let clip = st.library.get(id).map_err(|e| e.to_string())?.ok_or("That clip isn't in the library any more.")?;
        let p = PathBuf::from(&clip.path);
        storage::require_local(&p)?;
        if p.exists() {
            recycle(&p)?;
        }
        st.library.forget(id);
        crate::favorites::forget(&st, &[p]);
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BulkDeleteResult {
    pub deleted: usize,
    pub failed: Vec<String>,
}

/// Delete many clips at once (Recycle Bin). One bad file never stops the rest.
#[tauri::command]
pub async fn clips_delete(state: St<'_>, ids: Vec<i64>) -> Result<BulkDeleteResult, String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut deleted = 0usize;
        let mut failed = Vec::new();
        let mut gone: Vec<PathBuf> = Vec::new();
        for id in ids {
            let Ok(Some(clip)) = st.library.get(id) else { continue };
            let p = PathBuf::from(&clip.path);
            if storage::require_local(&p).is_err() {
                failed.push(clip.file_name.clone());
                continue;
            }
            if p.exists() {
                if let Err(e) = recycle(&p) {
                    tracing::warn!("bulk delete: {} -> {e}", p.display());
                    failed.push(clip.file_name.clone());
                    continue;
                }
            }
            st.library.forget_quiet(id);
            gone.push(p);
            deleted += 1;
        }
        crate::favorites::forget(&st, &gone);
        st.library.notify_changed();
        Ok(BulkDeleteResult { deleted, failed })
    })
    .await
    .map_err(|e| e.to_string())?
}

pub(crate) fn recycle(path: &Path) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::{SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FO_DELETE, SHFILEOPSTRUCTW};
    let mut wide: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().collect();
    wide.push(0);
    wide.push(0); // double-null terminated list
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(wide.as_ptr()),
        fFlags: (FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_SILENT.0 | FOF_NOERRORUI.0) as u16,
        ..Default::default()
    };
    let rc = unsafe { SHFileOperationW(&mut op) };
    if rc != 0 || op.fAnyOperationsAborted.as_bool() {
        return Err(format!("Windows couldn't move the file to the Recycle Bin (code {rc}). Is it open in another program?"));
    }
    Ok(())
}

/// Use a sound file as the "clip saved" chime: converts it (any common format) and plays it once as a preview.
/// Returns the file name to show. Takes effect when the settings are saved.
#[tauri::command]
pub async fn import_clip_sound(state: St<'_>, path: String) -> Result<String, String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let src = PathBuf::from(&path);
        storage::require_local(&src)?;
        let ff = st.ffmpeg_path().ok_or("FFmpeg is missing.")?;
        let dst = crate::sound::custom_path(&st.data_dir);
        crate::sound::convert(&ff, &src, &dst)?;
        crate::sound::play(Some(&dst));
        Ok(src.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Custom sound".into()))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Play the chime: the imported sound if `custom`, else the built-in one.
#[tauri::command]
pub fn play_clip_sound(state: St<'_>, custom: bool) {
    let p = crate::sound::custom_path(&state.data_dir);
    crate::sound::play(if custom { Some(&p) } else { None });
}

/// What the storage limit would delete right now with these choices (nothing is deleted).
#[tauri::command]
pub async fn cleanup_preview(state: St<'_>, scope: String, limit_gb: u32) -> Result<crate::retention::Plan, String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || crate::retention::preview(&st, &scope, limit_gb.clamp(1, 100_000)))
        .await
        .map_err(|e| e.to_string())
}

/// "Clean up now": apply the saved storage limit immediately.
#[tauri::command]
pub async fn cleanup_now(state: St<'_>) -> Result<crate::retention::Report, String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || crate::retention::run(&st, true).ok_or_else(|| "A cleanup is already running, or the clips folder isn't available.".to_string()))
        .await
        .map_err(|e| e.to_string())?
}

/// Make a player-friendly (H.264/AAC MP4) temporary copy of a clip the built-in player can't decode,
/// e.g. HEVC from another recorder. The original file is never modified.
#[tauri::command]
pub async fn make_playable(state: St<'_>, path: String) -> Result<String, String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let src = PathBuf::from(&path);
        storage::require_local(&src)?;
        let meta = std::fs::metadata(&src).map_err(|_| "That file no longer exists.".to_string())?;
        let ff = st.ffmpeg_path().ok_or("FFmpeg is missing.")?;
        let dir = st.data_dir.join("playback");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let mt = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
        let key = format!("{:016x}", {
            let mut h: u64 = 0xcbf29ce484222325;
            for b in format!("{}|{}|{}", path.to_lowercase(), meta.len(), mt).bytes() {
                h ^= b as u64;
                h = h.wrapping_mul(0x100000001b3);
            }
            h
        });
        let out = dir.join(format!("{key}.mp4"));
        if out.exists() {
            return Ok(out.to_string_lossy().into());
        }
        let part = dir.join(format!("{key}.part.mp4"));
        let enc = st.caps.lock().encoders.iter().find(|e| e.id != "cpu" && e.h264).map(|e| e.id.clone());
        let mut args: Vec<String> = ["-v", "error", "-y", "-protocol_whitelist", "file,pipe", "-i"].iter().map(|s| s.to_string()).collect();
        args.push(path.clone());
        args.extend(["-map", "0:v:0", "-map", "0:a:0?", "-pix_fmt", "yuv420p"].iter().map(|s| s.to_string()));
        match enc.as_deref() {
            Some("nvenc") => args.extend(["-c:v", "h264_nvenc", "-preset", "p4", "-rc", "vbr", "-cq", "23", "-b:v", "0"].iter().map(|s| s.to_string())),
            Some("amf") => args.extend(["-c:v", "h264_amf", "-quality", "speed", "-b:v", "12M"].iter().map(|s| s.to_string())),
            Some("qsv") => args.extend(["-c:v", "h264_qsv", "-b:v", "12M"].iter().map(|s| s.to_string())),
            _ => args.extend(["-c:v", "libx264", "-preset", "veryfast", "-crf", "23"].iter().map(|s| s.to_string())),
        }
        preserve_sdr_tags(&mut args, &src, "h264");
        args.extend(["-c:a", "aac", "-b:a", "160k", "-movflags", "+faststart+write_colr", "-f", "mp4"].iter().map(|s| s.to_string()));
        args.push(part.to_string_lossy().into());
        let res = crate::ffmpeg::output(crate::ffmpeg::command(&ff).args(&args)).map_err(|e| e.to_string())?;
        if !res.status.success() || !part.exists() {
            let _ = std::fs::remove_file(&part);
            return Err(format!("This video couldn't be converted for playback: {}", String::from_utf8_lossy(&res.stderr).lines().last().unwrap_or("unknown error")));
        }
        std::fs::rename(&part, &out).map_err(|e| e.to_string())?;
        Ok(out.to_string_lossy().into())
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------------------------------------------------------------- editor

/// Trim a clip to `[start_ms, end_ms]`. `mode`: "replace" overwrites the original for good (the caller has warned the
/// user), "copy" saves `<name> (edited).<ext>` beside it. The video is re-encoded (frame-accurate cut) at high quality
/// with the GPU encoder; audio tracks are copied untouched.
#[tauri::command]
pub async fn clip_trim(state: St<'_>, id: i64, start_ms: i64, end_ms: i64, mode: String) -> Result<Clip, String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let clip = st.library.get(id).map_err(|e| e.to_string())?.ok_or("That clip isn't in the library any more.")?;
        let src = PathBuf::from(&clip.path);
        storage::require_local(&src)?;
        if !src.is_file() {
            return Err("The original file is missing from disk.".to_string());
        }
        if start_ms < 0 || end_ms - start_ms < 300 {
            return Err("The selected part is too short (needs at least 0.3 seconds).".into());
        }
        let ff = st.ffmpeg_path().ok_or("FFmpeg is missing.")?;
        let dir = src.parent().ok_or("Bad file location.")?.to_path_buf();
        let stem = src.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "clip".into());
        let src_ext = src.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let ext = if matches!(src_ext.as_str(), "mp4" | "mkv" | "mov") { src_ext.clone() } else { "mp4".to_string() };
        let fmt = match ext.as_str() { "mkv" => "matroska", "mov" => "mov", _ => "mp4" };
        let free_needed = clip.size as u64 + 64 * 1024 * 1024;
        if let Some(free) = storage::free_bytes(&dir) {
            if free < free_needed {
                return Err(format!("Not enough free space on that drive ({} free).", storage::human(free)));
            }
        }

        // Where the result goes.
        let (final_path, temp) = match mode.as_str() {
            "replace" => {
                let mut final_path = src.clone();
                if ext != src_ext {
                    final_path = dir.join(format!("{stem}.{ext}")); // different container: becomes an mp4 next to the old file
                }
                (final_path, dir.join(format!("{stem}.edit.part")))
            }
            "copy" => {
                let mut n = 1u32;
                let p = loop {
                    let name = if n == 1 { format!("{stem} (edited).{ext}") } else { format!("{stem} (edited {n}).{ext}") };
                    let p = dir.join(&name);
                    if !p.exists() && !dir.join(format!("{name}.part")).exists() {
                        break p;
                    }
                    n += 1;
                };
                let t = PathBuf::from(format!("{}.part", p.display()));
                (p, t)
            }
            _ => return Err("Unknown save mode.".into()),
        };

        // Pick an encoder that keeps the clip's codec.
        let hevc = clip.codec == "hevc";
        let caps = st.caps.lock().clone();
        let enc = caps.encoders.iter().find(|e| e.id != "cpu" && if hevc { e.hevc } else { e.h264 }).map(|e| e.id.clone());
        let mut args: Vec<String> = ["-v", "error", "-nostdin", "-y", "-ss"].iter().map(|s| s.to_string()).collect();
        args.push(format!("{:.3}", start_ms as f64 / 1000.0));
        args.extend(["-protocol_whitelist".into(), "file,pipe".into(), "-i".into()]);
        args.push(src.to_string_lossy().into());
        args.push("-t".into());
        args.push(format!("{:.3}", (end_ms - start_ms) as f64 / 1000.0));
        for a in ["-map", "0:v:0", "-map", "0:a?", "-map_metadata", "0", "-c:a", "copy"] {
            args.push(a.into());
        }
        let v: &[&str] = match (enc.as_deref(), hevc) {
            (Some("nvenc"), false) => &["-c:v", "h264_nvenc", "-preset", "p5", "-rc", "vbr", "-cq", "19", "-b:v", "0", "-pix_fmt", "yuv420p"],
            (Some("nvenc"), true) => &["-c:v", "hevc_nvenc", "-preset", "p5", "-rc", "vbr", "-cq", "21", "-b:v", "0", "-tag:v", "hvc1"],
            (Some("amf"), false) => &["-c:v", "h264_amf", "-quality", "quality", "-rc", "cqp", "-qp_i", "20", "-qp_p", "20", "-pix_fmt", "yuv420p"],
            (Some("amf"), true) => &["-c:v", "hevc_amf", "-quality", "quality", "-rc", "cqp", "-qp_i", "22", "-qp_p", "22", "-tag:v", "hvc1"],
            (Some("qsv"), false) => &["-c:v", "h264_qsv", "-global_quality", "20", "-pix_fmt", "nv12"],
            (Some("qsv"), true) => &["-c:v", "hevc_qsv", "-global_quality", "22", "-tag:v", "hvc1"],
            (_, false) => &["-c:v", "libx264", "-preset", "fast", "-crf", "18", "-pix_fmt", "yuv420p"],
            (_, true) => &["-c:v", "libx265", "-preset", "fast", "-crf", "22", "-tag:v", "hvc1"],
        };
        args.extend(v.iter().map(|s| s.to_string()));
        preserve_sdr_tags(&mut args, &src, if hevc { "hevc" } else { "h264" });
        if fmt == "mp4" || fmt == "mov" {
            args.extend(["-movflags", "+faststart+write_colr"].iter().map(|s| s.to_string()));
        }
        args.extend(["-f", fmt].iter().map(|s| s.to_string()));
        args.push(temp.to_string_lossy().into());

        let out = crate::ffmpeg::output(crate::ffmpeg::command(&ff).args(&args)).map_err(|e| e.to_string())?;
        let size = std::fs::metadata(&temp).map(|m| m.len()).unwrap_or(0);
        if !out.status.success() || size == 0 {
            let _ = std::fs::remove_file(&temp);
            let why = String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("unknown error").to_string();
            return Err(format!("The edit failed and your original is untouched. ({why})"));
        }
        // Finish: the new file only takes its final name once it is complete. For "replace" this swap is the
        // permanent step; if it fails the original stays exactly as it was.
        if let Err(e) = std::fs::rename(&temp, &final_path) {
            let _ = std::fs::remove_file(&temp);
            return Err(format!("Couldn't save the edited clip ({e}). Is the original open in another program? Your original is untouched."));
        }
        if mode == "replace" && final_path != src {
            let _ = std::fs::remove_file(&src);
        }
        let s = st.settings.lock().clone();
        let root = st.save_dir(&s);
        st.library.index_file(&root, &final_path);
        match st.library.get_by_path(&final_path) {
            Some(c) => Ok(c),
            None => Err("Saved, but the library couldn't read the new file yet. Try Rescan.".into()),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Keep recording tags on re-encoding. Imported clips can have different colorimetry.
fn preserve_sdr_tags(args: &mut Vec<String>, src: &Path, codec: &str) {
    let Some(probe) = crate::ffmpeg::locate("ffprobe") else { return };
    let Ok(output) = crate::ffmpeg::output(crate::ffmpeg::command(&probe)
        .args(["-v", "error", "-protocol_whitelist", "file,pipe", "-select_streams", "v:0",
            "-show_entries", "stream=color_space,color_primaries,color_transfer,color_range", "-of", "json"])
        .arg(src)) else { return };
    if !output.status.success() { return; }
    let Ok(info) = serde_json::from_slice::<serde_json::Value>(&output.stdout) else { return };
    let stream = &info["streams"][0];
    if stream["color_space"] == "bt709" && stream["color_primaries"] == "bt709"
        && stream["color_transfer"] == "bt709" && stream["color_range"] == "tv"
    {
        args.extend(crate::pipeline::SDR_TAGS.map(str::to_owned));
        args.extend(["-bsf:v".into(), crate::pipeline::sdr_metadata(codec)]);
    }
}

// ---------------------------------------------------------------- local favorites

/// IDs of clips marked as favorites.
#[tauri::command]
pub async fn favorite_ids(state: St<'_>) -> Result<Vec<i64>, String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || crate::favorites::ids(&st)).await.map_err(|e| e.to_string())
}

/// Star / un-star a clip (a mark in this app only).
#[tauri::command]
pub async fn clip_favorite(state: St<'_>, id: i64, on: bool) -> Result<(), String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let clip = st.library.get(id).map_err(|e| e.to_string())?.ok_or("That clip isn't in the library any more.")?;
        crate::favorites::set(&st, &clip, on)?;
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------------------------------------------------------------- misc

#[tauri::command]
pub fn diagnostics(state: St<'_>) -> String {
    state.inner().diagnostics()
}

#[tauri::command]
pub fn open_logs(state: St<'_>) -> Result<(), String> {
    open_folder(state.log_dir.to_string_lossy().into())
}

#[tauri::command]
pub fn quit_app(state: St<'_>, app: tauri::AppHandle) {
    state.inner().shutdown();
    app.exit(0);
}

#[tauri::command]
pub fn complete_setup(state: St<'_>) {
    let mut s = state.settings.lock().clone();
    s.app.setup_done = true;
    let st = state.inner().clone();
    std::thread::spawn(move || {
        st.apply_settings(s);
    });
}

#[tauri::command]
pub fn default_save_dir(app: tauri::AppHandle) -> String {
    crate::state::default_save_dir(&app).to_string_lossy().into()
}

#[cfg(test)]
mod tests {
    use super::base64;

    #[test]
    fn bt709_survives_buffer_export_and_reencoding() {
        use crate::{clips, ffmpeg, pipeline, timeline::{Segment, Selection}};
        let ff = ffmpeg::locate("ffmpeg").expect("FFmpeg required for color regression");
        let dir = tempfile::tempdir().unwrap();
        let segment = dir.path().join("segment.ts");
        let result = ffmpeg::output(ffmpeg::command(&ff)
            .args(["-v", "error", "-f", "lavfi", "-i", "testsrc2=size=128x72:rate=30:duration=1"])
            .args(pipeline::video_codec_args("cpu", "h264", 30, 500))
            .args(["-f", "mpegts"]).arg(&segment)).unwrap();
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        let sel = Selection {
            segments: vec![Segment { file: segment, start_ms: 0, dur_ms: 1000, epoch: 1 }],
            trim_start_ms: 0, duration_ms: 1000, short_at_start_ms: 0, short_at_end_ms: 0,
        };
        for container in ["mp4", "mkv"] {
            let target = dir.path().join(format!("clip.{container}"));
            clips::export(&ff, &sel, &target, container).unwrap();
            let mut tags = Vec::new();
            super::preserve_sdr_tags(&mut tags, &target, "h264");
            assert_eq!(tags[..8], pipeline::SDR_TAGS);
            let copy = dir.path().join(format!("edit-{container}.mp4"));
            let out = ffmpeg::output(ffmpeg::command(&ff)
                .args(["-v", "error", "-protocol_whitelist", "file,pipe", "-i"]).arg(&target)
                .args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-movflags", "+faststart+write_colr"])
                .args(&tags).arg(&copy)).unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            tags.clear();
            super::preserve_sdr_tags(&mut tags, &copy, "h264");
            assert_eq!(tags[..8], pipeline::SDR_TAGS);
        }
    }

    #[test]
    fn base64_matches_reference() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }
}

