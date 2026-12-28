//! User settings: typed, validated, saved atomically as JSON.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ClipHotkey {
    pub id: String,
    pub label: String,
    /// Tauri/Electron style accelerator, e.g. "Alt+F8", "Ctrl+Alt+F9".
    pub accelerator: String,
    pub pre_seconds: u32,
    pub post_seconds: u32,
    pub enabled: bool,
    /// Words that trigger this clip when spoken (empty = no voice command). See voice.rs.
    pub voice_phrase: String,
}

impl Default for ClipHotkey {
    fn default() -> Self {
        Self {
            id: String::new(),
            label: String::new(),
            accelerator: String::new(),
            pre_seconds: 60,
            post_seconds: 0,
            enabled: true,
            voice_phrase: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct RecordingSettings {
    /// Stable monitor identifier (Windows device name, e.g. `\\.\DISPLAY1`). Empty = primary.
    pub monitor_id: String,
    /// "auto" | "720p" | "1080p" | "1440p" | "2160p"
    pub resolution: String,
    pub fps: u32,
    /// "auto" | "nvenc" | "amf" | "qsv" | "cpu"
    pub encoder: String,
    /// "h264" | "hevc"
    pub codec: String,
    /// "low" | "balanced" | "high" | "custom"
    pub quality: String,
    pub custom_bitrate_kbps: u32,
    /// "mp4" | "mkv"
    pub container: String,
    pub capture_cursor: bool,
    pub recording_enabled: bool,
    /// Resize on the GPU when recording below the monitor's resolution (falls back to the CPU if it fails).
    pub gpu_resize: bool,
}

impl Default for RecordingSettings {
    fn default() -> Self {
        Self {
            monitor_id: String::new(),
            resolution: "auto".into(),
            fps: 60,
            encoder: "auto".into(),
            codec: "h264".into(),
            quality: "balanced".into(),
            custom_bitrate_kbps: 20_000,
            container: "mp4".into(),
            capture_cursor: true,
            recording_enabled: true,
            gpu_resize: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct AudioSettings {
    pub system_enabled: bool,
    pub mic_enabled: bool,
    /// 0.0 ..= 2.0 (1.0 = unity)
    pub system_volume: f32,
    pub mic_volume: f32,
    /// Empty = default device.
    pub mic_device: String,
    pub system_device: String,
    /// Fine-tune audio/video sync in ms (positive delays audio). 0 is right for most PCs.
    pub sync_offset_ms: i32,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            system_enabled: true,
            mic_enabled: false,
            system_volume: 1.0,
            mic_volume: 1.0,
            mic_device: String::new(),
            system_device: String::new(),
            sync_offset_ms: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct StorageSettings {
    pub save_dir: String,
    /// Empty = `%LOCALAPPDATA%\Rewind\buffer`.
    pub temp_dir: String,
    /// Delete the oldest clips (to the Recycle Bin) once they use more than `limit_gb`. Off until turned on.
    pub auto_delete: bool,
    /// Size cap in GB (1 GB = 1024 MB) for the clips counted by `auto_delete_scope`.
    pub limit_gb: u32,
    /// "rewind" = only clips Rewind saved itself; "all" = every video in the clips folder and its sub-folders.
    pub auto_delete_scope: String,
}

impl Default for StorageSettings {
    fn default() -> Self {
        Self { save_dir: String::new(), temp_dir: String::new(), auto_delete: false, limit_gb: 100, auto_delete_scope: "rewind".into() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    pub theme: String,
    pub start_minimized: bool,
    pub launch_at_startup: bool,
    pub check_updates_on_startup: bool,
    pub close_to_tray: bool,
    pub notifications: bool,
    /// Short sound when a clip is saved (works in fullscreen games where toasts may not show).
    pub confirm_sound: bool,
    /// File name of the sound the user picked for the chime (shown in Settings). Empty = the built-in chime.
    pub custom_sound_name: String,
    /// Show a small banner in the top-left corner of the recorded screen (like Medal) instead of a Windows notification.
    pub overlay_banner: bool,
    pub setup_done: bool,
    /// Listen to the microphone for the voice phrases set on each hotkey (off until the user turns it on).
    pub voice_commands: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: "default".into(),
            start_minimized: false,
            launch_at_startup: false,
            check_updates_on_startup: false,
            close_to_tray: true,
            notifications: true,
            confirm_sound: true,
            custom_sound_name: String::new(),
            overlay_banner: true,
            setup_done: false,
            voice_commands: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct GameSettings {
    /// "foreground" = label by the app in front when the hotkey is pressed (a background
    /// game is ignored). "recent" = if a known game was in front within `recent_seconds`,
    /// use it, so alt-tabbing right after a play still files it under the game.
    pub naming_policy: String,
    pub recent_seconds: u32,
    /// exe file name (lowercase) -> display name. User edits win over built-ins.
    pub overrides: BTreeMap<String, String>,
    /// Executables the user does NOT want treated as games.
    pub ignored: Vec<String>,
}

impl Default for GameSettings {
    fn default() -> Self {
        Self {
            naming_policy: "recent".into(),
            recent_seconds: 20,
            overrides: BTreeMap::new(),
            ignored: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub recording: RecordingSettings,
    pub audio: AudioSettings,
    pub storage: StorageSettings,
    pub app: AppSettings,
    pub games: GameSettings,
    pub hotkeys: Vec<ClipHotkey>,
    pub pause_hotkey: String,
    pub switch_monitor_hotkey: String,
}

impl Default for Settings {
    fn default() -> Self {
        let mk = |id: &str, acc: &str, pre: u32| ClipHotkey {
            id: id.into(),
            label: format!("Last {}", fmt_dur(pre)),
            accelerator: acc.into(),
            pre_seconds: pre,
            post_seconds: 0,
            enabled: true,
            voice_phrase: String::new(),
        };
        Self {
            recording: Default::default(),
            audio: Default::default(),
            storage: Default::default(),
            app: Default::default(),
            games: Default::default(),
            hotkeys: vec![
                mk("default-60", "Alt+F8", 60),
                mk("default-120", "Alt+F9", 120),
                mk("default-300", "Alt+F10", 300),
                mk("default-30", "Ctrl+Alt+F8", 30),
            ],
            pause_hotkey: String::new(),
            switch_monitor_hotkey: String::new(),
        }
    }
}

pub fn fmt_dur(s: u32) -> String {
    if s % 60 == 0 && s >= 60 {
        let m = s / 60;
        format!("{m} min")
    } else {
        format!("{s} s")
    }
}

pub const MAX_PRE_SECONDS: u32 = 1800;
pub const MAX_POST_SECONDS: u32 = 600;

const MODIFIERS: [&str; 4] = ["Ctrl", "Alt", "Shift", "Meta"];

/// Canonical form of an accelerator so that "alt+f8" == "ALT + F8".
/// Returns None if it has no key, no modifier+key combo that could be valid, or unknown parts.
pub fn normalize_accelerator(acc: &str) -> Option<String> {
    let mut mods: Vec<&'static str> = Vec::new();
    let mut key: Option<String> = None;
    for part in acc.split('+').map(|p| p.trim()).filter(|p| !p.is_empty()) {
        let up = part.to_ascii_lowercase();
        let m = match up.as_str() {
            "ctrl" | "control" | "commandorcontrol" | "cmdorctrl" => Some("Ctrl"),
            "alt" | "option" => Some("Alt"),
            "shift" => Some("Shift"),
            "meta" | "super" | "win" | "windows" | "cmd" | "command" => Some("Meta"),
            _ => None,
        };
        if let Some(m) = m {
            if !mods.contains(&m) {
                mods.push(m);
            }
        } else {
            if key.is_some() {
                return None; // two non-modifier keys
            }
            key = Some(canon_key(part)?);
        }
    }
    let key = key?;
    mods.sort_by_key(|m| MODIFIERS.iter().position(|x| x == m).unwrap());
    let mut out: Vec<String> = mods.into_iter().map(String::from).collect();
    out.push(key);
    Some(out.join("+"))
}

fn canon_key(k: &str) -> Option<String> {
    let up = k.to_ascii_uppercase();
    // F1..F24
    if let Some(n) = up.strip_prefix('F').and_then(|n| n.parse::<u8>().ok()) {
        if (1..=24).contains(&n) {
            return Some(format!("F{n}"));
        }
    }
    if up.len() == 1 {
        let c = up.chars().next().unwrap();
        if c.is_ascii_alphanumeric() {
            return Some(up);
        }
    }
    let named = [
        "SPACE", "TAB", "ENTER", "ESCAPE", "BACKSPACE", "DELETE", "INSERT", "HOME", "END",
        "PAGEUP", "PAGEDOWN", "UP", "DOWN", "LEFT", "RIGHT", "PRINTSCREEN", "SCROLLLOCK",
        "PAUSE", "NUMLOCK", "CAPSLOCK",
    ];
    if named.contains(&up.as_str()) {
        // Present in Title case for display; global-shortcut parses case-insensitively.
        let mut cs = up.chars();
        let first = cs.next().unwrap();
        return Some(format!("{first}{}", cs.as_str().to_ascii_lowercase()));
    }
    if let Some(n) = up.strip_prefix("NUM").and_then(|n| n.parse::<u8>().ok()) {
        if n <= 9 {
            return Some(format!("Num{n}"));
        }
    }
    None
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ValidationIssue {
    pub field: String,
    pub message: String,
}

impl Settings {
    /// Returns human-readable problems. Empty = OK to save and apply.
    pub fn validate(&self) -> Vec<ValidationIssue> {
        let mut issues = Vec::new();
        let issue = |field: &str, message: String| ValidationIssue { field: field.into(), message };
        let mut seen: Vec<(String, String)> = Vec::new(); // (normalized, owner label)

        let mut check = |owner: String, field: String, acc: &str, issues: &mut Vec<ValidationIssue>| {
            if acc.trim().is_empty() {
                return;
            }
            match normalize_accelerator(acc) {
                None => issues.push(issue(
                    &field,
                    format!("\"{acc}\" is not a valid shortcut. Use something like Alt+F8."),
                )),
                Some(n) => {
                    if let Some((_, other)) = seen.iter().find(|(s, _)| *s == n) {
                        issues.push(issue(
                            &field,
                            format!("{n} is already used by \"{other}\". Each shortcut can only do one thing."),
                        ));
                    } else {
                        seen.push((n, owner));
                    }
                }
            }
        };

        let mut ids = HashSet::new();
        let mut voices: Vec<(String, String)> = Vec::new();
        for (i, h) in self.hotkeys.iter().enumerate() {
            let f = format!("hotkeys.{i}");
            if !ids.insert(h.id.clone()) {
                issues.push(issue(&f, "Duplicate hotkey id.".into()));
            }
            if h.pre_seconds == 0 || h.pre_seconds > MAX_PRE_SECONDS {
                issues.push(issue(&f, format!("Replay length must be 1 to {MAX_PRE_SECONDS} seconds.")));
            }
            if h.post_seconds > MAX_POST_SECONDS {
                issues.push(issue(&f, format!("Extra recording after the key press can be at most {MAX_POST_SECONDS} seconds.")));
            }
            if h.enabled && !h.voice_phrase.trim().is_empty() {
                let vf = format!("hotkeys.{i}.voice");
                let norm = crate::voice::normalize_phrase(&h.voice_phrase).unwrap_or_default();
                if let Some(p) = crate::voice::phrase_problem(&h.voice_phrase) {
                    issues.push(issue(&vf, p));
                } else if let Some(other) = voices.iter().find(|(n, _)| *n == norm).map(|(_, o)| o.clone()) {
                    issues.push(issue(&vf, format!("\"{}\" already triggers \"{other}\". Each phrase can only do one thing.", h.voice_phrase.trim())));
                } else {
                    voices.push((norm, if h.label.is_empty() { h.accelerator.clone() } else { h.label.clone() }));
                }
            }
            if h.enabled {
                if h.accelerator.trim().is_empty() {
                    issues.push(issue(&f, "Enabled hotkeys need a shortcut.".into()));
                } else {
                    let owner = if h.label.is_empty() { h.accelerator.clone() } else { h.label.clone() };
                    check(owner, f, &h.accelerator, &mut issues);
                }
            }
        }
        check("Pause/resume recording".into(), "pauseHotkey".into(), &self.pause_hotkey, &mut issues);
        check("Switch monitor".into(), "switchMonitorHotkey".into(), &self.switch_monitor_hotkey, &mut issues);

        if !is_theme(&self.app.theme) {
            issues.push(issue("app.theme", "Choose a supported theme.".into()));
        }
        if !matches!(self.recording.fps, 30 | 60) {
            issues.push(issue("recording.fps", "Frame rate must be 30 or 60.".into()));
        }
        if !matches!(self.recording.resolution.as_str(), "auto" | "720p" | "1080p" | "1440p" | "2160p") {
            issues.push(issue("recording.resolution", "Unknown resolution.".into()));
        }
        if !matches!(self.recording.codec.as_str(), "h264" | "hevc") {
            issues.push(issue("recording.codec", "Codec must be H.264 or HEVC.".into()));
        }
        if !matches!(self.recording.container.as_str(), "mp4" | "mkv") {
            issues.push(issue("recording.container", "Container must be MP4 or MKV.".into()));
        }
        if !(1_000..=150_000).contains(&self.recording.custom_bitrate_kbps) {
            issues.push(issue("recording.customBitrateKbps", "Bitrate must be between 1,000 and 150,000 kbps.".into()));
        }
        if !matches!(self.storage.auto_delete_scope.as_str(), "rewind" | "all") {
            issues.push(issue("storage.autoDeleteScope", "Choose which clips to clean up.".into()));
        }
        for (field, path) in [("storage.saveDir", &self.storage.save_dir), ("storage.tempDir", &self.storage.temp_dir)] {
            if let Err(message) = crate::storage::require_local(Path::new(path)) {
                issues.push(issue(field, message));
            }
        }
        if !(1..=100_000).contains(&self.storage.limit_gb) {
            issues.push(issue("storage.limitGb", "The size limit must be between 1 and 100,000 GB.".into()));
        }
        if !(-500..=500).contains(&self.audio.sync_offset_ms) {
            issues.push(issue("audio.syncOffsetMs", "Audio sync adjustment must be between -500 and 500 ms.".into()));
        }
        if !(0.0..=2.0).contains(&self.audio.system_volume) || !(0.0..=2.0).contains(&self.audio.mic_volume) {
            issues.push(issue("audio", "Volume must be between 0% and 200%.".into()));
        }
        issues
    }

    pub fn max_pre_seconds(&self) -> u32 {
        self.hotkeys.iter().filter(|h| h.enabled).map(|h| h.pre_seconds).max().unwrap_or(60)
    }
}

/// Bitrate in kbps for a resolution/fps/quality combination.
pub fn target_bitrate_kbps(quality: &str, custom: u32, height: u32, fps: u32, hevc: bool) -> u32 {
    if quality == "custom" {
        return custom;
    }
    let base_1080p60: f64 = match quality {
        "low" => 8_000.0,
        "high" => 24_000.0,
        _ => 14_000.0,
    };
    let px = (height as f64 * height as f64 * 16.0 / 9.0) / (1080.0 * 1080.0 * 16.0 / 9.0);
    let fps_scale = if fps >= 60 { 1.0 } else { 0.65 };
    let codec_scale = if hevc { 0.7 } else { 1.0 };
    ((base_1080p60 * px * fps_scale * codec_scale).round() as u32).max(2_000)
}

fn is_theme(value: &str) -> bool {
    matches!(value, "default" | "purple" | "oled-black" | "midnight" | "forest" | "light")
}

pub fn load(path: &Path) -> Settings {
    match std::fs::read_to_string(path) {
        Ok(s) => match serde_json::from_str::<Settings>(&s) {
            Ok(mut v) => {
                if !is_theme(&v.app.theme) {
                    v.app.theme = AppSettings::default().theme;
                }
                v
            }
            Err(e) => {
                tracing::error!("settings file unreadable ({e}); keeping a backup and using defaults");
                let _ = std::fs::copy(path, path.with_extension("json.bad"));
                Settings::default()
            }
        },
        Err(_) => Settings::default(),
    }
}

/// Atomic save: write to a sibling temp file, then rename over the target.
pub fn save(path: &Path, s: &Settings) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp: PathBuf = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(s)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_roundtrips_and_unknown_theme_preserves_other_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut settings = Settings::default();
        settings.recording.fps = 30;
        for theme in ["default", "purple", "oled-black", "midnight", "forest", "light"] {
            settings.app.theme = theme.into();
            assert!(settings.validate().is_empty());
            save(&path, &settings).unwrap();
            assert_eq!(load(&path), settings);
        }
        settings.app.theme = "unknown".into();
        assert!(settings.validate().iter().any(|i| i.field == "app.theme"));
        save(&path, &settings).unwrap();
        let restored = load(&path);
        assert_eq!(restored.app.theme, "default");
        assert_eq!(restored.recording.fps, 30);
    }

    #[test]
    fn legacy_settings_preserve_local_preferences() {
        let settings: Settings = serde_json::from_str(r#"{
            "storage":{"saveDir":"D:\\Clips"},"app":{"autoUpdate":true},
            "sharing":{"autoUpload":true,"apiKey":"old"},"recording":{"fps":30}
        }"#).unwrap();
        assert_eq!(settings.recording.fps, 30);
        assert_eq!(settings.app.theme, "default");
        assert_eq!(settings.storage.save_dir, r"D:\Clips");
        let saved = serde_json::to_value(settings).unwrap();
        assert!(saved.get("sharing").is_none());
        assert!(saved["app"].get("autoUpdate").is_none());
    }

    #[test]
    fn voice_phrases_are_validated() {
        let mut s = Settings::default();
        s.hotkeys[0].voice_phrase = "clip that".into();
        s.hotkeys[1].voice_phrase = "Clip   THAT!".into();
        s.hotkeys[2].voice_phrase = "clip".into();
        let issues = s.validate();
        assert!(issues.iter().any(|i| i.field == "hotkeys.1.voice" && i.message.contains("already triggers")), "{issues:?}");
        assert!(issues.iter().any(|i| i.field == "hotkeys.2.voice" && i.message.contains("two words")), "{issues:?}");
        assert!(!issues.iter().any(|i| i.field == "hotkeys.0.voice"));
        s.hotkeys[1].voice_phrase.clear();
        s.hotkeys[2].voice_phrase = "save that".into();
        assert!(s.validate().iter().all(|i| !i.field.ends_with(".voice")));
    }

    #[test]
    fn defaults_are_valid_and_match_brief() {
        let s = Settings::default();
        assert!(s.validate().is_empty(), "{:?}", s.validate());
        let alt_f8 = s.hotkeys.iter().find(|h| h.accelerator == "Alt+F8").unwrap();
        assert_eq!(alt_f8.pre_seconds, 60);
        assert_eq!(alt_f8.post_seconds, 0);
        assert!(s.hotkeys.iter().any(|h| h.accelerator == "Alt+F9" && h.pre_seconds == 120));
        assert!(s.hotkeys.iter().any(|h| h.accelerator == "Alt+F10" && h.pre_seconds == 300));
        assert!(s.hotkeys.iter().any(|h| h.accelerator == "Ctrl+Alt+F8" && h.pre_seconds == 30));
    }

    #[test]
    fn normalizes_accelerators() {
        assert_eq!(normalize_accelerator("alt + f8").unwrap(), "Alt+F8");
        assert_eq!(normalize_accelerator("F8+Alt+Ctrl").unwrap(), "Ctrl+Alt+F8");
        assert_eq!(normalize_accelerator("ctrl+shift+a").unwrap(), "Ctrl+Shift+A");
        assert!(normalize_accelerator("Alt+").is_none());
        assert!(normalize_accelerator("Alt+F8+F9").is_none());
        assert!(normalize_accelerator("Alt+Banana").is_none());
    }

    #[test]
    fn detects_duplicate_hotkeys_with_explanation() {
        let mut s = Settings::default();
        s.hotkeys[1].accelerator = "alt+f8".into();
        let v = s.validate();
        assert_eq!(v.len(), 1);
        assert!(v[0].message.contains("already used"));
        assert!(v[0].message.contains("Last 1 min"));
    }

    #[test]
    fn disabled_hotkeys_do_not_conflict() {
        let mut s = Settings::default();
        s.hotkeys[1].accelerator = "Alt+F8".into();
        s.hotkeys[1].enabled = false;
        assert!(s.validate().is_empty());
    }

    #[test]
    fn pause_hotkey_conflicts_with_clip_hotkey() {
        let mut s = Settings::default();
        s.pause_hotkey = "Alt+F9".into();
        assert_eq!(s.validate().len(), 1);
    }

    #[test]
    fn rejects_bad_ranges() {
        let mut s = Settings::default();
        s.hotkeys[0].pre_seconds = 0;
        s.hotkeys[1].post_seconds = 99_999;
        s.recording.fps = 144;
        assert_eq!(s.validate().len(), 3);
    }

    #[test]
    fn settings_persist_roundtrip_and_partial_files() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        let mut s = Settings::default();
        s.storage.save_dir = "D:\\Clips".into();
        s.hotkeys[0].post_seconds = 15;
        save(&p, &s).unwrap();
        assert_eq!(load(&p), s);
        // older/partial file still loads with defaults for missing fields
        std::fs::write(&p, r#"{"storage":{"saveDir":"E:\\X"}}"#).unwrap();
        let l = load(&p);
        assert_eq!(l.storage.save_dir, "E:\\X");
        assert_eq!(l.recording.fps, 60);
        assert_eq!(l.hotkeys.len(), 4);
    }

    #[test]
    fn corrupt_settings_fall_back_and_keep_backup() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, "{ not json").unwrap();
        assert_eq!(load(&p), Settings::default());
        assert!(dir.path().join("settings.json.bad").exists());
    }

    #[test]
    fn bitrate_scales_with_resolution_and_fps() {
        let a = target_bitrate_kbps("balanced", 0, 1080, 60, false);
        let b = target_bitrate_kbps("balanced", 0, 2160, 60, false);
        let c = target_bitrate_kbps("balanced", 0, 1080, 30, false);
        let d = target_bitrate_kbps("balanced", 0, 1080, 60, true);
        assert_eq!(a, 14_000);
        assert!(b > a * 3);
        assert!(c < a);
        assert!(d < a);
        assert_eq!(target_bitrate_kbps("custom", 33_000, 720, 30, false), 33_000);
    }
}
