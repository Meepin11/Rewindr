//! Game detection: which application is the player actually using right now?
//!
//! Rules (documented for the user in the Settings page):
//! 1. Only the FOREGROUND window counts. A game running in the background is ignored.
//! 2. An app is a "game" if its exe is in the editable name list (built-in + user overrides),
//!    or it lives in a known game-library folder (Steam, Epic, Riot, GOG, Xbox...), or it is a
//!    full-screen window that isn't a known non-game app.
//! 3. Naming policy "recent" (default): if you alt-tab away from a game just before pressing the
//!    hotkey, the clip still goes in the game's folder (within `recent_seconds`).
//!    Policy "foreground": strictly whatever is in front when you press the hotkey.
//! 4. Otherwise the clip goes under "Desktop".

use crate::settings::GameSettings;
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub struct Observation {
    pub exe_name: String,
    pub exe_path: String,
    pub display_name: String,
    pub is_game: bool,
    pub fullscreen: bool,
    pub elevated: Option<bool>,
    pub monitor_id: Option<String>,
    pub at_ms: i64,
}

/// Built-in exe -> display name. Users can add/override any entry in Settings.
pub fn builtin_names() -> BTreeMap<&'static str, &'static str> {
    [
        ("leagueclient.exe", "League of Legends"),
        ("league of legends.exe", "League of Legends"),
        ("valorant-win64-shipping.exe", "VALORANT"),
        ("valorant.exe", "VALORANT"),
        ("minecraft.exe", "Minecraft"),
        ("minecraftlauncher.exe", "Minecraft"),
        ("cs2.exe", "Counter-Strike 2"),
        ("csgo.exe", "Counter-Strike"),
        ("dota2.exe", "Dota 2"),
        ("fortniteclient-win64-shipping.exe", "Fortnite"),
        ("r5apex.exe", "Apex Legends"),
        ("r5apex_dx12.exe", "Apex Legends"),
        ("overwatch.exe", "Overwatch 2"),
        ("rocketleague.exe", "Rocket League"),
        ("gta5.exe", "Grand Theft Auto V"),
        ("gta5_enhanced.exe", "Grand Theft Auto V"),
        ("rdr2.exe", "Red Dead Redemption 2"),
        ("eldenring.exe", "Elden Ring"),
        ("cyberpunk2077.exe", "Cyberpunk 2077"),
        ("witcher3.exe", "The Witcher 3"),
        ("rainbowsix.exe", "Rainbow Six Siege"),
        ("rainbowsix_vulkan.exe", "Rainbow Six Siege"),
        ("destiny2.exe", "Destiny 2"),
        ("cod.exe", "Call of Duty"),
        ("modernwarfare.exe", "Call of Duty"),
        ("warzone.exe", "Call of Duty"),
        ("bf2042.exe", "Battlefield 2042"),
        ("pubg.exe", "PUBG"),
        ("tslgame.exe", "PUBG"),
        ("robloxplayerbeta.exe", "Roblox"),
        ("genshinimpact.exe", "Genshin Impact"),
        ("hogwartslegacy.exe", "Hogwarts Legacy"),
        ("helldivers2.exe", "Helldivers 2"),
        ("palworld-win64-shipping.exe", "Palworld"),
        ("baldursgate3.exe", "Baldur's Gate 3"),
        ("bg3.exe", "Baldur's Gate 3"),
        ("bg3_dx11.exe", "Baldur's Gate 3"),
        ("stardew valley.exe", "Stardew Valley"),
        ("terraria.exe", "Terraria"),
        ("among us.exe", "Among Us"),
        ("fallguys_client_game.exe", "Fall Guys"),
        ("sekiro.exe", "Sekiro"),
        ("darksoulsiii.exe", "Dark Souls III"),
        ("hades.exe", "Hades"),
        ("hades2.exe", "Hades II"),
        ("eurotrucksimulator2.exe", "Euro Truck Simulator 2"),
        ("wowclassic.exe", "World of Warcraft"),
        ("wow.exe", "World of Warcraft"),
        ("ffxiv_dx11.exe", "Final Fantasy XIV"),
        ("gw2-64.exe", "Guild Wars 2"),
        ("deadbydaylight-win64-shipping.exe", "Dead by Daylight"),
        ("marvelrivals_launcher.exe", "Marvel Rivals"),
        ("marvel-win64-shipping.exe", "Marvel Rivals"),
        ("thefinals.exe", "THE FINALS"),
        ("tarkov.exe", "Escape from Tarkov"),
        ("escapefromtarkov.exe", "Escape from Tarkov"),
    ]
    .into_iter()
    .collect()
}

