//! Win32 Wallpaper Engine (`WorkerW` attachment) for embedding the Tauri WebView2
//! window directly behind the Windows desktop icons (`SHELLDLL_DefView`), with
//! DPI-aware sizing and clean detachment on exit.

#[cfg(target_os = "windows")]
mod imp {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicIsize, Ordering};
    use tauri::WebviewWindow;
    use windows::core::{w, BOOL, PCWSTR};
    use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, TRUE, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, InvalidateRect, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
    };
    use windows::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, FindWindowExW, FindWindowW, GetSystemMetrics, GetWindowLongW, GetWindowRect,
        SendMessageTimeoutW, SetParent, SetWindowLongW, SetWindowPos, ShowWindow,
        SystemParametersInfoW, GWL_EXSTYLE, GWL_STYLE, HWND_TOP, SMTO_NORMAL, SM_CXSCREEN,
        SM_CYSCREEN, SPIF_SENDCHANGE, SPI_GETDESKWALLPAPER, SPI_SETDESKWALLPAPER, SWP_NOACTIVATE,
        SWP_SHOWWINDOW, SW_HIDE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WS_CAPTION, WS_CHILD,
        WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP, WS_THICKFRAME, WS_VISIBLE,
    };

    static ATTACHED_TAURI_HWND: AtomicIsize = AtomicIsize::new(0);
    static ATTACHED_WORKERW_HWND: AtomicIsize = AtomicIsize::new(0);

    struct EnumState {
        worker_w: HWND,
    }

    unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let state = &mut *(lparam.0 as *mut EnumState);
        if FindWindowExW(Some(hwnd), None, w!("SHELLDLL_DefView"), PCWSTR::null()).is_ok() {
            if let Ok(worker) = FindWindowExW(None, Some(hwnd), w!("WorkerW"), PCWSTR::null()) {
                if !worker.0.is_null() {
                    state.worker_w = worker;
                    return BOOL(0);
                }
            }
        }
        TRUE
    }

    /// Queries the primary monitor rectangle in physical pixels.
    pub fn primary_monitor_rect() -> RECT {
        unsafe {
            let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(monitor, &mut info).as_bool() {
                return info.rcMonitor;
            }
            RECT {
                left: 0,
                top: 0,
                right: GetSystemMetrics(SM_CXSCREEN).max(1920),
                bottom: GetSystemMetrics(SM_CYSCREEN).max(1080),
            }
        }
    }

    /// Spawns (if needed) and locates the `WorkerW` layer sitting behind desktop icons.
    fn find_worker_w() -> Result<HWND, String> {
        unsafe {
            let progman = FindWindowW(w!("Progman"), PCWSTR::null())
                .map_err(|e| format!("Failed to locate Progman window: {e}"))?;

            // Message 0x052C instructs Explorer to spawn the WorkerW wallpaper layer.
            let _ = SendMessageTimeoutW(
                progman,
                0x052C,
                WPARAM(0x0D),
                LPARAM(0x01),
                SMTO_NORMAL,
                1000,
                None,
            );

            let mut state = EnumState {
                worker_w: HWND::default(),
            };
            let _ = EnumWindows(
                Some(enum_windows_proc),
                LPARAM(&mut state as *mut EnumState as isize),
            );

            if !state.worker_w.0.is_null() {
                return Ok(state.worker_w);
            }

            // Retry with (0, 0) payload for older/alternative Explorer builds.
            let _ = SendMessageTimeoutW(
                progman,
                0x052C,
                WPARAM(0),
                LPARAM(0),
                SMTO_NORMAL,
                1000,
                None,
            );
            let _ = EnumWindows(
                Some(enum_windows_proc),
                LPARAM(&mut state as *mut EnumState as isize),
            );

            if !state.worker_w.0.is_null() {
                return Ok(state.worker_w);
            }

            // Windows 11 24H2+ may nest WorkerW inside Progman directly.
            if let Ok(child_worker) =
                FindWindowExW(Some(progman), None, w!("WorkerW"), PCWSTR::null())
            {
                if !child_worker.0.is_null() {
                    return Ok(child_worker);
                }
            }

            // Final fallback: attach directly to Progman if no separate WorkerW exists.
            Ok(progman)
        }
    }

    /// Attaches the Tauri WebView2 window as a child of the desktop `WorkerW` layer.
    pub fn attach_window(window: &WebviewWindow) -> Result<(), String> {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let hwnd = window
                .hwnd()
                .map_err(|e| format!("Failed to obtain Tauri HWND: {e}"))?;

            // Detach cleanly first if re-attaching after Explorer restart.
            if ATTACHED_TAURI_HWND.load(Ordering::SeqCst) != 0 {
                let _ = SetParent(hwnd, None);
            }

            let worker_w = find_worker_w()?;

            // Configure window style as a borderless child that never steals focus or taskbar slots.
            let style = GetWindowLongW(hwnd, GWL_STYLE);
            let new_style = (style
                & !(WS_POPUP.0 as i32)
                & !(WS_CAPTION.0 as i32)
                & !(WS_THICKFRAME.0 as i32))
                | (WS_CHILD.0 as i32)
                | (WS_VISIBLE.0 as i32);
            SetWindowLongW(hwnd, GWL_STYLE, new_style);

            let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE);
            let new_ex_style = (ex_style & !(WS_EX_APPWINDOW.0 as i32))
                | (WS_EX_TOOLWINDOW.0 as i32)
                | (WS_EX_NOACTIVATE.0 as i32);
            SetWindowLongW(hwnd, GWL_EXSTYLE, new_ex_style);

            SetParent(hwnd, Some(worker_w))
                .map_err(|e| format!("SetParent to WorkerW failed: {e}"))?;

            let mon_rect = primary_monitor_rect();
            let mut worker_rect = RECT::default();
            let _ = GetWindowRect(worker_w, &mut worker_rect);

            let rel_x = mon_rect.left - worker_rect.left;
            let rel_y = mon_rect.top - worker_rect.top;
            let width = (mon_rect.right - mon_rect.left).max(1);
            let height = (mon_rect.bottom - mon_rect.top).max(1);

            SetWindowPos(
                hwnd,
                Some(HWND_TOP),
                rel_x,
                rel_y,
                width,
                height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
            .map_err(|e| format!("SetWindowPos on WorkerW failed: {e}"))?;

            ATTACHED_TAURI_HWND.store(hwnd.0 as isize, Ordering::SeqCst);
            ATTACHED_WORKERW_HWND.store(worker_w.0 as isize, Ordering::SeqCst);
            Ok(())
        }
    }

    /// Detaches the Tauri window from `WorkerW` and forces Windows to repaint the
    /// user's original desktop wallpaper cleanly so exit leaves no blank/glitch state.
    pub fn detach_and_refresh() {
        let raw_hwnd = ATTACHED_TAURI_HWND.swap(0, Ordering::SeqCst);
        let raw_worker = ATTACHED_WORKERW_HWND.swap(0, Ordering::SeqCst);

        unsafe {
            if raw_hwnd != 0 {
                let hwnd = HWND(raw_hwnd as *mut c_void);
                let _ = ShowWindow(hwnd, SW_HIDE);
                let _ = SetParent(hwnd, None);

                let style = GetWindowLongW(hwnd, GWL_STYLE);
                let restored = (style & !(WS_CHILD.0 as i32)) | (WS_POPUP.0 as i32);
                SetWindowLongW(hwnd, GWL_STYLE, restored);
            }

            if raw_worker != 0 {
                let worker_w = HWND(raw_worker as *mut c_void);
                let _ = InvalidateRect(Some(worker_w), None, true);
            }
            let _ = InvalidateRect(None, None, true);

            // Query current wallpaper path first and re-apply it so Windows repaints
            // cleanly without clearing the user's wallpaper setting.
            let mut wallpaper_path = [0u16; 260];
            let got_path = SystemParametersInfoW(
                SPI_GETDESKWALLPAPER,
                wallpaper_path.len() as u32,
                Some(wallpaper_path.as_mut_ptr().cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
            .is_ok();

            if got_path && wallpaper_path[0] != 0 {
                let _ = SystemParametersInfoW(
                    SPI_SETDESKWALLPAPER,
                    0,
                    Some(wallpaper_path.as_mut_ptr().cast()),
                    SPIF_SENDCHANGE,
                );
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use tauri::WebviewWindow;

    pub fn attach_window(window: &WebviewWindow) -> Result<(), String> {
        let _ = window.show();
        Ok(())
    }

    pub fn detach_and_refresh() {}
}

pub use imp::{attach_window, detach_and_refresh};

#[cfg(target_os = "windows")]
pub use imp::primary_monitor_rect;
