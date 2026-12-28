//! The clip library: a SQLite index of every video under the save folder (Rewind's own clips and
//! anything else: Medal, OBS, phone transfers...). Files are only ever READ here. Rewind never
//! renames, moves or deletes an imported file on its own; only explicit user actions do.

use crate::ffmpeg;
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use walkdir::WalkDir;

pub const VIDEO_EXTENSIONS: &[&str] = &["mp4", "mkv", "mov", "webm", "avi", "m4v", "ts", "flv", "wmv", "mpg", "mpeg", "3gp"];
/// Files modified more recently than this are probably still being written by another program.
const FRESH_SECS: u64 = 4;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Clip {
    pub id: i64,
    pub path: String,
    pub file_name: String,
    pub game: String,
    pub size: i64,
    pub modified_ms: i64,
    pub duration_ms: i64,
    pub width: i64,
    pub height: i64,
    pub fps: f64,
    pub codec: String,
    pub audio_tracks: i64,
    pub thumb: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgress {
    pub running: bool,
    pub total: usize,
    pub done: usize,
    pub current: String,
    pub added: usize,
    pub removed: usize,
    pub unreadable: usize,
    pub last_finished_ms: i64,
    pub root: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Query {
    pub search: String,
    pub game: String,
    /// "newest" | "oldest" | "duration" | "size" | "game"
    pub sort: String,
    pub limit: i64,
    pub offset: i64,
    /// Only favorites (the UI sets this; the command fills in `only_keys`).
    pub favorites_only: bool,
    /// Restrict to these path keys (set by the command layer, never by the UI).
    #[serde(skip)]
    pub only_keys: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameCount {
    pub game: String,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryResult {
    pub clips: Vec<Clip>,
    pub total: i64,
}

pub type ProgressCallback = Arc<dyn Fn(&ScanProgress) + Send + Sync>;
pub type ChangedCallback = Arc<dyn Fn() + Send + Sync>;

pub struct Library {
    db_path: PathBuf,
    thumbs_dir: PathBuf,
    ffmpeg: Mutex<Option<PathBuf>>,
    ffprobe: Mutex<Option<PathBuf>>,
    pub progress: Mutex<ScanProgress>,
    scanning: AtomicBool,
    rescan_requested: AtomicBool,
    on_progress: Mutex<Option<ProgressCallback>>,
    on_changed: Mutex<Option<ChangedCallback>>,
}

#[derive(Debug, Clone)]
struct Meta {
    duration_ms: i64,
    width: i64,
    height: i64,
    fps: f64,
    codec: String,
    audio_tracks: i64,
}

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Case-insensitive, slash-normalized key so `D:\Clips\A.mp4` and `d:/clips/a.MP4` are one file.
pub fn path_key(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\").to_lowercase()
}

pub fn is_video(p: &Path) -> bool {
    let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    if name.starts_with('.') || name.ends_with(".part") {
        return false;
    }
    p.extension()
        .map(|e| VIDEO_EXTENSIONS.contains(&e.to_string_lossy().to_lowercase().as_str()))
        .unwrap_or(false)
}

/// Folder names other recorders use for "all clips", which say nothing about the game.
const GENERIC_FOLDERS: &[&str] = &["clips", "medal", "captures", "recordings", "videos"];

/// The game named in a file name written by another recorder, e.g. Medal's `MedalTVRoblox123456789.mp4` -> "Roblox".
/// Returns None for any other name.
pub fn game_from_file_name(file: &Path) -> Option<String> {
    let stem = file.file_stem()?.to_string_lossy().to_string();
    let rest = stem.get(..7).filter(|p| p.eq_ignore_ascii_case("medaltv")).map(|_| &stem[7..])?;
    // Drop the random number (and any "_", "-", " (2)" duplicate marker) at the end.
    let mut s = rest.trim();
    loop {
        let t = s.trim_end_matches(|c: char| c.is_ascii_digit() || matches!(c, '_' | '-' | ' ' | '.' | '(' | ')'));
        if t.len() == s.len() {
            break;
        }
        s = t;
    }
    let s = s.trim_start_matches(|c: char| matches!(c, '_' | '-' | ' ' | '.'));
    if s.is_empty() {
        return None;
    }
    // "LeagueOfLegends" -> "League Of Legends"; "_" -> space.
    let mut out = String::new();
    let mut prev: Option<char> = None;
    for c in s.chars() {
        let c = if c == '_' { ' ' } else { c };
        if let Some(p) = prev {
            if p.is_lowercase() && c.is_uppercase() {
                out.push(' ');
            }
        }
        out.push(c);
        prev = Some(c);
    }
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    (!out.is_empty()).then_some(out)
}

/// The "game" shown for a file: the game named in the file name if the recorder wrote it there (Medal),
/// else its first sub-folder under the library root (unless that folder is a generic one like "Clips"), else "Other".
pub fn game_for(root: &Path, file: &Path) -> String {
    if let Some(g) = game_from_file_name(file) {
        return g;
    }
    if let Ok(rel) = file.strip_prefix(root) {
        let comps: Vec<_> = rel.components().collect();
        if comps.len() > 1 {
            let first = comps[0].as_os_str().to_string_lossy().to_string();
            if !GENERIC_FOLDERS.contains(&first.to_lowercase().as_str()) {
                return first;
            }
        }
    }
    "Other".into()
}

impl Library {
    pub fn open(db_path: PathBuf, thumbs_dir: PathBuf) -> anyhow::Result<Arc<Library>> {
        if let Some(d) = db_path.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::create_dir_all(&thumbs_dir)?;
        let lib = Library {
            db_path,
            thumbs_dir,
            ffmpeg: Mutex::new(ffmpeg::locate("ffmpeg")),
            ffprobe: Mutex::new(ffmpeg::locate("ffprobe")),
            progress: Mutex::new(ScanProgress::default()),
            scanning: AtomicBool::new(false),
            rescan_requested: AtomicBool::new(false),
            on_progress: Mutex::new(None),
            on_changed: Mutex::new(None),
        };
        let c = lib.conn()?;
        c.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE IF NOT EXISTS clips (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               path TEXT NOT NULL,
               path_key TEXT NOT NULL UNIQUE,
               root_key TEXT NOT NULL DEFAULT '',
               game TEXT NOT NULL DEFAULT 'Other',
               size INTEGER NOT NULL DEFAULT 0,
               modified_ms INTEGER NOT NULL DEFAULT 0,
               duration_ms INTEGER NOT NULL DEFAULT 0,
               width INTEGER NOT NULL DEFAULT 0,
               height INTEGER NOT NULL DEFAULT 0,
               fps REAL NOT NULL DEFAULT 0,
               codec TEXT NOT NULL DEFAULT '',
               audio_tracks INTEGER NOT NULL DEFAULT 0,
               thumb TEXT,
               status TEXT NOT NULL DEFAULT 'ok',
               indexed_ms INTEGER NOT NULL DEFAULT 0
             );
             CREATE INDEX IF NOT EXISTS idx_clips_game ON clips(game);
             CREATE INDEX IF NOT EXISTS idx_clips_mod ON clips(modified_ms);",
        )?;
        lib.migrate_games(&c)?;
        Ok(Arc::new(lib))
    }

    /// One-time: clips indexed before game names were read from file names (Medal) get their game recomputed.
    fn migrate_games(&self, c: &Connection) -> rusqlite::Result<()> {
        const VERSION: i64 = 1;
        let have: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if have >= VERSION {
            return Ok(());
        }
        let rows: Vec<(i64, String, String, String)> = {
            let mut st = c.prepare("SELECT id, path, root_key, game FROM clips")?;
            let it = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
            it.flatten().collect()
        };
        for (id, path, root_key, old) in rows {
            let p = Path::new(&path);
            // The library root is the beginning of the stored path (root_key is its lowercase form).
            let root = path.get(..root_key.len()).filter(|r| path_key(Path::new(r)) == root_key).map(Path::new).unwrap_or_else(|| Path::new(""));
            let g = game_for(root, p);
            if g != old {
                c.execute("UPDATE clips SET game=?1 WHERE id=?2", params![g, id])?;
            }
        }
        c.execute_batch(&format!("PRAGMA user_version = {VERSION}"))?;
        Ok(())
    }

    fn conn(&self) -> rusqlite::Result<Connection> {
        let c = Connection::open(&self.db_path)?;
        c.busy_timeout(Duration::from_secs(5))?;
        Ok(c)
    }

    pub fn set_callbacks(&self, progress: ProgressCallback, changed: ChangedCallback) {
        *self.on_progress.lock() = Some(progress);
        *self.on_changed.lock() = Some(changed);
    }

    pub fn refresh_tools(&self) {
        *self.ffmpeg.lock() = ffmpeg::locate("ffmpeg");
        *self.ffprobe.lock() = ffmpeg::locate("ffprobe");
    }

    fn emit(&self) {
        let snap = self.progress.lock().clone();
        if let Some(cb) = self.on_progress.lock().clone() {
            cb(&snap);
        }
    }

    fn changed(&self) {
        if let Some(cb) = self.on_changed.lock().clone() {
            cb();
        }
    }

    // ---------------------------------------------------------------- probing

    fn probe(&self, path: &Path) -> Option<Meta> {
        let ffprobe = self.ffprobe.lock().clone()?;
        let out = ffmpeg::output(ffmpeg::command(&ffprobe)
            .args(["-v", "error", "-print_format", "json", "-show_format", "-show_streams", "-protocol_whitelist", "file,pipe"])
            .arg(path))
            .ok()?;
        if !out.status.success() {
            return None;
        }
        parse_probe(&String::from_utf8_lossy(&out.stdout))
    }

    fn make_thumb(&self, path: &Path, key: &str, modified_ms: i64, duration_ms: i64) -> Option<String> {
        let ff = self.ffmpeg.lock().clone()?;
        let name = format!("{:016x}.jpg", fnv1a(&format!("{key}|{modified_ms}")));
        let out = self.thumbs_dir.join(&name);
        if out.exists() {
            return Some(out.to_string_lossy().into());
        }
        // A frame from ~1/3 in avoids black intro frames; clamp for very short clips.
        let at = ((duration_ms as f64 / 1000.0) / 3.0).clamp(0.0, 30.0);
        let ok = ffmpeg::spawn(ffmpeg::command(&ff)
            .args(["-v", "error", "-y", "-ss", &format!("{at:.2}"), "-protocol_whitelist", "file,pipe", "-i"])
            .arg(path)
            .args(["-frames:v", "1", "-vf", "scale=480:-2:flags=bilinear", "-q:v", "4"])
            .arg(&out)
            .stdin(std::process::Stdio::null()))
            .and_then(|mut child| child.wait())
            .map(|s| s.success())
            .unwrap_or(false);
        if ok && out.metadata().map(|m| m.len() > 0).unwrap_or(false) {
            Some(out.to_string_lossy().into())
        } else {
            let _ = std::fs::remove_file(&out);
            None
        }
    }

    // ---------------------------------------------------------------- scanning

    /// Incremental recursive scan of `root`. Safe to call repeatedly; only new/changed files are probed.
    /// Returns immediately if a scan is already running (and asks it to run once more).
    pub fn scan(self: &Arc<Self>, root: PathBuf) {
        if self.scanning.swap(true, Ordering::SeqCst) {
            self.rescan_requested.store(true, Ordering::SeqCst);
            return;
        }
        let me = self.clone();
        std::thread::Builder::new()
            .name("rewind-scan".into())
            .spawn(move || {
                loop {
                    me.rescan_requested.store(false, Ordering::SeqCst);
                    let fresh = me.scan_blocking(&root);
                    if fresh > 0 {
                        // Files still being written by something else: check again shortly.
                        std::thread::sleep(Duration::from_secs(FRESH_SECS + 1));
                        continue;
                    }
                    if !me.rescan_requested.load(Ordering::SeqCst) {
                        break;
                    }
                }
                me.scanning.store(false, Ordering::SeqCst);
            })
            .ok();
    }

    /// Synchronous scan (used by `scan` and by tests). Returns the number of files skipped as "too fresh".
    pub fn scan_blocking(&self, root: &Path) -> usize {
        let root_key = path_key(root);
        {
            let mut p = self.progress.lock();
            *p = ScanProgress { running: true, root: root.to_string_lossy().into(), ..Default::default() };
        }
        self.emit();

        if crate::storage::require_local(root).is_err() || !root.is_dir() {
            let mut p = self.progress.lock();
            p.running = false;
            p.current = "Folder isn't available".into();
            drop(p);
            self.emit();
            return 0;
        }

        // 1. Walk the tree (cheap: only stat calls).
        let mut found: Vec<(PathBuf, i64, i64)> = Vec::new(); // path, size, mtime
        for e in WalkDir::new(root).follow_links(false).into_iter().filter_map(|e| e.ok()) {
            if e.file_type().is_file() && is_video(e.path()) {
                if let Ok(m) = e.metadata() {
                    let mt = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0);
                    found.push((e.path().to_path_buf(), m.len() as i64, mt));
                }
            }
        }

        let Ok(db) = self.conn() else { return 0 };
        // What we already know under this root.
        let mut known: HashMap<String, (i64, i64, String, Option<String>)> = HashMap::new(); // key -> (size, mtime, status, thumb)
        if let Ok(mut st) = db.prepare("SELECT path_key, size, modified_ms, status, thumb FROM clips WHERE root_key = ?1") {
            if let Ok(rows) = st.query_map(params![root_key], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, String>(3)?, r.get::<_, Option<String>>(4)?))) {
                for r in rows.flatten() {
                    known.insert(r.0, (r.1, r.2, r.3, r.4));
                }
            }
        }

        let seen: HashSet<String> = found.iter().map(|(p, _, _)| path_key(p)).collect();
        let todo: Vec<&(PathBuf, i64, i64)> = found
            .iter()
            .filter(|(p, size, mt)| match known.get(&path_key(p)) {
                Some((s, m, _, _)) => s != size || m != mt,
                None => true,
            })
            .collect();
        {
            let mut p = self.progress.lock();
            p.total = todo.len();
        }
        self.emit();

        // Files that vanished: candidates for "renamed/moved" detection.
        let mut vanished: Vec<(i64, String, i64, i64, Option<String>)> = Vec::new(); // id, key, size, mtime, thumb
        if let Ok(mut st) = db.prepare("SELECT id, path_key, size, modified_ms, thumb FROM clips WHERE root_key = ?1") {
            if let Ok(rows) = st.query_map(params![root_key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))) {
                for r in rows.flatten() {
                    if !seen.contains(&r.1) {
                        vanished.push(r);
                    }
                }
            }
        }

        let mut fresh_skipped = 0usize;
        let (mut added, mut unreadable) = (0usize, 0usize);
        let now = now_ms();

        // Decide what really needs reading. Cheap checks first (too fresh, renamed/moved).
        struct Job {
            path: PathBuf,
            key: String,
            game: String,
            size: i64,
            mt: i64,
            old_thumb: Option<String>,
        }
        let mut jobs: Vec<Job> = Vec::new();
        for (path, size, mt) in todo.iter().map(|t| (&t.0, t.1, t.2)) {
            if now - mt < (FRESH_SECS as i64) * 1000 {
                fresh_skipped += 1;
                continue;
            }
            let key = path_key(path);
            let game = game_for(root, path);
            // Renamed / moved? Same size + modified time as a file that just disappeared.
            if let Some(pos) = vanished.iter().position(|v| v.2 == size && v.3 == mt) {
                let v = vanished.remove(pos);
                let r = db.execute(
                    "UPDATE clips SET path=?1, path_key=?2, game=?3, indexed_ms=?4 WHERE id=?5",
                    params![path.to_string_lossy(), key, game, now_ms(), v.0],
                );
                if r.is_ok() {
                    continue;
                }
            }
            let old_thumb = known.get(&key).filter(|k| k.0 == size && k.1 == mt).and_then(|k| k.3.clone());
            jobs.push(Job { path: path.clone(), key, game, size, mt, old_thumb });
        }
        {
            let mut p = self.progress.lock();
            p.total = jobs.len();
        }
        self.emit();

        // Probe + thumbnail in parallel (these are separate FFmpeg processes, so threads just supervise).
        let workers = std::thread::available_parallelism().map(|n| (n.get() / 2).clamp(1, 4)).unwrap_or(2);
        let next = std::sync::atomic::AtomicUsize::new(0);
        let (tx, rx) = crossbeam_channel::unbounded::<(usize, Option<Meta>, Option<String>)>();
        std::thread::scope(|scope| {
            for _ in 0..workers {
                let tx = tx.clone();
                let (jobs, next) = (&jobs, &next);
                scope.spawn(move || loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    let Some(j) = jobs.get(i) else { break };
                    let meta = self.probe(&j.path).filter(|m| m.duration_ms > 0 || m.width > 0);
                    let thumb = meta.as_ref().and_then(|m| j.old_thumb.clone().or_else(|| self.make_thumb(&j.path, &j.key, j.mt, m.duration_ms)));
                    if tx.send((i, meta, thumb)).is_err() {
                        break;
                    }
                });
            }
            drop(tx);
            let mut done = 0usize;
            let mut batch = 0usize;
            let _ = db.execute_batch("BEGIN");
            for (i, meta, thumb) in rx.iter() {
                let j = &jobs[i];
                done += 1;
                match meta {
                    Some(meta) => {
                        let res = db.execute(
                            "INSERT INTO clips (path, path_key, root_key, game, size, modified_ms, duration_ms, width, height, fps, codec, audio_tracks, thumb, status, indexed_ms)
                             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,'ok',?14)
                             ON CONFLICT(path_key) DO UPDATE SET path=?1, root_key=?3, game=?4, size=?5, modified_ms=?6, duration_ms=?7, width=?8, height=?9, fps=?10, codec=?11, audio_tracks=?12, thumb=?13, status='ok', indexed_ms=?14",
                            params![j.path.to_string_lossy(), j.key, root_key, j.game, j.size, j.mt, meta.duration_ms, meta.width, meta.height, meta.fps, meta.codec, meta.audio_tracks, thumb, now_ms()],
                        );
                        if res.is_ok() {
                            added += 1;
                        }
                    }
                    None => {
                        // Corrupt / unsupported: remember it so we don't re-probe on every scan, but never show it.
                        unreadable += 1;
                        let _ = db.execute(
                            "INSERT INTO clips (path, path_key, root_key, game, size, modified_ms, status, indexed_ms)
                             VALUES (?1,?2,?3,?4,?5,?6,'bad',?7)
                             ON CONFLICT(path_key) DO UPDATE SET size=?5, modified_ms=?6, status='bad', indexed_ms=?7",
                            params![j.path.to_string_lossy(), j.key, root_key, j.game, j.size, j.mt, now_ms()],
                        );
                    }
                }
                batch += 1;
                if batch >= 25 {
                    // Commit in chunks so the library fills in progressively and a crash loses little.
                    let _ = db.execute_batch("COMMIT; BEGIN");
                    batch = 0;
                    self.changed();
                }
                {
                    let mut p = self.progress.lock();
                    p.done = done;
                    p.current = j.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                }
                if done % 4 == 0 {
                    self.emit();
                }
            }
            let _ = db.execute_batch("COMMIT");
        });

        // 2. Whatever is still "vanished" was deleted outside Rewind: drop it from the index.
        //    (The index only; no files are touched.)
        let mut removed = 0usize;
        for (id, _, _, _, thumb) in &vanished {
            if db.execute("DELETE FROM clips WHERE id=?1", params![id]).is_ok() {
                removed += 1;
                if let Some(t) = thumb {
                    let _ = std::fs::remove_file(t);
                }
            }
        }

        {
            let mut p = self.progress.lock();
            p.running = false;
            p.done = p.total;
            p.added = added;
            p.removed = removed;
            p.unreadable = db
                .query_row("SELECT COUNT(*) FROM clips WHERE status='bad' AND root_key=?1", params![root_key], |r| r.get::<_, i64>(0))
                .map(|n| n as usize)
                .unwrap_or(unreadable);
            p.current.clear();
            p.last_finished_ms = now_ms();
        }
        self.emit();
        if added > 0 || removed > 0 {
            self.changed();
        }
        fresh_skipped
    }

    /// Index one file right away (a clip Rewind just saved).
    pub fn index_file(&self, root: &Path, file: &Path) {
        let Ok(db) = self.conn() else { return };
        let Ok(m) = std::fs::metadata(file) else { return };
        let mt = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0);
        let key = path_key(file);
        let Some(meta) = self.probe(file) else { return };
        let thumb = self.make_thumb(file, &key, mt, meta.duration_ms);
        let _ = db.execute(
            "INSERT INTO clips (path, path_key, root_key, game, size, modified_ms, duration_ms, width, height, fps, codec, audio_tracks, thumb, status, indexed_ms)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,'ok',?14)
             ON CONFLICT(path_key) DO UPDATE SET size=?5, modified_ms=?6, duration_ms=?7, width=?8, height=?9, fps=?10, codec=?11, audio_tracks=?12, thumb=?13, status='ok', indexed_ms=?14",
            params![file.to_string_lossy(), key, path_key(root), game_for(root, file), m.len() as i64, mt, meta.duration_ms, meta.width, meta.height, meta.fps, meta.codec, meta.audio_tracks, thumb, now_ms()],
        );
        self.changed();
    }

    // ---------------------------------------------------------------- queries

    pub fn query(&self, q: &Query) -> anyhow::Result<QueryResult> {
        let db = self.conn()?;
        let mut where_sql = String::from("status='ok'");
        let mut args: Vec<rusqlite::types::Value> = Vec::new();
        if !q.game.is_empty() {
            where_sql.push_str(" AND game = ?");
            args.push(q.game.clone().into());
        }
        if let Some(keys) = &q.only_keys {
            if keys.is_empty() {
                where_sql.push_str(" AND 1=0");
            } else {
                where_sql.push_str(&format!(" AND path_key IN ({})", vec!["?"; keys.len()].join(",")));
                args.extend(keys.iter().map(|k| rusqlite::types::Value::from(k.clone())));
            }
        }
        for term in q.search.split_whitespace().take(8) {
            where_sql.push_str(" AND (path LIKE ? ESCAPE '\\' OR game LIKE ? ESCAPE '\\')");
            let like = format!("%{}%", term.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
            args.push(like.clone().into());
            args.push(like.into());
        }
        let order = match q.sort.as_str() {
            "oldest" => "modified_ms ASC",
            "duration" => "duration_ms DESC",
            "size" => "size DESC",
            "game" => "game COLLATE NOCASE ASC, modified_ms DESC",
            _ => "modified_ms DESC",
        };
        let total: i64 = db.query_row(&format!("SELECT COUNT(*) FROM clips WHERE {where_sql}"), rusqlite::params_from_iter(args.iter()), |r| r.get(0))?;
        let limit = if q.limit <= 0 { 200 } else { q.limit.min(1000) };
        let sql = format!(
            "SELECT id, path, game, size, modified_ms, duration_ms, width, height, fps, codec, audio_tracks, thumb FROM clips WHERE {where_sql} ORDER BY {order} LIMIT {limit} OFFSET {}",
            q.offset.max(0)
        );
        let mut st = db.prepare(&sql)?;
        let rows = st.query_map(rusqlite::params_from_iter(args.iter()), row_to_clip)?;
        Ok(QueryResult { clips: rows.flatten().collect(), total })
    }

    /// Every readable clip in the library (used by the storage-limit cleanup).
    pub fn all_ok(&self) -> anyhow::Result<Vec<Clip>> {
        let db = self.conn()?;
        let mut st = db.prepare("SELECT id, path, game, size, modified_ms, duration_ms, width, height, fps, codec, audio_tracks, thumb FROM clips WHERE status='ok'")?;
        let rows = st.query_map([], row_to_clip)?;
        Ok(rows.flatten().collect())
    }

    pub fn games(&self) -> anyhow::Result<Vec<GameCount>> {
        let db = self.conn()?;
        let mut st = db.prepare("SELECT game, COUNT(*) FROM clips WHERE status='ok' GROUP BY game ORDER BY game COLLATE NOCASE")?;
        let rows = st.query_map([], |r| Ok(GameCount { game: r.get(0)?, count: r.get(1)? }))?;
        Ok(rows.flatten().collect())
    }

    pub fn get(&self, id: i64) -> anyhow::Result<Option<Clip>> {
        let db = self.conn()?;
        Ok(db
            .query_row(
                "SELECT id, path, game, size, modified_ms, duration_ms, width, height, fps, codec, audio_tracks, thumb FROM clips WHERE id=?1",
                params![id],
                row_to_clip,
            )
            .optional()?)
    }

    /// Remove a row without announcing it (bulk operations announce once at the end).
    pub fn forget_quiet(&self, id: i64) {
        if let Ok(db) = self.conn() {
            let thumb: Option<String> = db.query_row("SELECT thumb FROM clips WHERE id=?1", params![id], |r| r.get(0)).ok().flatten();
            let _ = db.execute("DELETE FROM clips WHERE id=?1", params![id]);
            if let Some(t) = thumb {
                let _ = std::fs::remove_file(t);
            }
        }
    }

    pub fn notify_changed(&self) {
        self.changed();
    }

    pub fn get_by_path(&self, path: &Path) -> Option<Clip> {
        let db = self.conn().ok()?;
        db.query_row(
            "SELECT id, path, game, size, modified_ms, duration_ms, width, height, fps, codec, audio_tracks, thumb FROM clips WHERE path_key=?1",
            params![path_key(path)],
            row_to_clip,
        )
        .optional()
        .ok()
        .flatten()
    }

    pub fn forget(&self, id: i64) {
        if let Ok(db) = self.conn() {
            let thumb: Option<String> = db.query_row("SELECT thumb FROM clips WHERE id=?1", params![id], |r| r.get(0)).ok().flatten();
            let _ = db.execute("DELETE FROM clips WHERE id=?1", params![id]);
            if let Some(t) = thumb {
                let _ = std::fs::remove_file(t);
            }
        }
        self.changed();
    }

    pub fn update_path(&self, id: i64, new_path: &Path, root: &Path) {
        if let Ok(db) = self.conn() {
            let _ = db.execute(
                "UPDATE clips SET path=?1, path_key=?2, game=?3 WHERE id=?4",
                params![new_path.to_string_lossy(), path_key(new_path), game_for(root, new_path), id],
            );
        }
        self.changed();
    }

    pub fn count(&self) -> i64 {
        self.conn()
            .and_then(|c| c.query_row("SELECT COUNT(*) FROM clips WHERE status='ok'", [], |r| r.get(0)))
            .unwrap_or(0)
    }
}

