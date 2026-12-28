//! Disk helpers: free space, drive presence, human-readable sizes.

use serde::Serialize;
use std::path::{Component, Path, Prefix};
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

/// Reject UNC paths, URLs and mapped network drives before a filesystem probe.
pub fn require_local(path: &Path) -> Result<(), String> {
    let local = match path.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => {
                let root = [drive as u16, b':' as u16, b'\\' as u16, 0];
                // DRIVE_REMOTE == 4. Missing local drives are handled separately.
                unsafe { windows::Win32::Storage::FileSystem::GetDriveTypeW(PCWSTR(root.as_ptr())) != 4 }
            }
            _ => false,
        },
        _ => !path.to_string_lossy().contains(':'),
    };
    if local { Ok(()) } else { Err("Choose a folder or file on a local drive.".into()) }
}

/// Free bytes available to the current user on the drive that contains `path`
/// (walks up to the nearest existing folder). None if the drive isn't reachable.
pub fn free_bytes(path: &Path) -> Option<u64> {
    let mut p = path;
    while !p.exists() {
        p = p.parent()?;
    }
    let wide: Vec<u16> = p.as_os_str().to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
    let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
    unsafe {
        GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut avail), Some(&mut total), Some(&mut free)).ok()?;
    }
    Some(avail)
}

pub fn total_bytes(path: &Path) -> Option<u64> {
    let mut p = path;
    while !p.exists() {
        p = p.parent()?;
    }
    let wide: Vec<u16> = p.as_os_str().to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
    let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
    unsafe {
        GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut avail), Some(&mut total), Some(&mut free)).ok()?;
    }
    Some(total)
}

pub fn human(bytes: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{bytes} B") } else { format!("{v:.1} {}", U[i]) }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageInfo {
    pub path: String,
    pub exists: bool,
    pub drive_connected: bool,
    pub writable: bool,
    pub free_bytes: u64,
    pub total_bytes: u64,
    pub free_human: String,
    pub message: Option<String>,
}

fn drive_root_present(p: &Path) -> bool {
    match p.ancestors().last() {
        Some(r) if !r.as_os_str().is_empty() => r.exists(),
        _ => true,
    }
}

/// Probe a folder: does the drive exist, can we write there, how much room is left.
pub fn inspect(path: &Path) -> StorageInfo {
    if let Err(message) = require_local(path) {
        return StorageInfo {
            path: path.to_string_lossy().into(), exists: false, drive_connected: false, writable: false,
            free_bytes: 0, total_bytes: 0, free_human: human(0), message: Some(message),
        };
    }
    let connected = drive_root_present(path);
    let exists = path.is_dir();
    let mut writable = false;
    let mut message = None;
    if !connected {
        message = Some(format!("The drive for this folder isn't connected ({}).", path.ancestors().last().map(|r| r.display().to_string()).unwrap_or_default()));
    } else if exists {
        let probe = path.join(format!(".rewind-write-test-{}", std::process::id()));
        match std::fs::write(&probe, b"ok") {
            Ok(_) => {
                writable = true;
                let _ = std::fs::remove_file(&probe);
            }
            Err(e) => message = Some(format!("Rewind can't write to this folder: {e}")),
        }
    } else {
        // Folder will be created on first save; make sure that can work.
        writable = std::fs::create_dir_all(path).is_ok();
        if !writable {
            message = Some("This folder doesn't exist and couldn't be created.".into());
        }
    }
    let free = if connected { free_bytes(path).unwrap_or(0) } else { 0 };
    let total = if connected { total_bytes(path).unwrap_or(0) } else { 0 };
    StorageInfo {
        path: path.to_string_lossy().into(),
        exists: path.is_dir(),
        drive_connected: connected,
        writable,
        free_bytes: free,
        total_bytes: total,
        free_human: human(free),
        message,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_sizes() {
        assert_eq!(human(0), "0 B");
        assert_eq!(human(1536), "1.5 KB");
        assert_eq!(human(5 * 1024 * 1024 * 1024), "5.0 GB");
    }

    #[test]
    fn rejects_remote_paths_before_access() {
        for path in [r"\\server\clips", r"\\?\UNC\server\clips", "https://example.invalid/clip.mp4"] {
            assert!(require_local(Path::new(path)).is_err());
        }
        assert!(require_local(Path::new(r"C:\Clips")).is_ok());
    }

    #[test]
    fn inspects_temp_dir() {
        let d = tempfile::tempdir().unwrap();
        let i = inspect(d.path());
        assert!(i.drive_connected && i.exists && i.writable);
        assert!(i.free_bytes > 0 && i.total_bytes >= i.free_bytes);
        // no leftover probe file
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 0);
    }

    #[test]
    fn creates_missing_subfolder_when_possible() {
        let d = tempfile::tempdir().unwrap();
        let sub = d.path().join("a").join("b");
        let i = inspect(&sub);
        assert!(i.writable);
    }
}
