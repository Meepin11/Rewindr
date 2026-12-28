//! Opt-in release metadata only. There is no installer or asset handling here.
use semver::Version;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tauri::Emitter;
use tauri_plugin_notification::NotificationExt;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};

use crate::state::AppState;

// Change this one value when the public repository is finalized.
const REPOSITORY: &str = "Meepin11/Rewind";
const MAX_RESPONSE: usize = 2 * 1024 * 1024;
const OFFLINE: &str = "Couldn't reach GitHub. Check your connection and try again.";
const INVALID: &str = "GitHub returned an unreadable release list. Try again later.";

#[derive(Debug, Clone, Default, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Status {
    #[default]
    Idle,
    Checking,
    Current,
    Available { version: String, tag: String, notes: String },
    Unavailable { message: &'static str },
}

impl Status {
    fn begin(&mut self, allowed: bool) -> bool {
        if !allowed || matches!(self, Self::Checking) {
            return false;
        }
        *self = Self::Checking;
        true
    }
}

pub fn start(app: &Arc<AppState>, manual: bool) {
    let allowed = manual || app.settings.lock().app.check_updates_on_startup;
    if !app.updates.lock().begin(allowed) {
        return;
    }
    let _ = app.app.emit("state-changed", ());
    let worker = app.clone();
    let result = std::thread::Builder::new().name("rewind-updates".into()).spawn(move || {
        let status = check(fetch);
        if !manual && !worker.is_quitting() && worker.settings.lock().app.notifications {
            if let Status::Available { version, .. } = &status {
                let _ = worker.app.notification().builder()
                    .title(format!("Rewind {version} is available"))
                    .body("See Settings → Application for release notes.").show();
            }
        }
        *worker.updates.lock() = status;
        let _ = worker.app.emit("state-changed", ());
    });
    if result.is_err() {
        *app.updates.lock() = Status::Unavailable { message: "Couldn't start the update check. Try again." };
        let _ = app.app.emit("state-changed", ());
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    body: Option<String>,
}

fn check(fetch: impl FnOnce(&str) -> Result<(u32, Vec<u8>), &'static str>) -> Status {
    let path = format!("/repos/{REPOSITORY}/releases?per_page=30");
    let bytes = match fetch(&path) {
        Ok((200, bytes)) => bytes,
        Ok((404, _)) => return Status::Unavailable { message: "The Rewind repository isn't available on GitHub yet." },
        Ok((403 | 429, _)) => return Status::Unavailable { message: "GitHub declined the request or reached its rate limit. Try again later." },
        Ok(_) => return Status::Unavailable { message: "GitHub couldn't provide the releases. Try again later." },
        Err(message) => return Status::Unavailable { message },
    };
    let Ok(releases) = serde_json::from_slice::<Vec<Release>>(&bytes) else {
        return Status::Unavailable { message: INVALID };
    };
    let current = Version::parse(env!("CARGO_PKG_VERSION")).expect("Cargo package version");
    select(&current, releases)
}

fn select(current: &Version, releases: Vec<Release>) -> Status {
    let newest = releases.into_iter().filter_map(|release| {
        let tag = &release.tag_name;
        let version = Version::parse(tag.strip_prefix('v').unwrap_or(tag)).ok()?;
        if release.draft || (current.pre.is_empty() && (release.prerelease || !version.pre.is_empty())) {
            return None;
        }
        Some((version, release))
    }).max_by(|a, b| a.0.cmp_precedence(&b.0));
    let Some((version, release)) = newest else {
        return Status::Unavailable { message: "No compatible releases are published on GitHub yet." };
    };
    if !version.cmp_precedence(current).is_gt() {
        return Status::Current;
    }
    Status::Available {
        version: version.to_string(),
        tag: release.tag_name,
        notes: release.body.unwrap_or_default().chars().take(16_000).collect(),
    }
}

// Never use URLs from GitHub's response or the webview. Only a validated
// SemVer tag from the last successful check can be appended to this path.
fn release_page(status: &Status) -> Option<String> {
    let Status::Available { tag, .. } = status else { return None };
    Version::parse(tag.strip_prefix('v').unwrap_or(tag)).ok()?;
    Some(format!("https://github.com/{REPOSITORY}/releases/tag/{tag}"))
}

pub fn open(status: &Status) -> Result<(), String> {
    let page = release_page(status).ok_or("No release page is available.")?;
    let result = unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(page), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL)
    };
    if result.0 as isize <= 32 {
        return Err("Couldn't open the release page in your browser.".into());
    }
    Ok(())
}

struct Handle(*mut std::ffi::c_void);

