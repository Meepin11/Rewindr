//! System tray: status indicator, pause/resume, quick-save, open, quit.

use crate::recorder::RecState;
use crate::state::AppState;
use parking_lot::Mutex;
use std::sync::Arc;
use tauri::image::Image;
use tauri::menu::{MenuBuilder, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

static LAST_SIG: Mutex<String> = Mutex::new(String::new());
const ICON_PNG: &[u8] = include_bytes!("../icons/32x32.png");

fn dot_color(state: RecState) -> (u8, u8, u8) {
    match state {
        RecState::Recording => (34, 197, 94),
        RecState::Starting | RecState::Recovering => (245, 158, 11),
        RecState::Paused => (96, 165, 250),
        RecState::Error => (239, 68, 68),
        RecState::Idle => (148, 163, 184),
    }
}

/// App icon with a small status dot in the bottom-right corner.
fn icon_for(state: RecState) -> Option<Image<'static>> {
    let base = Image::from_bytes(ICON_PNG).ok()?;
    let (w, h) = (base.width() as i32, base.height() as i32);
    let mut px = base.rgba().to_vec();
    let (r, g, b) = dot_color(state);
    let radius = (w.min(h) as f32 * 0.22).max(4.0);
    let (cx, cy) = (w as f32 - radius - 1.0, h as f32 - radius - 1.0);
    for y in 0..h {
        for x in 0..w {
            let d = (((x as f32 + 0.5) - cx).powi(2) + ((y as f32 + 0.5) - cy).powi(2)).sqrt();
            let i = ((y * w + x) * 4) as usize;
            if d <= radius + 1.2 && d > radius - 0.5 {
                px[i..i + 4].copy_from_slice(&[255, 255, 255, 255]); // white ring for contrast
            }
            if d <= radius - 0.5 {
                px[i..i + 4].copy_from_slice(&[r, g, b, 255]);
            }
        }
    }
    Some(Image::new_owned(px, w as u32, h as u32))
}

fn status_text(state: &Arc<AppState>) -> String {
    let st = state.recorder.status();
    match st.state {
        RecState::Recording => format!("Recording  ·  {}s buffered", st.buffered_seconds.round() as i64),
        RecState::Paused => "Paused".into(),
        RecState::Idle => "Recording is off".into(),
        RecState::Starting => "Starting...".into(),
        RecState::Recovering => "Recovering capture...".into(),
        RecState::Error => "Problem: see Rewind".into(),
    }
}

fn build_menu(app: &AppHandle, state: &Arc<AppState>) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    let s = state.settings.lock().clone();
    let st = state.recorder.status();
    let status = MenuItem::with_id(app, "status", status_text(state), false, None::<&str>)?;
    let open = MenuItem::with_id(app, "open", "Open Rewind", true, None::<&str>)?;
    let pause_label = if state.recorder.is_paused() { "Resume recording" } else { "Pause recording" };
    let can_toggle = state.recorder.is_running() || st.state == RecState::Paused;
    let pause = MenuItem::with_id(app, "pause", pause_label, can_toggle, None::<&str>)?;
    let folder = MenuItem::with_id(app, "folder", "Open clips folder", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Rewind", true, None::<&str>)?;
    let mut mb = MenuBuilder::new(app).item(&status).separator().item(&open);
    for h in s.hotkeys.iter().filter(|h| h.enabled).take(8) {
        let label = if h.accelerator.is_empty() {
            format!("Save {}", h.label.to_lowercase())
        } else {
            format!("Save {}   ({})", h.label.to_lowercase(), h.accelerator)
        };
        let enabled = st.state == RecState::Recording;
        let it = MenuItem::with_id(app, format!("save:{}", h.id), label, enabled, None::<&str>)?;
        mb = mb.item(&it);
    }
    mb.item(&PredefinedMenuItem::separator(app)?).item(&pause).item(&folder).separator().item(&quit).build()
}

pub fn build(app: &AppHandle, state: &Arc<AppState>) -> tauri::Result<()> {
    let menu = build_menu(app, state)?;
    let st = state.clone();
    let mut b = TrayIconBuilder::with_id("main")
        .tooltip("Rewind")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, ev| {
            let id = ev.id().as_ref().to_string();
            match id.as_str() {
                "open" => show_main(app),
                "pause" => st.toggle_pause(),
                "folder" => {
                    let s = st.settings.lock().clone();
                    let dir = st.save_dir(&s);
                    let _ = std::fs::create_dir_all(&dir);
                    let _ = std::process::Command::new("explorer").arg(dir).spawn();
                }
                "quit" => {
                    st.shutdown();
                    app.exit(0);
                }
                other => {
                    if let Some(hid) = other.strip_prefix("save:") {
                        st.trigger_clip(hid);
                    }
                }
            }
        })
        .on_tray_icon_event(|tray, ev| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                show_main(tray.app_handle());
            }
        });
    if let Some(icon) = icon_for(state.recorder.status().state) {
        b = b.icon(icon);
    }
    b.build(app)?;
    Ok(())
}

fn set_window_icon(w: &tauri::WebviewWindow) {
    if let Ok(img) = Image::from_bytes(include_bytes!("../icons/128x128.png")) {
        let _ = w.set_icon(img);
    }
}

/// Show the main window, creating it again if it was closed to free memory.
pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        set_window_icon(&w);
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
        let _ = w.emit("ui-idle", false);
        return;
    }
    let Some(cfg) = app.config().app.windows.first().cloned() else { return };
    match tauri::WebviewWindowBuilder::from_config(app, &cfg).and_then(|b| b.build()) {
        Ok(w) => {
            set_window_icon(&w);
            let _ = w.show();
            let _ = w.set_focus();
        }
        Err(e) => tracing::error!("could not open the Rewind window: {e}"),
    }
}

/// Refresh icon, tooltip and menu (only when something visible changed).
pub fn update(state: &Arc<AppState>) {
    let app = &state.app;
    let Some(tray) = app.tray_by_id("main") else { return };
    let st = state.recorder.status();
    let s = state.settings.lock().clone();
    let sig = format!(
        "{:?}|{}|{}|{}",
        st.state,
        state.recorder.is_paused(),
        s.hotkeys.iter().map(|h| format!("{}{}{}{}", h.id, h.label, h.accelerator, h.enabled)).collect::<String>(),
        (st.buffered_seconds / 10.0) as i64
    );
    {
        let mut last = LAST_SIG.lock();
        if *last == sig {
            return;
        }
        *last = sig;
    }
    if let Some(icon) = icon_for(st.state) {
        let _ = tray.set_icon(Some(icon));
    }
    let _ = tray.set_tooltip(Some(format!("Rewind - {}", status_text(state))));
    if let Ok(menu) = build_menu(app, state) {
        let _ = tray.set_menu(Some(menu));
    }
}
