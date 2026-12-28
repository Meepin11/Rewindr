//! Windows-safe folder/file naming and collision handling.

use chrono::{DateTime, Local};
use std::path::{Path, PathBuf};

const RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Make an arbitrary string safe to use as a single Windows path component.
pub fn sanitize_component(name: &str) -> String {
    let mut s: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => ' ',
            c if (c as u32) < 32 => ' ',
            c => c,
        })
        .collect();
    // collapse whitespace
    s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    // Windows strips trailing dots/spaces, which would silently rename the folder.
    s = s.trim_matches(|c: char| c == '.' || c == ' ').to_string();
    if s.is_empty() {
        return "Desktop".into();
    }
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    if RESERVED.contains(&stem.as_str()) {
        s.insert(0, '_');
    }
    // keep path length sane (leave room for date + extension)
    if s.chars().count() > 80 {
        s = s.chars().take(80).collect::<String>().trim_end().to_string();
    }
    s
}

pub fn clip_file_stem(game: &str, when: DateTime<Local>) -> String {
    format!("{}_{}", sanitize_component(game), when.format("%Y-%m-%d_%H-%M-%S"))
}

/// `<save_dir>/<Game>/<Game>_<timestamp>.<ext>`, never overwriting an existing file
/// (and never colliding with an in-progress `.part`). Adds ` (2)`, ` (3)` ... if needed.
pub fn unique_clip_path(save_dir: &Path, game: &str, when: DateTime<Local>, ext: &str) -> PathBuf {
    let folder = save_dir.join(sanitize_component(game));
    let stem = clip_file_stem(game, when);
    let mut n = 1u32;
    loop {
        let name = if n == 1 { format!("{stem}.{ext}") } else { format!("{stem} ({n}).{ext}") };
        let p = folder.join(&name);
        let part = folder.join(format!("{name}.part"));
        if !p.exists() && !part.exists() {
            return p;
        }
        n += 1;
    }
}

static RESERVE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Like `unique_clip_path`, but race-free: the name is claimed by atomically creating the
/// `<name>.part` placeholder, so two clips requested in the same second (even for the same game)
/// can never pick the same file. The caller overwrites/removes the `.part` when finished.
pub fn reserve_clip_path(save_dir: &Path, game: &str, when: DateTime<Local>, ext: &str) -> std::io::Result<PathBuf> {
    let _guard = RESERVE.lock().unwrap_or_else(|e| e.into_inner());
    let folder = save_dir.join(sanitize_component(game));
    std::fs::create_dir_all(&folder)?;
    let stem = clip_file_stem(game, when);
    let mut n = 1u32;
    loop {
        let name = if n == 1 { format!("{stem}.{ext}") } else { format!("{stem} ({n}).{ext}") };
        let p = folder.join(&name);
        if !p.exists() {
            match std::fs::OpenOptions::new().write(true).create_new(true).open(folder.join(format!("{name}.part"))) {
                Ok(_) => return Ok(p),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        n += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn sanitizes_illegal_characters() {
        assert_eq!(sanitize_component("Tom Clancy's: Rainbow Six/Siege?"), "Tom Clancy's Rainbow Six Siege");
        assert_eq!(sanitize_component("  ..VALORANT.. "), "VALORANT");
        assert_eq!(sanitize_component(""), "Desktop");
        assert_eq!(sanitize_component("???"), "Desktop");
    }

    #[test]
    fn avoids_reserved_names() {
        assert_eq!(sanitize_component("CON"), "_CON");
        assert_eq!(sanitize_component("nul.txt"), "_nul.txt");
        assert_eq!(sanitize_component("Console"), "Console");
    }

    #[test]
    fn truncates_very_long_names() {
        let long = "A".repeat(300);
        assert!(sanitize_component(&long).chars().count() <= 80);
    }

    #[test]
    fn matches_brief_example_format() {
        let t = Local.with_ymd_and_hms(2026, 10, 24, 14, 30, 22).unwrap();
        assert_eq!(clip_file_stem("League of Legends", t), "League of Legends_2026-10-24_14-30-22");
        let dir = tempfile::tempdir().unwrap();
        let p = unique_clip_path(dir.path(), "League of Legends", t, "mp4");
        assert_eq!(p, dir.path().join("League of Legends").join("League of Legends_2026-10-24_14-30-22.mp4"));
    }

    #[test]
    fn avoids_collisions_without_overwriting() {
        let dir = tempfile::tempdir().unwrap();
        let t = Local.with_ymd_and_hms(2026, 1, 2, 3, 4, 5).unwrap();
        let p1 = unique_clip_path(dir.path(), "Minecraft", t, "mp4");
        std::fs::create_dir_all(p1.parent().unwrap()).unwrap();
        std::fs::write(&p1, b"x").unwrap();
        let p2 = unique_clip_path(dir.path(), "Minecraft", t, "mp4");
        assert_ne!(p1, p2);
        assert!(p2.to_string_lossy().ends_with("(2).mp4"));
        std::fs::write(format!("{}.part", p2.display()), b"x").unwrap();
        let p3 = unique_clip_path(dir.path(), "Minecraft", t, "mp4");
        assert!(p3.to_string_lossy().ends_with("(3).mp4"));
    }

    #[test]
    fn concurrent_reservations_never_collide() {
        let dir = tempfile::tempdir().unwrap();
        let t = Local.with_ymd_and_hms(2026, 5, 6, 7, 8, 9).unwrap();
        let root = dir.path().to_path_buf();
        let handles: Vec<_> = (0..16)
            .map(|_| {
                let r = root.clone();
                std::thread::spawn(move || reserve_clip_path(&r, "Same Game", t, "mp4").unwrap())
            })
            .collect();
        let paths: std::collections::HashSet<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        assert_eq!(paths.len(), 16);
        assert!(paths.iter().any(|p| p.to_string_lossy().ends_with("Same Game_2026-05-06_07-08-09.mp4")));
    }

    #[test]
    fn desktop_fallback_folder() {
        let dir = tempfile::tempdir().unwrap();
        let t = Local.with_ymd_and_hms(2026, 10, 24, 20, 15, 45).unwrap();
        let p = unique_clip_path(dir.path(), "Desktop", t, "mp4");
        assert!(p.ends_with("Desktop\\Desktop_2026-10-24_20-15-45.mp4") || p.ends_with("Desktop/Desktop_2026-10-24_20-15-45.mp4"));
    }
}
