//! Windows autostart management via HKCU\Software\Microsoft\Windows\CurrentVersion\Run.

#[cfg(target_os = "windows")]
mod imp {
    use windows::core::w;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
        HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ,
    };

    const RUN_KEY: windows::core::PCWSTR =
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    const APP_VALUE: windows::core::PCWSTR = w!("LiveDesk");

    pub fn is_enabled() -> bool {
        unsafe {
            let mut hkey = HKEY::default();
            if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, KEY_READ, &mut hkey) != ERROR_SUCCESS
            {
                return false;
            }
            let status = RegQueryValueExW(hkey, APP_VALUE, None, None, None, None);
            let _ = RegCloseKey(hkey);
            status == ERROR_SUCCESS
        }
    }

    pub fn set_enabled(enable: bool) -> Result<(), String> {
        unsafe {
            let mut hkey = HKEY::default();
            let open_err = RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, KEY_WRITE, &mut hkey);
            if open_err != ERROR_SUCCESS {
                return Err(format!("Failed to open HKCU Run registry key: {open_err:?}"));
            }

            let result = if enable {
                let exe = std::env::current_exe()
                    .map_err(|e| format!("Failed to resolve current executable path: {e}"))?;
                let quoted = format!("\"{}\"", exe.display());
                let wide: Vec<u16> = quoted.encode_utf16().chain(std::iter::once(0)).collect();
                let bytes =
                    std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
                let err = RegSetValueExW(hkey, APP_VALUE, None, REG_SZ, Some(bytes));
                if err == ERROR_SUCCESS {
                    Ok(())
                } else {
                    Err(format!("Failed to write autostart registry entry: {err:?}"))
                }
            } else {
                let err = RegDeleteValueW(hkey, APP_VALUE);
                if err == ERROR_SUCCESS {
                    Ok(())
                } else {
                    // Ignore missing value when already disabled.
                    Ok(())
                }
            };

            let _ = RegCloseKey(hkey);
            result
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use std::sync::atomic::{AtomicBool, Ordering};

    static MOCK_AUTOSTART: AtomicBool = AtomicBool::new(false);

    pub fn is_enabled() -> bool {
        MOCK_AUTOSTART.load(Ordering::Relaxed)
    }

    pub fn set_enabled(enable: bool) -> Result<(), String> {
        MOCK_AUTOSTART.store(enable, Ordering::Relaxed);
        Ok(())
    }
}

pub use imp::{is_enabled, set_enabled};
