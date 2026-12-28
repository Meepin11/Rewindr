//! Storage limit: once the clips use more than the size the user chose, the oldest ones go to the Recycle Bin.
//!
//! Two scopes, because the clips folder is often shared with other recorders (Medal, NVIDIA, OBS...):
//!  - "rewind": only files Rewind named itself (`<Game>_2026-10-24_14-30-22.mp4`). Everything else is neither counted nor touched.
//!  - "all": every video in the clips folder and its sub-folders counts, whoever made it.
//!
//! Safety rules, all enforced in `plan` so they are tested: favorites and previously protected clips are never removed, the newest clip
//! is always kept, anything modified in the last 10 minutes is left alone, and only files inside the clips folder count.
//! Deleting uses the Recycle Bin, so a mistake can be undone from there.

use crate::library::{path_key, Clip};
use crate::state::AppState;
use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Files changed more recently than this might still be written or just recorded: never delete them.
const MIN_AGE_MS: i64 = 10 * 60 * 1000;
const GB: u64 = 1024 * 1024 * 1024;

pub fn limit_bytes(gb: u32) -> u64 {
    gb as u64 * GB
}

/// True for names Rewind writes: `<anything>_YYYY-MM-DD_HH-MM-SS`, optionally followed by ` (2)` when the name was taken.
pub fn is_rewind_name(path: &Path) -> bool {
    let Some(stem) = path.file_stem().map(|s| s.to_string_lossy().to_string()) else { return false };
    let mut s = stem.trim_end();
    if let Some(inner) = s.strip_suffix(')') {
        if let Some(i) = inner.rfind(" (") {
            let n = &inner[i + 2..];
            if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) {
                s = &inner[..i];
            }
        }
    }
    let b = s.as_bytes();
    if b.len() < 21 || b[b.len() - 20] != b'_' {
        return false;
    }
    let t = &b[b.len() - 19..];
    // 2026-10-24_14-30-22
    t.iter().enumerate().all(|(i, c)| match i {
        4 | 7 | 13 | 16 => *c == b'-',
        10 => *c == b'_',
        _ => c.is_ascii_digit(),
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Victim {
    pub id: i64,
    pub path: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    /// Total size of the clips that count towards the limit.
    pub used_bytes: u64,
    pub limit_bytes: u64,
    pub clips_in_scope: usize,
    /// Oldest first.
    pub victims: Vec<Victim>,
    pub delete_bytes: u64,
    /// Clips that would have been removed but are protected (favorites, previously protected, too new).
    pub kept_back: usize,
}

/// Decide what to delete. `protect` holds `path_key`s of favorites and previously protected clips.
pub fn plan(clips: &[Clip], root: &Path, scope: &str, limit: u64, now_ms: i64, protect: &HashSet<String>) -> Plan {
    let mut root_key = path_key(root);
    if !root_key.ends_with('\\') {
        root_key.push('\\');
    }
    let mut inside: Vec<&Clip> = clips
        .iter()
        .filter(|c| path_key(Path::new(&c.path)).starts_with(&root_key))
        .filter(|c| scope == "all" || is_rewind_name(Path::new(&c.path)))
        .collect();
    inside.sort_by(|a, b| a.modified_ms.cmp(&b.modified_ms).then_with(|| a.path.cmp(&b.path)));
    let used: u64 = inside.iter().map(|c| c.size.max(0) as u64).sum();
    let mut plan = Plan { used_bytes: used, limit_bytes: limit, clips_in_scope: inside.len(), victims: Vec::new(), delete_bytes: 0, kept_back: 0 };
    let mut total = used;
    // The newest clip is never a candidate, so a tiny limit can't empty the folder.
    let candidates = inside.len().saturating_sub(1);
    for c in inside.iter().take(candidates) {
        if total <= limit {
            break;
        }
        if protect.contains(&path_key(Path::new(&c.path))) || now_ms - c.modified_ms < MIN_AGE_MS {
            plan.kept_back += 1;
            continue;
        }
        let size = c.size.max(0) as u64;
        total = total.saturating_sub(size);
        plan.delete_bytes += size;
        plan.victims.push(Victim { id: c.id, path: c.path.clone(), size });
    }
    plan
}

/// What the Settings page shows before anything is deleted.
pub fn preview(st: &AppState, scope: &str, limit_gb: u32) -> Plan {
    let s = st.settings.lock().clone();
    let root = st.save_dir(&s);
    let clips = st.library.all_ok().unwrap_or_default();
    plan(&clips, &root, scope, limit_bytes(limit_gb), crate::library::now_ms(), &crate::favorites::protected_keys(st))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub deleted: usize,
    pub freed_bytes: u64,
    pub failed: usize,
}

static RUNNING: AtomicBool = AtomicBool::new(false);

/// Delete what the plan says. `manual` = the user pressed "Clean up now" (runs even if the automatic switch is off).
/// Does nothing if the clips folder isn't reachable (drive unplugged), so a missing drive can never look like "all clips are gone".
pub fn run(st: &Arc<AppState>, manual: bool) -> Option<Report> {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return None;
    }
    let report = run_inner(st, manual);
    RUNNING.store(false, Ordering::SeqCst);
    report
}

fn run_inner(st: &Arc<AppState>, manual: bool) -> Option<Report> {
    let s = st.settings.lock().clone();
    if !manual && !s.storage.auto_delete {
        return None;
    }
    let root = st.save_dir(&s);
    if crate::storage::require_local(&root).is_err() || !root.is_dir() {
        return None;
    }
    let p = preview(st, &s.storage.auto_delete_scope, s.storage.limit_gb);
    if p.victims.is_empty() {
        return Some(Report { deleted: 0, freed_bytes: 0, failed: 0 });
    }
    let (mut deleted, mut freed, mut failed) = (0usize, 0u64, 0usize);
    for v in &p.victims {
        let path = PathBuf::from(&v.path);
        match std::fs::metadata(&path) {
            Ok(m) => {
                // Re-check on disk: something else may have just written to it.
                let age_ms = m.modified().ok().and_then(|t| t.elapsed().ok()).map(|d| d.as_millis() as i64).unwrap_or(i64::MAX);
                if age_ms < MIN_AGE_MS {
                    continue;
                }
                if let Err(e) = crate::commands::recycle(&path) {
                    tracing::warn!("auto-delete: {} -> {e}", path.display());
                    failed += 1;
                    continue;
                }
                tracing::info!("auto-delete: moved {} ({}) to the Recycle Bin", path.display(), crate::storage::human(m.len()));
                freed += m.len();
            }
            // Already gone (deleted in Explorer): just drop the stale library row.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                tracing::warn!("auto-delete: can't read {}: {e}", path.display());
                failed += 1;
                continue;
            }
        }
        st.library.forget_quiet(v.id);
        deleted += 1;
    }
    st.library.notify_changed();
    if deleted > 0 {
        let msg = format!(
            "Moved {deleted} old clip{} ({}) to the Recycle Bin to stay under {} GB.",
            if deleted == 1 { "" } else { "s" },
            crate::storage::human(freed),
            s.storage.limit_gb
        );
        *st.clean_note.lock() = Some(format!("{} {msg}", chrono::Local::now().format("%b %e, %H:%M:")));
        st.notify("Old clips cleaned up", &msg);
    }
    Some(Report { deleted, freed_bytes: freed, failed })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(id: i64, path: &str, gb: f64, age_min: i64) -> Clip {
        Clip {
            id,
            path: path.into(),
            file_name: String::new(),
            game: String::new(),
            size: (gb * GB as f64) as i64,
            modified_ms: 1_000_000_000_000 - age_min * 60_000,
            duration_ms: 0,
            width: 0,
            height: 0,
            fps: 0.0,
            codec: String::new(),
            audio_tracks: 0,
            thumb: None,
        }
    }
    const NOW: i64 = 1_000_000_000_000;
    const ROOT: &str = r"G:\Medal";

    #[test]
    fn recognises_rewind_file_names() {
        for yes in ["Roblox_2026-10-24_14-30-22.mp4", "League of Legends_2026-10-24_14-30-22 (2).mkv", "A_B_2026-01-02_03-04-05.mp4"] {
            assert!(is_rewind_name(Path::new(yes)), "{yes}");
        }
        for no in [
            "MedalTVRoblox123456789.mp4",
            "Roblox 2026.10.24 - 14.30.22.01.DVR.mp4",
            "2026-10-24_14-30-22.mp4",
            "Roblox_2026-10-24_14-30-2x.mp4",
            "holiday.mp4",
            "Roblox_2026-10-24_14-30-22 final.mp4",
        ] {
            assert!(!is_rewind_name(Path::new(no)), "{no}");
        }
    }

    #[test]
    fn deletes_oldest_first_until_under_the_limit() {
        let clips = vec![
            clip(1, r"G:\Medal\Roblox\Roblox_2026-10-01_10-00-00.mp4", 4.0, 5000),
            clip(2, r"G:\Medal\Roblox\Roblox_2026-10-02_10-00-00.mp4", 4.0, 4000),
            clip(3, r"G:\Medal\Roblox\Roblox_2026-10-03_10-00-00.mp4", 4.0, 3000),
            clip(4, r"G:\Medal\Roblox\Roblox_2026-10-04_10-00-00.mp4", 4.0, 2000),
        ];
        let p = plan(&clips, Path::new(ROOT), "rewind", limit_bytes(10), NOW, &HashSet::new());
        assert_eq!(p.used_bytes, 16 * GB);
        assert_eq!(p.victims.iter().map(|v| v.id).collect::<Vec<_>>(), vec![1, 2]);
        assert_eq!(p.delete_bytes, 8 * GB);
        // under the limit: nothing happens
        let p = plan(&clips, Path::new(ROOT), "rewind", limit_bytes(16), NOW, &HashSet::new());
        assert!(p.victims.is_empty());
    }

    #[test]
    fn rewind_scope_ignores_other_recorders_but_all_scope_counts_them() {
        let clips = vec![
            clip(1, r"G:\Medal\MedalTVRoblox123.mp4", 6.0, 5000),
            clip(2, r"G:\Medal\Roblox\Roblox_2026-10-02_10-00-00.mp4", 3.0, 4000),
            clip(3, r"G:\Medal\Roblox\Roblox_2026-10-03_10-00-00.mp4", 3.0, 3000),
        ];
        let p = plan(&clips, Path::new(ROOT), "rewind", limit_bytes(4), NOW, &HashSet::new());
        assert_eq!(p.used_bytes, 6 * GB, "Medal's clip is not counted");
        assert_eq!(p.victims.iter().map(|v| v.id).collect::<Vec<_>>(), vec![2]);
        let p = plan(&clips, Path::new(ROOT), "all", limit_bytes(7), NOW, &HashSet::new());
        assert_eq!(p.used_bytes, 12 * GB);
        assert_eq!(p.victims.iter().map(|v| v.id).collect::<Vec<_>>(), vec![1]);
    }

    #[test]
    fn never_touches_favorites_new_files_the_newest_clip_or_other_folders() {
        let clips = vec![
            clip(1, r"G:\Medal\A\A_2026-10-01_10-00-00.mp4", 5.0, 5000),
            clip(2, r"G:\Medal\A\A_2026-10-02_10-00-00.mp4", 5.0, 4000),
            clip(3, r"G:\Medal\A\A_2026-10-03_10-00-00.mp4", 5.0, 3),
            clip(4, r"G:\Medal\A\A_2026-10-04_10-00-00.mp4", 5.0, 1),
            clip(5, r"G:\Medal2\A_2026-10-01_10-00-00.mp4", 50.0, 9000),
        ];
        let mut protect = HashSet::new();
        protect.insert(path_key(Path::new(&clips[0].path)));
        let p = plan(&clips, Path::new(ROOT), "rewind", limit_bytes(1), NOW, &protect);
        // 1 is a favorite, 3 is 3 minutes old, 4 is the newest; only 2 can go. G:\Medal2 is a different folder.
        assert_eq!(p.victims.iter().map(|v| v.id).collect::<Vec<_>>(), vec![2]);
        assert_eq!(p.used_bytes, 20 * GB);
        assert_eq!(p.kept_back, 2);
    }

    #[test]
    fn a_single_oversized_clip_is_kept() {
        let clips = vec![clip(1, r"G:\Medal\A\A_2026-10-01_10-00-00.mp4", 9.0, 5000)];
        let p = plan(&clips, Path::new(ROOT), "all", limit_bytes(1), NOW, &HashSet::new());
        assert!(p.victims.is_empty());
    }
}
