use crate::events::AppEvent;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;

const BROWSER_EXES: [&str; 11] = [
    "chrome.exe",
    "msedge.exe",
    "brave.exe",
    "firefox.exe",
    "opera.exe",
    "vivaldi.exe",
    "arc.exe",
    "zen.exe",
    "waterfox.exe",
    "librewolf.exe",
    "thorium.exe",
];

pub fn is_browser_exe(basename: &str) -> bool {
    let low = basename.trim().to_ascii_lowercase();
    BROWSER_EXES.contains(&low.as_str())
}

pub fn spawn_fullscreen_watcher(
    island_hwnd_raw: isize,
    app_tx: Sender<AppEvent>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut last_fs = false;
        let mut last_slim = false;
        loop {
            let current_fs = is_fullscreen_active(island_hwnd_raw);
            if current_fs != last_fs {
                last_fs = current_fs;
                if app_tx.send(AppEvent::FullscreenChanged(current_fs)).is_err() {
                    break;
                }
            }
            let current_slim = is_slim_context_active(island_hwnd_raw);
            if current_slim != last_slim {
                last_slim = current_slim;
                if app_tx.send(AppEvent::SlimContextChanged(current_slim)).is_err() {
                    break;
                }
            }
            thread::sleep(Duration::from_millis(250));
        }
    })
}

#[cfg(windows)]
fn is_shell_or_self(cls: &str) -> bool {
    matches!(
        cls,
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "LilyLandIsland"
            | "LilyLandDashboard"
    )
}

#[cfg(windows)]
pub fn is_fullscreen_active(island_hwnd_raw: isize) -> bool {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::Shell::{
        SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE,
        QUNS_RUNNING_D3D_FULL_SCREEN,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetSystemMetrics, GetWindowRect, IsWindowVisible,
        SM_CXSCREEN, SM_CYSCREEN,
    };

    unsafe {
        if let Ok(state) = SHQueryUserNotificationState() {
            if state == QUNS_BUSY
                || state == QUNS_RUNNING_D3D_FULL_SCREEN
                || state == QUNS_PRESENTATION_MODE
            {
                return true;
            }
        }

        let fg = GetForegroundWindow();
        if fg.0.is_null() || fg.0 as isize == island_hwnd_raw || !IsWindowVisible(fg).as_bool() {
            return false;
        }

        let mut class_buf = [0u16; 64];
        let len = GetClassNameW(fg, &mut class_buf);
        if len > 0 {
            let cls = String::from_utf16_lossy(&class_buf[..len as usize]);
            if is_shell_or_self(&cls) {
                return false;
            }
        }

        let mut rect = RECT::default();
        if GetWindowRect(fg, &mut rect).is_err() {
            return false;
        }
        let sw = GetSystemMetrics(SM_CXSCREEN);
        let sh = GetSystemMetrics(SM_CYSCREEN);
        // Allow 2px tolerance for borderless fullscreen rounding.
        rect.left <= 0 && rect.top <= 0 && rect.right >= sw - 2 && rect.bottom >= sh - 2
    }
}

#[cfg(windows)]
pub fn is_slim_context_active(island_hwnd_raw: isize) -> bool {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, RECT};
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible,
        IsZoomed,
    };

    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() || fg.0 as isize == island_hwnd_raw || !IsWindowVisible(fg).as_bool() {
            return false;
        }

        let mut class_buf = [0u16; 64];
        let len = GetClassNameW(fg, &mut class_buf);
        if len > 0 {
            let cls = String::from_utf16_lossy(&class_buf[..len as usize]);
            if is_shell_or_self(&cls) {
                return false;
            }
        }

        if IsZoomed(fg).as_bool() {
            return true;
        }

        let mut rect = RECT::default();
        if GetWindowRect(fg, &mut rect).is_err() || rect.top > 40 {
            return false;
        }

        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == 0 {
            return false;
        }
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut buf = [0u16; 512];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut size,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok {
            return false;
        }
        let full = String::from_utf16_lossy(&buf[..size as usize]);
        let basename = full.rsplit('\\').next().unwrap_or(&full);
        is_browser_exe(basename)
    }
}

#[cfg(not(windows))]
pub fn is_fullscreen_active(_island_hwnd_raw: isize) -> bool {
    false
}

#[cfg(not(windows))]
pub fn is_slim_context_active(_island_hwnd_raw: isize) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_common_browsers_case_insensitively() {
        assert!(is_browser_exe("chrome.exe"));
        assert!(is_browser_exe("MSEDGE.EXE"));
        assert!(is_browser_exe("Brave.exe"));
        assert!(is_browser_exe("firefox.exe"));
        assert!(is_browser_exe("zen.exe"));
        assert!(!is_browser_exe("notepad.exe"));
        assert!(!is_browser_exe("spotify.exe"));
    }
}