impl Handle {
    fn new(raw: *mut std::ffi::c_void) -> Result<Self, &'static str> {
        if raw.is_null() { Err(OFFLINE) } else { Ok(Self(raw)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

// A fresh WinHTTP session with a constant user agent and no credentials,
// cookies, redirects, request body or machine-specific headers.
fn fetch(path: &str) -> Result<(u32, Vec<u8>), &'static str> {
    unsafe {
        let session = Handle::new(WinHttpOpen(w!("Rewind"), WINHTTP_ACCESS_TYPE_NO_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, 4000, 4000, 4000, 6000).map_err(|_| OFFLINE)?;
        let server = Handle::new(WinHttpConnect(session.0, w!("api.github.com"), 443, 0))?;
        let request = Handle::new(WinHttpOpenRequest(server.0, w!("GET"), &HSTRING::from(path),
            PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE))?;
        let disabled = WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
        WinHttpSetOption(Some(request.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&disabled.to_ne_bytes())).map_err(|_| OFFLINE)?;
        let headers: Vec<u16> = "Accept: application/vnd.github+json\r\n".encode_utf16().collect();
        WinHttpSendRequest(request.0, Some(&headers), None, 0, 0, 0).map_err(|_| OFFLINE)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(|_| OFFLINE)?;
        let mut code = 0u32;
        let mut size = 4;
        WinHttpQueryHeaders(request.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(), Some((&mut code as *mut u32).cast()), &mut size, std::ptr::null_mut()).map_err(|_| INVALID)?;
        let mut bytes = Vec::new();
        if code == 200 {
            let mut buffer = [0u8; 8192];
            loop {
                let mut count = 0;
                WinHttpReadData(request.0, buffer.as_mut_ptr().cast(), buffer.len() as u32, &mut count).map_err(|_| OFFLINE)?;
                if count == 0 { break; }
                if bytes.len() + count as usize > MAX_RESPONSE { return Err(INVALID); }
                bytes.extend_from_slice(&buffer[..count as usize]);
            }
        }
        Ok((code, bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock(body: &str) -> Status {
        check(|path| {
            assert_eq!(path, format!("/repos/{REPOSITORY}/releases?per_page=30"));
            Ok((200, body.as_bytes().to_vec()))
        })
    }

    #[test]
    fn updates_require_consent_and_coalesce_checks() {
        let mut state = Status::default();
        let old: crate::settings::Settings = serde_json::from_str(r#"{"app":{"launchAtStartup":true}}"#).unwrap();
        assert!(!state.begin(old.app.check_updates_on_startup));
        assert!(matches!(state, Status::Idle));
        assert!(state.begin(true));
        assert!(!state.begin(true));
        let enabled: crate::settings::Settings = serde_json::from_str(r#"{"app":{"checkUpdatesOnStartup":true}}"#).unwrap();
        let mut next = Status::default();
        assert!(next.begin(enabled.app.check_updates_on_startup));
    }

    #[test]
    fn updates_choose_highest_semver_and_ignore_external_links() {
        let status = mock(r#"[
            {"tag_name":"v1.0.4-beta.9","draft":false,"prerelease":true},
            {"tag_name":"v1.0.4-beta.10","draft":false,"prerelease":true,"body":"<b>Notes</b>","html_url":"https://example.invalid/"},
            {"tag_name":"9.0.0","draft":true,"prerelease":false},
            {"tag_name":"v99.0.0/../../other","draft":false,"prerelease":false}
        ]"#);
        assert!(matches!(&status, Status::Available {version, notes, ..} if version == "1.0.4-beta.10" && notes == "<b>Notes</b>"));
        assert_eq!(release_page(&status), Some(format!("https://github.com/{REPOSITORY}/releases/tag/v1.0.4-beta.10")));
        assert!(release_page(&Status::Current).is_none());
    }

    #[test]
    fn updates_stable_ignores_prereleases_and_build_metadata() {
        let current = Version::parse("1.0.4").unwrap();
        let releases = serde_json::from_str(r#"[
            {"tag_name":"1.1.0-rc.1","draft":false,"prerelease":false},
            {"tag_name":"1.0.5","draft":false,"prerelease":true},
            {"tag_name":"1.0.4+new","draft":false,"prerelease":false}
        ]"#).unwrap();
        assert!(matches!(select(&current, releases), Status::Current));
        assert!(matches!(mock(r#"[{"tag_name":"1.0.4","draft":false,"prerelease":false,"body":null}]"#), Status::Available { .. }));
    }

    #[test]
    fn updates_handle_offline_missing_empty_and_api_errors() {
        for code in [301, 403, 404, 429, 500] {
            let status = check(|_| Ok((code, Vec::new())));
            assert!(matches!(status, Status::Unavailable { .. }));
            assert!(release_page(&status).is_none());
        }
        assert!(matches!(check(|_| Err(OFFLINE)), Status::Unavailable { message: OFFLINE }));
        for body in ["[]", "invalid", "{}", r#"[{"tag_name":"bad","draft":false,"prerelease":false}]"#] {
            assert!(matches!(mock(body), Status::Unavailable { .. }));
        }
    }
}
