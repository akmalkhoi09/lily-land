use crate::events::AppEvent;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;

pub fn spawn_fullscreen_watcher(
    island_hwnd_raw: isize,
    app_tx: Sender<AppEvent>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut last = false;
        loop {
            let current = is_fullscreen_active(island_hwnd_raw);
            if current != last {
                last = current;
                if app_tx.send(AppEvent::FullscreenChanged(current)).is_err() {
                    break;
                }
            }
            thread::sleep(Duration::from_millis(500));
        }
    })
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
            if matches!(
                cls.as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "LilyLandIsland"
            ) {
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

#[cfg(not(windows))]
pub fn is_fullscreen_active(_island_hwnd_raw: isize) -> bool {
    false
}