fn row_to_clip(r: &rusqlite::Row) -> rusqlite::Result<Clip> {
    let path: String = r.get(1)?;
    Ok(Clip {
        id: r.get(0)?,
        file_name: Path::new(&path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        path,
        game: r.get(2)?,
        size: r.get(3)?,
        modified_ms: r.get(4)?,
        duration_ms: r.get(5)?,
        width: r.get(6)?,
        height: r.get(7)?,
        fps: r.get(8)?,
        codec: r.get(9)?,
        audio_tracks: r.get(10)?,
        thumb: r.get(11)?,
    })
}

fn fnv1a(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn parse_fraction(s: &str) -> f64 {
    let mut it = s.split('/');
    let a: f64 = it.next().and_then(|x| x.parse().ok()).unwrap_or(0.0);
    let b: f64 = it.next().and_then(|x| x.parse().ok()).unwrap_or(1.0);
    if b == 0.0 { 0.0 } else { a / b }
}

fn parse_probe(json: &str) -> Option<Meta> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let streams = v.get("streams")?.as_array()?;
    let video = streams.iter().find(|s| s.get("codec_type").and_then(|c| c.as_str()) == Some("video") && s.get("disposition").and_then(|d| d.get("attached_pic")).and_then(|a| a.as_i64()) != Some(1))?;
    let audio_tracks = streams.iter().filter(|s| s.get("codec_type").and_then(|c| c.as_str()) == Some("audio")).count() as i64;
    let dur = v
        .get("format")
        .and_then(|f| f.get("duration"))
        .and_then(|d| d.as_str())
        .and_then(|d| d.parse::<f64>().ok())
        .or_else(|| video.get("duration").and_then(|d| d.as_str()).and_then(|d| d.parse().ok()))
        .unwrap_or(0.0);
    Some(Meta {
        duration_ms: (dur * 1000.0).round() as i64,
        width: video.get("width").and_then(|x| x.as_i64()).unwrap_or(0),
        height: video.get("height").and_then(|x| x.as_i64()).unwrap_or(0),
        fps: parse_fraction(video.get("avg_frame_rate").and_then(|x| x.as_str()).filter(|s| *s != "0/0").or_else(|| video.get("r_frame_rate").and_then(|x| x.as_str())).unwrap_or("0/1")),
        codec: video.get("codec_name").and_then(|x| x.as_str()).unwrap_or("").to_string(),
        audio_tracks,
    })
}

/// Watches the library folder and rescans (debounced) when files appear, change or vanish.
pub struct Watcher {
    _w: notify::RecommendedWatcher,
}

pub fn watch(lib: Arc<Library>, root: PathBuf) -> Option<Watcher> {
    use notify::{RecursiveMode, Watcher as _};
    let (tx, rx) = crossbeam_channel::unbounded::<()>();
    let mut w = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(ev) = res {
            if ev.paths.iter().any(|p| is_video(p) || p.is_dir() || p.extension().is_none()) {
                let _ = tx.send(());
            }
        }
    })
    .ok()?;
    w.watch(&root, RecursiveMode::Recursive).ok()?;
    let r2 = root.clone();
    std::thread::Builder::new()
        .name("rewind-watch".into())
        .spawn(move || {
            // Debounce: wait for a quiet 1.5 s after the last event.
            while rx.recv().is_ok() {
                while rx.recv_timeout(Duration::from_millis(1500)).is_ok() {}
                lib.scan(r2.clone());
            }
        })
        .ok();
    Some(Watcher { _w: w })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tools() -> Option<(PathBuf, PathBuf)> {
        Some((ffmpeg::locate("ffmpeg")?, ffmpeg::locate("ffprobe")?))
    }

    fn make_video(ff: &Path, path: &Path, secs: u32, w: u32, h: u32) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let ok = ffmpeg::command(ff)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", &format!("testsrc=size={w}x{h}:rate=30:duration={secs}"), "-f", "lavfi", "-i", &format!("sine=frequency=440:duration={secs}"), "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest"])
            .arg(path)
            .status()
            .unwrap()
            .success();
        assert!(ok, "could not create test video");
        // Make it look old enough that the "still being written" guard doesn't skip it.
        let old = SystemTime::now() - Duration::from_secs(60);
        let f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        f.set_modified(old).unwrap();
    }

    fn lib(dir: &Path) -> Arc<Library> {
        Library::open(dir.join("db").join("lib.db"), dir.join("thumbs")).unwrap()
    }

    #[test]
    fn extension_filter_and_part_files() {
        assert!(is_video(Path::new("a.MP4")));
        assert!(is_video(Path::new("C:\\x\\b.mkv")));
        assert!(!is_video(Path::new("a.txt")));
        assert!(!is_video(Path::new("a.mp4.part")));
        assert!(!is_video(Path::new(".hidden.mp4")));
        assert!(!is_video(Path::new("noext")));
    }

    #[test]
    fn game_comes_from_first_subfolder() {
        let root = Path::new("D:\\Clips");
        assert_eq!(game_for(root, Path::new("D:\\Clips\\Minecraft\\v.mkv")), "Minecraft");
        assert_eq!(game_for(root, Path::new("D:\\Clips\\Minecraft\\2025\\deep\\v.mkv")), "Minecraft");
        assert_eq!(game_for(root, Path::new("D:\\Clips\\v.mp4")), "Other");
    }

    #[test]
    fn medal_names_give_the_game() {
        let root = Path::new("D:\\Medal");
        let g = |f: &str| game_for(root, Path::new(f));
        assert_eq!(g("D:\\Medal\\Clips\\MedalTVRoblox1760000000123.mp4"), "Roblox", "not the generic 'Clips' folder");
        assert_eq!(g("D:\\Medal\\MedalTVRoblox123.mp4"), "Roblox");
        assert_eq!(g("D:\\Medal\\medaltvvalorant_5551234567.mp4"), "valorant");
        assert_eq!(g("D:\\Medal\\Clips\\MedalTVLeagueOfLegends5551234567 (2).mp4"), "League Of Legends");
        assert_eq!(g("D:\\Medal\\Clips\\MedalTV5551234567.mp4"), "Other", "no game in the name falls back");
        // other files keep the folder rule; a generic folder is not a game
        assert_eq!(g("D:\\Medal\\Clips\\random.mp4"), "Other");
        assert_eq!(g("D:\\Medal\\Fortnite\\random.mp4"), "Fortnite");
        assert_eq!(game_from_file_name(Path::new("Roblox_2026-10-25.mp4")), None);
    }

    #[test]
    fn path_keys_ignore_case_and_slashes() {
        assert_eq!(path_key(Path::new("D:/Clips/A.mp4")), path_key(Path::new("d:\\clips\\a.MP4")));
    }

    #[test]
    fn parses_ffprobe_json() {
        let j = r#"{"streams":[{"codec_type":"video","codec_name":"h264","width":1920,"height":1080,"avg_frame_rate":"60/1"},{"codec_type":"audio"},{"codec_type":"audio"}],"format":{"duration":"12.500000"}}"#;
        let m = parse_probe(j).unwrap();
        assert_eq!((m.width, m.height, m.duration_ms, m.audio_tracks), (1920, 1080, 12500, 2));
        assert_eq!(m.fps, 60.0);
        assert_eq!(m.codec, "h264");
        assert!(parse_probe("{\"streams\":[{\"codec_type\":\"audio\"}]}").is_none());
        assert!(parse_probe("garbage").is_none());
    }

    #[test]
    fn scans_recursively_and_dedupes_and_is_incremental() {
        let Some((ff, _)) = tools() else { eprintln!("ffmpeg missing: skipped"); return };
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("Clips");
        make_video(&ff, &root.join("League of Legends").join("old.mp4"), 2, 320, 180);
        make_video(&ff, &root.join("Minecraft").join("video.mkv"), 2, 640, 360);
        make_video(&ff, &root.join("Desktop").join("recording.mp4"), 2, 320, 180);
        make_video(&ff, &root.join("RandomFolder").join("deep").join("video.mov"), 2, 320, 180);
        std::fs::write(root.join("notes.txt"), "hi").unwrap();
        std::fs::write(root.join("Desktop").join("half.mp4.part"), "x").unwrap();
        std::fs::write(root.join("Desktop").join("broken.mp4"), "this is not a video").unwrap();
        let old = SystemTime::now() - Duration::from_secs(60);
        std::fs::OpenOptions::new().write(true).open(root.join("Desktop").join("broken.mp4")).unwrap().set_modified(old).unwrap();
        let l = lib(d.path());

        l.scan_blocking(&root);
        let r = l.query(&Query::default()).unwrap();
        assert_eq!(r.total, 4, "{:?}", r.clips.iter().map(|c| &c.path).collect::<Vec<_>>());
        let games: Vec<String> = l.games().unwrap().into_iter().map(|g| g.game).collect();
        assert_eq!(games, vec!["Desktop", "League of Legends", "Minecraft", "RandomFolder"]);
        let mc = r.clips.iter().find(|c| c.game == "Minecraft").unwrap();
        assert_eq!((mc.width, mc.height), (640, 360));
        assert!(mc.duration_ms >= 1800 && mc.duration_ms <= 2300);
        assert_eq!(mc.audio_tracks, 1);
        assert!(mc.thumb.as_ref().map(|t| Path::new(t).exists()).unwrap_or(false), "thumbnail missing");
        assert_eq!(l.progress.lock().unreadable, 1, "corrupt file should be counted, not shown");

        // second scan: nothing re-probed, no duplicates
        let before = l.progress.lock().last_finished_ms;
        l.scan_blocking(&root);
        assert_eq!(l.query(&Query::default()).unwrap().total, 4);
        assert_eq!(l.progress.lock().added, 0);
        assert!(l.progress.lock().last_finished_ms >= before);
    }

    #[test]
    fn handles_rename_move_and_delete_without_touching_files() {
        let Some((ff, _)) = tools() else { return };
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("Clips");
        let a = root.join("Game A").join("one.mp4");
        make_video(&ff, &a, 2, 320, 180);
        make_video(&ff, &root.join("Game A").join("two.mp4"), 3, 320, 180);
        let l = lib(d.path());
        l.scan_blocking(&root);
        let id_one = l.query(&Query { search: "one".into(), ..Default::default() }).unwrap().clips[0].id;

        // user moves + renames one.mp4 in Explorer
        let moved = root.join("Game B").join("renamed.mp4");
        std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
        std::fs::rename(&a, &moved).unwrap();
        // user deletes two.mp4
        std::fs::remove_file(root.join("Game A").join("two.mp4")).unwrap();
        l.scan_blocking(&root);

        let r = l.query(&Query::default()).unwrap();
        assert_eq!(r.total, 1);
        assert_eq!(r.clips[0].id, id_one, "move should keep identity, not re-import");
        assert_eq!(r.clips[0].game, "Game B");
        assert!(r.clips[0].path.ends_with("renamed.mp4"));
        assert!(moved.exists(), "imported files must never be touched by the scanner");
    }

    #[test]
    fn search_sort_and_filter() {
        let Some((ff, _)) = tools() else { return };
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("Clips");
        make_video(&ff, &root.join("Alpha").join("short.mp4"), 2, 160, 90);
        make_video(&ff, &root.join("Beta").join("long clip.mp4"), 4, 160, 90);
        let l = lib(d.path());
        l.scan_blocking(&root);

        let by_dur = l.query(&Query { sort: "duration".into(), ..Default::default() }).unwrap();
        assert_eq!(by_dur.clips[0].game, "Beta");
        let by_game = l.query(&Query { sort: "game".into(), ..Default::default() }).unwrap();
        assert_eq!(by_game.clips[0].game, "Alpha");
        let found = l.query(&Query { search: "long".into(), ..Default::default() }).unwrap();
        assert_eq!(found.total, 1);
        let filtered = l.query(&Query { game: "Alpha".into(), ..Default::default() }).unwrap();
        assert_eq!(filtered.total, 1);
        // search must treat % and _ literally
        assert_eq!(l.query(&Query { search: "%".into(), ..Default::default() }).unwrap().total, 0);
        assert_eq!(l.query(&Query { only_keys: Some(vec![]), ..Default::default() }).unwrap().total, 0, "no favorites = nothing");
        let one = l.query(&Query { search: "long".into(), ..Default::default() }).unwrap().clips[0].clone();
        let only = l.query(&Query { only_keys: Some(vec![path_key(Path::new(&one.path))]), ..Default::default() }).unwrap();
        assert_eq!((only.total, only.clips[0].id), (1, one.id), "only the listed (favorite) clips");
    }

    #[test]
    fn missing_folder_is_not_an_error_and_keeps_index() {
        let Some((ff, _)) = tools() else { return };
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("Clips");
        make_video(&ff, &root.join("G").join("a.mp4"), 2, 160, 90);
        let l = lib(d.path());
        l.scan_blocking(&root);
        assert_eq!(l.count(), 1);
        // "drive unplugged": root vanishes. The index must NOT be wiped.
        std::fs::rename(&root, d.path().join("Clips-offline")).unwrap();
        l.scan_blocking(&root);
        assert_eq!(l.count(), 1);
        assert!(!l.progress.lock().running);
    }
}
