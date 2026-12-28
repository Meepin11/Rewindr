pub mod audio;
pub mod autostart;
pub mod clips;
pub mod commands;
mod favorites;
pub mod ffmpeg;
pub mod games;
pub mod gpuscale;
mod hdr;
mod hotkeys;
pub mod library;
pub mod monitors;
pub mod naming;
pub mod pipeline;
pub mod recorder;
pub mod settings;
pub mod state;
pub mod retention;
pub mod sound;
pub mod storage;
pub mod timeline;
pub mod voice;
pub mod tray;
mod updates;
#[cfg(windows)]
mod windows_shutdown;

use state::AppState;
use std::sync::{Arc, OnceLock};
use tauri::{Emitter, Manager, RunEvent, WindowEvent};

static LOG_GUARD: OnceLock<tracing_appender::non_blocking::WorkerGuard> = OnceLock::new();

fn init_logging(dir: &std::path::Path) {
    let _ = std::fs::create_dir_all(dir);
    prune_old_logs(dir);
    let appender = tracing_appender::rolling::daily(dir, "rewind.log");
    let (nb, guard) = tracing_appender::non_blocking(appender);
    let _ = LOG_GUARD.set(guard);
    let _ = tracing_subscriber::fmt()
        .with_writer(nb)
        .with_ansi(false)
        .with_max_level(tracing::Level::INFO)
        .try_init();
    std::panic::set_hook(Box::new(|info| {
        tracing::error!("PANIC: {info}");
    }));
}

/// Keep roughly two weeks of logs.
fn prune_old_logs(dir: &std::path::Path) {
    let cutoff = std::time::SystemTime::now() - std::time::Duration::from_secs(14 * 86400);
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with("rewind.log") {
                if let Ok(m) = e.metadata().and_then(|m| m.modified()) {
                    if m < cutoff {
                        let _ = std::fs::remove_file(e.path());
                    }
                }
            }
        }
    }
}

pub fn run() {
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            tray::show_main(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .setup(|app| {
            let handle = app.handle().clone();
            let log_dir = handle.path().app_log_dir().unwrap_or_else(|_| std::env::temp_dir().join("rewind-logs"));
            init_logging(&log_dir);
            tracing::info!("Rewind {} starting", env!("CARGO_PKG_VERSION"));

            let state: Arc<AppState> = AppState::new(&handle)?;
            app.manage(state.clone());
            tray::build(&handle, &state)?;
            state.boot();
            updates::start(&state, false);

            // Opening Rewind yourself always shows the window. Only the automatic launch at Windows sign-in
            // (which passes --minimized) stays in the tray, and only if "Start minimized" is on.
            let at_sign_in = std::env::args().any(|a| a == "--minimized");
            let start_minimized = state.settings.lock().app.start_minimized;
            if !(at_sign_in && start_minimized) {
                tray::show_main(&handle);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Minimizing also idles the UI so nothing animates or polls while you can't see it.
            if let WindowEvent::Resized(_) = event {
                if window.label() == "main" {
                    let _ = window.emit("ui-idle", window.is_minimized().unwrap_or(false) || !window.is_visible().unwrap_or(true));
                }
            }
            if let WindowEvent::CloseRequested { .. } = event {
                if window.label() == "main" {
                    let state = window.app_handle().state::<Arc<AppState>>();
                    if !state.settings.lock().app.close_to_tray {
                        state.shutdown(); // closing the window quits
                    }
                    // Otherwise the window is destroyed (freeing its browser memory) while recording continues;
                    // the app stays alive because ExitRequested is vetoed below, and the tray recreates it.
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_snapshot,
            commands::check_updates,
            commands::open_update_release,
            commands::save_settings,
            commands::validate_settings,
            commands::storage_info,
            commands::normalize_hotkey,
            commands::trigger_clip,
            commands::toggle_pause,
            commands::switch_monitor,
            commands::list_audio_devices,
            commands::audio_levels,
            commands::set_mute,
            commands::monitor_preview,
            commands::library_query,
            commands::library_games,
            commands::library_rescan,
            commands::reveal_in_explorer,
            commands::open_folder,
            commands::clip_rename,
            commands::clip_delete,
            commands::clips_delete,
            commands::cleanup_preview,
            commands::cleanup_now,
            commands::import_clip_sound,
            commands::play_clip_sound,
            commands::make_playable,
            commands::clip_trim,
            commands::favorite_ids,
            commands::clip_favorite,
            commands::diagnostics,
            commands::open_logs,
            commands::quit_app,
            commands::complete_setup,
            commands::default_save_dir,
        ]);

    #[cfg(windows)]
    windows_shutdown::configure();
    let app = builder.build(tauri::generate_context!()).expect("error while building Rewind");
    app.run(|handle, event| match event {
        RunEvent::ExitRequested { code, api, .. } => {
            // code == None means "the last window closed": keep running in the tray.
            if code.is_none() {
                if let Some(st) = handle.try_state::<Arc<AppState>>() {
                    if !st.is_quitting() {
                        api.prevent_exit();
                    }
                }
            }
        }
        RunEvent::Exit => {
            if let Some(st) = handle.try_state::<Arc<AppState>>() {
                st.shutdown();
            }
        }
        _ => {}
    });
}
