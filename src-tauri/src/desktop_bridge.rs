//! Global desktop interaction bridge:
//! 1. ~60Hz normalized cursor tracking (`desktop-cursor`)
//! 2. Low-level mouse hook click detection when clicking on desktop area (`desktop-click`)
//! 3. System-wide idle detection via `GetLastInputInfo` (`desktop-idle`)

use serde::Serialize;

#[allow(dead_code)]
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CursorPayload {
    pub x: f64,
    pub y: f64,
}

#[allow(dead_code)]
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClickPayload {
    pub nx: f64,
    pub ny: f64,
}

#[allow(dead_code)]
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IdlePayload {
    pub idle_seconds: u64,
}

#[cfg(target_os = "windows")]
mod imp {
    use super::{ClickPayload, CursorPayload, IdlePayload};
    use crate::wallpaper::primary_monitor_rect;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{mpsc, OnceLock};
    use std::time::Duration;
    use tauri::{AppHandle, Emitter};
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GetClassNameW, GetCursorPos, GetMessageW, SetWindowsHookExW,
        UnhookWindowsHookEx, WindowFromPoint, MSG, MSLLHOOKSTRUCT, WH_MOUSE_LL, WM_LBUTTONDOWN,
    };

    static CLICK_TX: OnceLock<mpsc::SyncSender<POINT>> = OnceLock::new();

    fn is_desktop_window_class(hwnd: HWND) -> bool {
        let mut current = hwnd;
        for _ in 0..6 {
            if current.0.is_null() {
                break;
            }
            let mut buf = [0u16; 64];
            let len = unsafe { GetClassNameW(current, &mut buf) };
            if len > 0 {
                let class_name = String::from_utf16_lossy(&buf[..len as usize]);
                if matches!(
                    class_name.as_str(),
                    "Progman" | "WorkerW" | "SHELLDLL_DefView" | "SysListView32"
                ) {
                    return true;
                }
            }
            match unsafe { windows::Win32::UI::WindowsAndMessaging::GetParent(current) } {
                Ok(parent) if !parent.0.is_null() => current = parent,
                _ => break,
            }
        }
        false
    }

    unsafe extern "system" fn mouse_hook_proc(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if code >= 0 && wparam.0 as u32 == WM_LBUTTONDOWN {
            let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
            if let Some(tx) = CLICK_TX.get() {
                let _ = tx.try_send(info.pt);
            }
        }
        CallNextHookEx(None, code, wparam, lparam)
    }

    pub fn start(app: AppHandle, stop_flag: std::sync::Arc<AtomicBool>) {
        let (tx, rx) = mpsc::sync_channel::<POINT>(32);
        let _ = CLICK_TX.set(tx);

        // Thread 1: Cursor (~60Hz) + Global Idle (~2Hz) polling
        let app_poll = app.clone();
        let stop_poll = stop_flag.clone();
        std::thread::Builder::new()
            .name("livedesk-cursor-idle".into())
            .spawn(move || {
                let mut last_x = f64::NAN;
                let mut last_y = f64::NAN;
                let mut tick_counter: u32 = 0;

                while !stop_poll.load(Ordering::Relaxed) {
                    let rect = primary_monitor_rect();
                    let width = (rect.right - rect.left).max(1) as f64;
                    let height = (rect.bottom - rect.top).max(1) as f64;

                    let mut pt = POINT::default();
                    if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                        let nx = (((pt.x - rect.left) as f64 / width) * 2.0 - 1.0).clamp(-1.0, 1.0);
                        let ny = (((pt.y - rect.top) as f64 / height) * 2.0 - 1.0).clamp(-1.0, 1.0);

                        if (nx - last_x).abs() > 0.0015 || (ny - last_y).abs() > 0.0015 {
                            last_x = nx;
                            last_y = ny;
                            let _ = app_poll.emit("desktop-cursor", CursorPayload { x: nx, y: ny });
                        }
                    }

                    // Check system-wide keyboard/mouse idle every ~500ms (30 * 16ms)
                    tick_counter = tick_counter.wrapping_add(1);
                    if tick_counter % 30 == 0 {
                        let mut lii = LASTINPUTINFO {
                            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
                            dwTime: 0,
                        };
                        if unsafe { GetLastInputInfo(&mut lii) }.as_bool() {
                            let now_ms = unsafe { GetTickCount() };
                            let idle_ms = now_ms.wrapping_sub(lii.dwTime);
                            let _ = app_poll.emit(
                                "desktop-idle",
                                IdlePayload {
                                    idle_seconds: (idle_ms / 1000) as u64,
                                },
                            );
                        }
                    }

                    std::thread::sleep(Duration::from_millis(16));
                }
            })
            .ok();

        // Thread 2: Process click events off the WH_MOUSE_LL hook thread
        let app_click = app.clone();
        let stop_click = stop_flag.clone();
        std::thread::Builder::new()
            .name("livedesk-click-dispatch".into())
            .spawn(move || {
                while !stop_click.load(Ordering::Relaxed) {
                    match rx.recv_timeout(Duration::from_millis(250)) {
                        Ok(pt) => {
                            let hwnd = unsafe { WindowFromPoint(pt) };
                            if is_desktop_window_class(hwnd) {
                                let rect = primary_monitor_rect();
                                let width = (rect.right - rect.left).max(1) as f64;
                                let height = (rect.bottom - rect.top).max(1) as f64;
                                let nx = ((pt.x - rect.left) as f64 / width).clamp(0.0, 1.0);
                                let ny = ((pt.y - rect.top) as f64 / height).clamp(0.0, 1.0);
                                let _ = app_click.emit("desktop-click", ClickPayload { nx, ny });
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => continue,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
            })
            .ok();

        // Thread 3: Dedicated Win32 message loop for WH_MOUSE_LL
        std::thread::Builder::new()
            .name("livedesk-mouse-hook".into())
            .spawn(move || unsafe {
                let hmod = GetModuleHandleW(PCWSTR::null())
                    .map(|m| HINSTANCE(m.0))
                    .ok();
                if let Ok(hook) = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook_proc), hmod, 0) {
                    let mut msg = MSG::default();
                    while !stop_flag.load(Ordering::Relaxed) {
                        let res = GetMessageW(&mut msg, None, 0, 0);
                        if res.0 <= 0 {
                            break;
                        }
                    }
                    let _ = UnhookWindowsHookEx(hook);
                }
            })
            .ok();
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;
    use tauri::AppHandle;

    pub fn start(_app: AppHandle, _stop_flag: Arc<AtomicBool>) {}
}

pub use imp::start;