/// Apps that are never games even if they're full-screen.
const NEVER_GAMES: &[&str] = &[
    "explorer.exe", "chrome.exe", "msedge.exe", "firefox.exe", "brave.exe", "opera.exe", "vivaldi.exe",
    "code.exe", "devenv.exe", "powershell.exe", "pwsh.exe", "cmd.exe", "windowsterminal.exe", "wt.exe",
    "slack.exe", "discord.exe", "teams.exe", "ms-teams.exe", "zoom.exe", "spotify.exe", "obs64.exe",
    "vlc.exe", "mpv.exe", "winword.exe", "excel.exe", "powerpnt.exe", "outlook.exe", "notepad.exe",
    "applicationframehost.exe", "searchhost.exe", "startmenuexperiencehost.exe", "shellexperiencehost.exe",
    "lockapp.exe", "rewind.exe", "steam.exe", "steamwebhelper.exe", "epicgameslauncher.exe", "battle.net.exe",
    "taskmgr.exe", "mmc.exe", "claude.exe", "medal.exe",
];

const LIBRARY_MARKERS: &[&str] = &[
    "\\steamapps\\common\\", "\\epic games\\", "\\riot games\\", "\\gog galaxy\\games\\", "\\gog games\\",
    "\\xboxgames\\", "\\ubisoft game launcher\\games\\", "\\origin games\\", "\\ea games\\",
    "\\battle.net\\", "\\blizzard", "\\rockstar games\\", "\\games\\",
];

/// Decide whether an exe is a game and what to call it. Pure function.
pub fn classify(
    exe_path: &str,
    version_name: Option<&str>,
    fullscreen: bool,
    cfg: &GameSettings,
) -> Option<(String, bool)> {
    let exe_name = Path::new(exe_path)
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if exe_name.is_empty() {
        return None;
    }
    if cfg.ignored.iter().any(|i| i.eq_ignore_ascii_case(&exe_name)) {
        return None;
    }
    // 1. User override beats everything.
    if let Some(n) = cfg.overrides.get(&exe_name) {
        return Some((n.clone(), true));
    }
    // 2. Built-in list.
    if let Some(n) = builtin_names().get(exe_name.as_str()) {
        return Some((n.to_string(), true));
    }
    if NEVER_GAMES.contains(&exe_name.as_str()) {
        return None;
    }
    let lower_path = exe_path.to_lowercase();
    let in_library = LIBRARY_MARKERS.iter().any(|m| lower_path.contains(m));
    if in_library || fullscreen {
        let stem = Path::new(exe_path).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let name = version_name
            .map(|s| s.trim())
            .filter(|s| !s.is_empty() && s.len() < 60)
            .map(String::from)
            .unwrap_or_else(|| prettify(&stem));
        return Some((name, true));
    }
    None
}

