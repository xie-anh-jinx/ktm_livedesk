//! LiveDesk Tauri v2 application entry library.
//! Wires the Win32 `WorkerW` wallpaper engine, global desktop interaction bridge,
//! WASAPI loopback audio analyzer, Windows SMTC now-playing tracker, and System Tray.

mod audio;
mod autostart;
mod desktop_bridge;
mod smtc;
mod tray;
mod wallpaper;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{Manager, RunEvent};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let stop_flag = Arc::new(AtomicBool::new(false));
    let setup_stop = stop_flag.clone();
    let exit_stop = stop_flag.clone();

    let app = tauri::Builder::default()
        .setup(move |app| {
            let app_handle = app.handle().clone();

            if let Some(main_win) = app.get_webview_window("main") {
                if let Err(err) = wallpaper::attach_window(&main_win) {
                    eprintln!("[LiveDesk] Wallpaper attachment error: {err}");
                }
            }

            tray::setup_tray(&app_handle, setup_stop.clone())?;
            desktop_bridge::start(app_handle.clone(), setup_stop.clone());
            audio::start(app_handle.clone(), setup_stop.clone());
            smtc::start(app_handle, setup_stop);

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building LiveDesk Tauri application");

    app.run(move |_app_handle, event| {
        if let RunEvent::ExitRequested { .. } | RunEvent::Exit = event {
            exit_stop.store(true, Ordering::SeqCst);
            wallpaper::detach_and_refresh();
        }
    });
}
