//! "Start Rewind with Windows": one value in `HKCU\...\CurrentVersion\Run` that launches this exe quietly into the tray.
//!
//! The value is checked on every launch, not only when the switch is flipped, so a missing, stale (old install folder)
//! or Task-Manager-disabled entry is repaired instead of silently doing nothing.

/// What `sync` found / did, in words the Settings page can show. `None` = all good.
pub type Note = Option<String>;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APPROVED_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const VALUE_NAME: &str = "Rewind";

/// The exact command Windows should run at sign-in (path quoted so folders with spaces work).
pub fn command_for(exe: &std::path::Path) -> String {
    format!("\"{}\" --minimized", exe.display())
}

/// Make Windows' startup list match the `launch_at_startup` setting. Never panics; returns a note when the user
/// should know something.
pub fn sync(enabled: bool) -> Note {
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => return enabled.then(|| format!("Couldn't work out where Rewind is installed: {e}")),
    };
    if enabled && cfg!(debug_assertions) && std::env::var_os("REWIND_AUTOSTART_TEST").is_none() {
        // A development build lives in target\debug and needs the dev server; registering it would break at sign-in.
        tracing::info!("autostart: not registering a development build");
        return Some("This is a development build, which isn't registered to start with Windows. The installed version is.".into());
    }
    imp::sync(enabled, &command_for(&exe))
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, WIN32_ERROR};
    use windows::Win32::System::Registry::*;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn open(path: &str, write: bool) -> Result<Option<HKEY>, WIN32_ERROR> {
        let p = wide(path);
        let mut key = HKEY::default();
        let r = unsafe {
            if write {
                RegCreateKeyExW(HKEY_CURRENT_USER, PCWSTR(p.as_ptr()), None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_READ | KEY_WRITE, None, &mut key, None)
            } else {
                RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(p.as_ptr()), None, KEY_READ, &mut key)
            }
        };
        match r {
            WIN32_ERROR(0) => Ok(Some(key)),
            e if e == ERROR_FILE_NOT_FOUND => Ok(None),
            e => Err(e),
        }
    }

    fn get_bytes(key: HKEY) -> Option<Vec<u8>> {
        let name = wide(VALUE_NAME);
        let mut len = 0u32;
        unsafe {
            if RegQueryValueExW(key, PCWSTR(name.as_ptr()), None, None, None, Some(&mut len)).0 != 0 {
                return None;
            }
            let mut buf = vec![0u8; len as usize];
            if RegQueryValueExW(key, PCWSTR(name.as_ptr()), None, None, Some(buf.as_mut_ptr()), Some(&mut len)).0 != 0 {
                return None;
            }
            buf.truncate(len as usize);
            Some(buf)
        }
    }

    fn get_string(key: HKEY) -> Option<String> {
        let b = get_bytes(key)?;
        let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        Some(String::from_utf16_lossy(&w).trim_end_matches('\0').to_string())
    }

    fn set(key: HKEY, kind: REG_VALUE_TYPE, data: &[u8]) -> Result<(), WIN32_ERROR> {
        let name = wide(VALUE_NAME);
        let r = unsafe { RegSetValueExW(key, PCWSTR(name.as_ptr()), None, kind, Some(data)) };
        if r.0 == 0 { Ok(()) } else { Err(r) }
    }

    fn delete(key: HKEY) {
        let name = wide(VALUE_NAME);
        unsafe {
            let _ = RegDeleteValueW(key, PCWSTR(name.as_ptr()));
        }
    }

    /// Task Manager > Startup apps writes a 12-byte value here; first byte 2 (or 6) = enabled, 3 (or 7) = disabled.
    fn disabled_in_task_manager() -> bool {
        match open(APPROVED_KEY, false) {
            Ok(Some(k)) => {
                let v = get_bytes(k);
                unsafe {
                    let _ = RegCloseKey(k);
                }
                matches!(v.as_deref(), Some([b, ..]) if b & 1 == 1)
            }
            _ => false,
        }
    }

    fn mark_enabled_in_task_manager() {
        if let Ok(Some(k)) = open(APPROVED_KEY, true) {
            let _ = set(k, REG_BINARY, &[2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            unsafe {
                let _ = RegCloseKey(k);
            }
        }
    }

    pub fn sync(enabled: bool, want: &str) -> Note {
        let key = match open(RUN_KEY, true) {
            Ok(Some(k)) => k,
            Ok(None) => return None,
            Err(e) => {
                tracing::warn!("autostart: can't open the Run key: {e:?}");
                return Some(format!("Windows wouldn't let Rewind change its startup entry (error {}).", e.0));
            }
        };
        let have = get_string(key);
        let note = if enabled {
            if have.as_deref() == Some(want) {
                // Entry is right. If the user switched it off in Task Manager, Windows ignores it: say so.
                disabled_in_task_manager().then(|| "Windows has Rewind turned off under Task Manager > Startup apps. Turn it on there, or switch this off and on again.".to_string())
            } else {
                let data: Vec<u8> = wide(want).iter().flat_map(|c| c.to_le_bytes()).collect();
                match set(key, REG_SZ, &data) {
                    Ok(()) => {
                        mark_enabled_in_task_manager();
                        tracing::info!("autostart: registered {want} (was {have:?})");
                        None
                    }
                    Err(e) => {
                        tracing::warn!("autostart: couldn't write the Run value: {e:?}");
                        Some(format!("Windows wouldn't let Rewind add itself to startup (error {}).", e.0))
                    }
                }
            }
        } else {
            if have.is_some() {
                delete(key);
                tracing::info!("autostart: removed the startup entry");
            }
            None
        };
        unsafe {
            let _ = RegCloseKey(key);
        }
        note
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn sync(_enabled: bool, _want: &str) -> super::Note {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Touches the real registry (HKCU Run\Rewind), so it only runs when asked: `cargo test --lib -- --ignored autostart`.
    #[test]
    #[ignore]
    #[cfg(windows)]
    fn registers_repairs_and_removes_the_startup_entry() {
        std::env::set_var("REWIND_AUTOSTART_TEST", "1");
        let reg = || {
            let o = std::process::Command::new("reg").args(["query", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "/v", "Rewind"]).output().unwrap();
            o.status.success().then(|| String::from_utf8_lossy(&o.stdout).to_string())
        };
        assert!(reg().is_none(), "start from a clean registry");
        assert_eq!(sync(true), None);
        let v = reg().expect("entry written");
        assert!(v.contains("--minimized") && v.contains('"'), "{v}");
        // stale entry (old install folder) is repaired
        let _ = std::process::Command::new("reg").args(["add", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "/v", "Rewind", "/d", r"C:\Gone\old.exe", "/f"]).output();
        assert_eq!(sync(true), None);
        assert!(!reg().unwrap().contains("Gone"));
        assert_eq!(sync(false), None);
        assert!(reg().is_none(), "entry removed");
    }

    #[test]
    fn command_is_quoted_and_quiet() {
        let c = command_for(std::path::Path::new(r"C:\Users\Jo Smith\AppData\Local\Rewind\rewind.exe"));
        assert_eq!(c, r#""C:\Users\Jo Smith\AppData\Local\Rewind\rewind.exe" --minimized"#);
    }
}
