//! System Tray setup and menu actions for LiveDesk.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::menu::{CheckMenuItemBuilder, MenuBuilder, MenuItemBuilder, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager};

use crate::{autostart, wallpaper};

pub fn setup_tray(app: &AppHandle, stop_flag: Arc<AtomicBool>) -> tauri::Result<()> {
    let paused = Arc::new(AtomicBool::new(false));

    let next_expr_item =
        MenuItemBuilder::with_id("next_expression", "Ganti Ekspresi Bot").build(app)?;
    let pause_item =
        MenuItemBuilder::with_id("toggle_pause", "Pause Animasi").build(app)?;
    let toggle_dock_item =
        MenuItemBuilder::with_id("toggle_dock", "Tampilkan / Sembunyikan Kontrol").build(app)?;
    let autostart_item = CheckMenuItemBuilder::with_id("autostart", "Start with Windows")
        .checked(autostart::is_enabled())
        .build(app)?;
    let restart_attach_item =
        MenuItemBuilder::with_id("restart_attachment", "Restart Wallpaper Attachment").build(app)?;
    let quit_item = MenuItemBuilder::with_id("quit", "Keluar").build(app)?;

    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;

    let menu = MenuBuilder::new(app)
        .items(&[
            &next_expr_item,
            &pause_item,
            &toggle_dock_item,
            &sep1,
            &autostart_item,
            &restart_attach_item,
            &sep2,
            &quit_item,
        ])
        .build()?;

    let pause_item_handle = pause_item.clone();
    let autostart_handle = autostart_item.clone();
    let paused_flag = paused.clone();

    let mut builder = TrayIconBuilder::with_id("livedesk-tray")
        .tooltip("LiveDesk — Reachy Mini")
        .menu(&menu)
        .show_menu_on_left_click(true);

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    builder
        .on_menu_event(move |app_handle, event| match event.id().as_ref() {
            "next_expression" => {
                let _ = app_handle.emit("tray-next-expression", ());
            }
            "toggle_pause" => {
                let now_paused = !paused_flag.load(Ordering::Relaxed);
                paused_flag.store(now_paused, Ordering::Relaxed);
                let label = if now_paused {
                    "Resume Animasi"
                } else {
                    "Pause Animasi"
                };
                let _ = pause_item_handle.set_text(label);
                let _ = app_handle.emit("tray-toggle-pause", now_paused);
            }
            "toggle_dock" => {
                let _ = app_handle.emit("tray-toggle-dock", ());
            }
            "autostart" => {
                let next_state = !autostart::is_enabled();
                if autostart::set_enabled(next_state).is_ok() {
                    let _ = autostart_handle.set_checked(next_state);
                } else {
                    let _ = autostart_handle.set_checked(autostart::is_enabled());
                }
            }
            "restart_attachment" => {
                if let Some(win) = app_handle.get_webview_window("main") {
                    let _ = wallpaper::attach_window(&win);
                }
            }
            "quit" => {
                stop_flag.store(true, Ordering::SeqCst);
                wallpaper::detach_and_refresh();
                app_handle.exit(0);
            }
            _ => {}
        })
        .build(app)?;

    Ok(())
}
