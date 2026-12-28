//! Local stars retain the existing normalized path keys and JSON format.
use crate::{library::{path_key, Clip}, state::AppState};
use parking_lot::Mutex;
use std::{collections::HashSet, path::{Path, PathBuf}};

static FILE: Mutex<()> = Mutex::new(());

fn read(file: &Path) -> anyhow::Result<HashSet<String>> {
    match std::fs::read(file) {
        Ok(data) => Ok(serde_json::from_slice(&data)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(HashSet::new()),
        Err(e) => Err(e.into()),
    }
}

pub fn load(st: &AppState) -> HashSet<String> {
    let _lock = FILE.lock();
    read(&st.data_dir.join("favorites.json")).unwrap_or_default()
}

fn modify(dir: &Path, change: impl FnOnce(&mut HashSet<String>) -> bool) -> anyhow::Result<()> {
    let _lock = FILE.lock();
    let file = dir.join("favorites.json");
    let mut keys = read(&file)?;
    if change(&mut keys) {
        let mut ordered: Vec<_> = keys.iter().collect();
        ordered.sort();
        let tmp = file.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&ordered)?)?;
        std::fs::rename(tmp, file)?;
    }
    Ok(())
}

pub fn ids(st: &AppState) -> Vec<i64> {
    load(st).iter().filter_map(|key| st.library.get_by_path(Path::new(key)).map(|c| c.id)).collect()
}

pub fn set(st: &AppState, clip: &Clip, on: bool) -> Result<(), String> {
    let key = path_key(Path::new(&clip.path));
    modify(&st.data_dir, |keys| if on { keys.insert(key) } else { keys.remove(&key) })
        .map_err(|e| format!("Couldn't save favorites: {e}"))?;
    st.library.notify_changed();
    Ok(())
}

pub fn path_changed(st: &AppState, old: &Path, new: &Path) {
    if let Err(e) = modify(&st.data_dir, |keys| keys.remove(&path_key(old)) && keys.insert(path_key(new))) {
        tracing::warn!("could not move favorite: {e}");
    }
}

pub fn forget(st: &AppState, paths: &[PathBuf]) {
    if let Err(e) = modify(&st.data_dir, |keys| {
        let before = keys.len();
        for path in paths {
            keys.remove(&path_key(path));
        }
        keys.len() != before
    }) {
        tracing::warn!("could not update favorites: {e}");
    }
}

/// Older installations protected these paths from automatic deletion. Read only the keys
/// and leave the original metadata untouched.
pub fn protected_keys(st: &AppState) -> HashSet<String> {
    let mut keys = load(st);
    if let Ok(data) = std::fs::read(st.data_dir.join("shares.json")) {
        if let Ok(old) = serde_json::from_slice::<std::collections::HashMap<String, serde::de::IgnoredAny>>(&data) {
            keys.extend(old.into_keys());
        }
    }
    keys
}

#[test]
fn preserves_existing_favorites_and_refuses_to_overwrite_invalid_data() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("favorites.json");
    std::fs::write(&file, r#"["old"]"#).unwrap();
    modify(dir.path(), |keys| keys.insert("new".into())).unwrap();
    assert_eq!(read(&file).unwrap(), HashSet::from(["old".into(), "new".into()]));
    std::fs::write(&file, "invalid").unwrap();
    assert!(modify(dir.path(), |_| true).is_err());
    assert_eq!(std::fs::read_to_string(file).unwrap(), "invalid");
}