fn prettify(stem: &str) -> String {
    let s = stem.replace(['_', '-'], " ");
    let s = s.trim_end_matches("Win64 Shipping").trim_end_matches("Shipping").trim();
    s.split_whitespace()
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Choose the folder/game name for a clip pressed at `now_ms`.
pub fn pick_name(
    policy: &str,
    recent_seconds: u32,
    foreground: Option<&Observation>,
    last_game: Option<&Observation>,
    now_ms: i64,
) -> String {
    if let Some(fg) = foreground {
        if fg.is_game {
            return fg.display_name.clone();
        }
    }
    if policy == "recent" {
        if let Some(g) = last_game {
            if now_ms - g.at_ms <= recent_seconds as i64 * 1000 {
                return g.display_name.clone();
            }
        }
    }
    "Desktop".into()
}

pub struct GameDetector {
    foreground: Mutex<Option<Observation>>,
    last_game: Mutex<Option<Observation>>,
    stop: Arc<AtomicBool>,
}

impl GameDetector {
    pub fn new() -> Arc<Self> {
        Arc::new(Self { foreground: Mutex::new(None), last_game: Mutex::new(None), stop: Arc::new(AtomicBool::new(false)) })
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    pub fn current(&self) -> Option<Observation> {
        self.foreground.lock().clone()
    }

    pub fn last_game(&self) -> Option<Observation> {
        self.last_game.lock().clone()
    }

    pub fn name_for_press(&self, cfg: &GameSettings, now_ms: i64) -> String {
        // Re-sample right now: the poller may be up to 1 s stale.
        self.sample(cfg);
        pick_name(&cfg.naming_policy, cfg.recent_seconds, self.foreground.lock().as_ref(), self.last_game.lock().as_ref(), now_ms)
    }

    pub fn sample(&self, cfg: &GameSettings) {
        let obs = win::foreground(cfg);
        if let Some(o) = &obs {
            if o.is_game {
                let mut last = self.last_game.lock();
                if !last.as_ref().is_some_and(|g| g.exe_name == o.exe_name && g.fullscreen == o.fullscreen && g.elevated == o.elevated) {
                    tracing::info!(
                        "hotkey context: game={} covers_screen={} game_elevated={:?} rewind_elevated={:?}",
                        o.exe_name, o.fullscreen, o.elevated, rewind_elevated()
                    );
                }
                *last = Some(o.clone());
            }
        }
        *self.foreground.lock() = obs;
    }

    /// Poll the foreground window about once a second.
    pub fn spawn_poller(self: &Arc<Self>, cfg: Arc<Mutex<GameSettings>>) {
        let me = self.clone();
        std::thread::Builder::new()
            .name("rewind-games".into())
            .spawn(move || {
                while !me.stop.load(Ordering::SeqCst) {
                    let c = cfg.lock().clone();
                    me.sample(&c);
                    std::thread::sleep(Duration::from_millis(1000));
                }
            })
            .ok();
    }
}

pub fn rewind_elevated() -> Option<bool> {
    win::process_elevated(unsafe { windows::Win32::System::Threading::GetCurrentProcess() })
}

mod win {
    use super::*;
    use crate::recorder::now_ms;
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, RECT};
    use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFOEXW, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::System::Threading::{
        OpenProcess, OpenProcessToken, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::*;

    // Access may be denied for protected games. Keep that distinct from a non-elevated token.
    pub(super) fn process_elevated(process: HANDLE) -> Option<bool> {
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
            let mut elevation = TOKEN_ELEVATION::default();
            let mut size = 0;
            let result = GetTokenInformation(
                token, TokenElevation, Some((&mut elevation as *mut TOKEN_ELEVATION).cast()),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32, &mut size,
            );
            let _ = CloseHandle(token);
            result.ok()?;
            Some(elevation.TokenIsElevated != 0)
        }
    }

    pub fn foreground(cfg: &GameSettings) -> Option<Observation> {
        unsafe {
            let hwnd: HWND = GetForegroundWindow();
            if hwnd.0.is_null() {
                return None;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 {
                return None;
            }
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
            let elevated = process_elevated(h);
            let _ = CloseHandle(h);
            if !ok {
                return None;
            }
            let path = String::from_utf16_lossy(&buf[..len as usize]);
            let exe_name = Path::new(&path).file_name()?.to_string_lossy().to_lowercase();
            let (monitor_id, fullscreen) = window_display(hwnd);
            let version_name = version_product_name(&path);
            let (display, is_game) = match super::classify(&path, version_name.as_deref(), fullscreen, cfg) {
                Some((n, g)) => (n, g),
                None => (version_name.unwrap_or_else(|| exe_name.clone()), false),
            };
            Some(Observation { exe_name, exe_path: path, display_name: display, is_game, fullscreen, elevated, monitor_id, at_ms: now_ms() })
        }
    }

    // A screen-sized window can be borderless or exclusive. Geometry alone cannot distinguish them.
    fn window_display(hwnd: HWND) -> (Option<String>, bool) {
        unsafe {
            let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFOEXW::default();
            mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
            if !GetMonitorInfoW(mon, &mut mi.monitorInfo).as_bool() {
                return (None, false);
            }
            let id = crate::monitors::wstr(&mi.szDevice);
            let mut r = RECT::default();
            let m = mi.monitorInfo.rcMonitor;
            let covers_screen = GetWindowRect(hwnd, &mut r).is_ok()
                && r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom;
            (Some(id), covers_screen)
        }
    }

    fn version_product_name(path: &str) -> Option<String> {
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
        unsafe {
            let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
            let size = GetFileVersionInfoSizeW(PCWSTR(wide.as_ptr()), None);
            if size == 0 {
                return None;
            }
            let mut data = vec![0u8; size as usize];
            GetFileVersionInfoW(PCWSTR(wide.as_ptr()), None, size, data.as_mut_ptr() as *mut _).ok()?;
            // Try common language/codepage blocks.
            for lang in ["040904B0", "040904E4", "000004B0", "04090000"] {
                for key in ["ProductName", "FileDescription"] {
                    let q: Vec<u16> = format!("\\StringFileInfo\\{lang}\\{key}").encode_utf16().chain(std::iter::once(0)).collect();
                    let mut p: *mut std::ffi::c_void = std::ptr::null_mut();
                    let mut l = 0u32;
                    if VerQueryValueW(data.as_ptr() as *const _, PCWSTR(q.as_ptr()), &mut p, &mut l).as_bool() && l > 1 && !p.is_null() {
                        let sl = std::slice::from_raw_parts(p as *const u16, l as usize);
                        let s = String::from_utf16_lossy(sl).trim_end_matches('\0').trim().to_string();
                        if !s.is_empty() {
                            return Some(s);
                        }
                    }
                }
            }
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> GameSettings {
        GameSettings::default()
    }
    fn obs(name: &str, game: bool, at: i64) -> Observation {
        Observation { exe_name: "x.exe".into(), exe_path: "C:\\x.exe".into(), display_name: name.into(), is_game: game, fullscreen: false, elevated: None, monitor_id: None, at_ms: at }
    }

    #[test]
    fn known_exe_gets_friendly_name() {
        let r = classify("C:\\Riot Games\\VALORANT\\live\\ShooterGame\\Binaries\\Win64\\VALORANT-Win64-Shipping.exe", None, false, &cfg()).unwrap();
        assert_eq!(r.0, "VALORANT");
        let r = classify("C:\\Games\\LoL\\League of Legends.exe", None, true, &cfg()).unwrap();
        assert_eq!(r.0, "League of Legends");
    }

    #[test]
    fn user_override_beats_builtin_and_ignore_list_wins() {
        let mut c = cfg();
        c.overrides.insert("cs2.exe".into(), "CS2 (Comp)".into());
        assert_eq!(classify("C:\\x\\cs2.exe", None, false, &c).unwrap().0, "CS2 (Comp)");
        c.ignored.push("cs2.exe".into());
        assert!(classify("C:\\x\\cs2.exe", None, false, &c).is_none());
    }

    #[test]
    fn library_folder_and_fullscreen_heuristics() {
        let r = classify("D:\\SteamLibrary\\steamapps\\common\\Hollow Knight\\hollow_knight.exe", Some("Hollow Knight"), false, &cfg()).unwrap();
        assert_eq!(r.0, "Hollow Knight");
        let r = classify("C:\\Users\\a\\Downloads\\mygame_v2.exe", None, true, &cfg()).unwrap();
        assert_eq!(r.0, "Mygame V2");
        // windowed unknown app => not a game
        assert!(classify("C:\\Users\\a\\Downloads\\mygame.exe", None, false, &cfg()).is_none());
    }

    #[test]
    fn browsers_and_desktop_apps_are_never_games_even_fullscreen() {
        assert!(classify("C:\\Program Files\\Google\\Chrome\\chrome.exe", None, true, &cfg()).is_none());
        assert!(classify("C:\\Windows\\explorer.exe", None, true, &cfg()).is_none());
    }

    #[test]
    fn background_game_is_ignored_under_foreground_policy() {
        let fg = obs("Chrome", false, 10_000);
        let last = obs("Minecraft", true, 9_000);
        assert_eq!(pick_name("foreground", 20, Some(&fg), Some(&last), 10_000), "Desktop");
    }

    #[test]
    fn recent_policy_files_clip_under_game_just_left() {
        let fg = obs("Discord", false, 20_000);
        let last = obs("Minecraft", true, 10_000);
        assert_eq!(pick_name("recent", 20, Some(&fg), Some(&last), 20_000), "Minecraft");
        // too long ago => Desktop
        assert_eq!(pick_name("recent", 5, Some(&fg), Some(&last), 20_000), "Desktop");
    }

    #[test]
    fn foreground_game_always_wins() {
        let fg = obs("VALORANT", true, 5);
        let last = obs("Minecraft", true, 0);
        assert_eq!(pick_name("recent", 20, Some(&fg), Some(&last), 5), "VALORANT");
        assert_eq!(pick_name("foreground", 20, Some(&fg), None, 5), "VALORANT");
        assert_eq!(pick_name("foreground", 20, None, None, 5), "Desktop");
    }
}
