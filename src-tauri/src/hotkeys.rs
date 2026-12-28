//! Windows normally posts WM_HOTKEY. Some foreground apps can prevent delivery.
//! Only sample explicitly registered bindings. No keyboard hook, raw input
//! stream, input injection, or access to the foreground process is needed.

use crate::state::HotkeyAction;
use parking_lot::Mutex;
use std::time::{Duration, Instant};
use tauri_plugin_global_shortcut::{Modifiers, Shortcut};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub struct Binding {
    pub id: String,
    pub key: String,
    pub action: HotkeyAction,
    pub shortcut: Shortcut,
    vk: Option<VIRTUAL_KEY>,
    press: Mutex<Press>,
}

impl Binding {
    pub fn new(id: String, key: String, action: HotkeyAction, shortcut: Shortcut) -> Self {
        let vk = key.rsplit('+').next().and_then(virtual_key);
        let pressed = vk.is_some_and(down);
        Self { id, key, action, shortcut, vk, press: Mutex::new(Press { held: pressed, ..Default::default() }) }
    }

    pub fn native_press(&self) -> bool {
        let mut press = self.press.lock();
        press.native(self.vk.is_some_and(down), Instant::now())
    }

    pub fn sample(&self) -> bool {
        let Some(vk) = self.vk else { return false };
        let mut press = self.press.lock();
        let held = down(vk);
        let matched = held && !press.held && modifiers() == self.shortcut.mods;
        press.sample(held, matched, Instant::now())
    }
}

// The native event can arrive before or after the sampled edge. Keep one
// action per press, even if the message arrives just after key release.
#[derive(Default)]
struct Press {
    held: bool,
    fallback: Option<Instant>,
}

impl Press {
    fn native(&mut self, down: bool, now: Instant) -> bool {
        self.held = down;
        !self.fallback.take().is_some_and(|t| now.duration_since(t) < Duration::from_millis(120))
    }

    fn sample(&mut self, down: bool, matched: bool, now: Instant) -> bool {
        let rising = down && !self.held;
        self.held = down;
        if rising && matched {
            self.fallback = Some(now);
            return true;
        }
        false
    }
}

fn down(vk: VIRTUAL_KEY) -> bool {
    // Only the high bit indicates the current state. The low bit is shared
    // across applications and is unreliable for detecting a fresh press.
    unsafe { GetAsyncKeyState(vk.0.into()) < 0 }
}

fn modifiers() -> Modifiers {
    let mut mods = Modifiers::empty();
    mods.set(Modifiers::ALT, down(VK_MENU));
    mods.set(Modifiers::CONTROL, down(VK_CONTROL));
    mods.set(Modifiers::SHIFT, down(VK_SHIFT));
    mods.set(Modifiers::SUPER, down(VK_LWIN) || down(VK_RWIN));
    mods
}

// The settings normalizer supplies canonical names. Keep unsupported names
// on the native path only, rather than guessing a different key.
fn virtual_key(key: &str) -> Option<VIRTUAL_KEY> {
    match key.as_bytes() {
        [c] if c.is_ascii_uppercase() || c.is_ascii_digit() => return Some(VIRTUAL_KEY((*c).into())),
        [b'N', b'u', b'm', n] if n.is_ascii_digit() => return Some(VIRTUAL_KEY(VK_NUMPAD0.0 + u16::from(n - b'0'))),
        _ => {}
    }
    if let Some(n) = key.strip_prefix('F').and_then(|s| s.parse::<u16>().ok()) {
        return (1..=24).contains(&n).then(|| VIRTUAL_KEY(VK_F1.0 + n - 1));
    }
    Some(match key {
        "Space" => VK_SPACE,
        "Tab" => VK_TAB,
        "Enter" => VK_RETURN,
        "Escape" => VK_ESCAPE,
        "Backspace" => VK_BACK,
        "Delete" => VK_DELETE,
        "Insert" => VK_INSERT,
        "Home" => VK_HOME,
        "End" => VK_END,
        "Pageup" => VK_PRIOR,
        "Pagedown" => VK_NEXT,
        "Up" => VK_UP,
        "Down" => VK_DOWN,
        "Left" => VK_LEFT,
        "Right" => VK_RIGHT,
        "Printscreen" => VK_SNAPSHOT,
        "Scrolllock" => VK_SCROLL,
        "Pause" => VK_PAUSE,
        "Numlock" => VK_NUMLOCK,
        "Capslock" => VK_CAPITAL,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_native_and_sample_are_one_press_in_either_order() {
        let now = Instant::now();
        let mut press = Press::default();
        assert!(press.native(true, now));
        assert!(!press.sample(true, true, now));
        assert!(!press.sample(false, false, now));
        assert!(press.sample(true, true, now));
        assert!(!press.sample(true, true, now));
        assert!(!press.sample(false, false, now));
        assert!(!press.native(false, now + Duration::from_millis(20)));
        assert!(press.native(true, now + Duration::from_millis(30)));
    }

    #[test]
    fn hotkey_sampling_requires_fresh_matching_edge() {
        let now = Instant::now();
        let mut press = Press::default();
        assert!(!press.sample(true, false, now));
        assert!(!press.sample(true, true, now));
        assert!(!press.sample(false, false, now));
        assert!(press.sample(true, true, now));
        assert!(!press.sample(true, true, now + Duration::from_secs(1)));
        assert!(!press.sample(false, false, now + Duration::from_secs(1)));
        assert!(press.sample(true, true, now + Duration::from_secs(2)));
    }

    #[test]
    fn hotkey_virtual_keys_cover_custom_and_default_bindings() {
        for (key, vk) in [("F8", VK_F8), ("F9", VK_F9), ("F24", VK_F24), ("A", VK_A),
                          ("9", VK_9), ("Num8", VK_NUMPAD8), ("Pageup", VK_PRIOR)] {
            assert_eq!(virtual_key(key), Some(vk));
        }
        assert_eq!(virtual_key("F25"), None);
        assert_eq!(virtual_key("Foo"), None);
    }
}
