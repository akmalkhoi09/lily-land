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

pub fn compute_window_states(
    zoomed: bool,
    is_browser: bool,
    covers_monitor: bool,
    has_frame: bool,
    quns_fs: bool,
) -> (bool, bool, bool) {
    let is_fs = quns_fs || (covers_monitor && !(zoomed && has_frame));
    let is_maximized = zoomed && !is_fs;
    let is_browser_maximized = is_maximized && is_browser;
    (is_fs, is_maximized, is_browser_maximized)
}

pub fn spawn_fullscreen_watcher(
    island_hwnd_raw: isize,
    app_tx: Sender<AppEvent>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut last_fs = false;
        let mut last_max = false;
        let mut last_browser_max = false;
        let mut last_hwnd: isize = 0;
        let mut last_is_browser = false;
        loop {
            let (current_fs, current_max, current_browser_max) =
                sample_foreground_state(island_hwnd_raw, &mut last_hwnd, &mut last_is_browser);
            if current_fs != last_fs {
                last_fs = current_fs;
                if app_tx.send(AppEvent::FullscreenChanged(current_fs)).is_err() {
                    break;
                }
            }
            if current_max != last_max {
                last_max = current_max;
                if app_tx
                    .send(AppEvent::MaximizedWindowChanged(current_max))
                    .is_err()
                {
                    break;
                }
            }
            if current_browser_max != last_browser_max {
                last_browser_max = current_browser_max;
                if app_tx
                    .send(AppEvent::SlimContextChanged(current_browser_max))
                    .is_err()
                {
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
            | "LilyLandDock"
            | "ControlCenterWindow"
            | "TopLevelWindowForOverflowXamlIsland"
    )
}

#[cfg(windows)]
fn sample_foreground_state(
    island_hwnd_raw: isize,
    last_hwnd: &mut isize,
    last_is_browser: &mut bool,
) -> (bool, bool, bool) {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONULL,
    };
    use windows::Win32::UI::Shell::{
        SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE,
        QUNS_RUNNING_D3D_FULL_SCREEN,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetWindowLongW, GetWindowRect,
        GetWindowThreadProcessId, IsWindowVisible, IsZoomed, GWL_STYLE, MONITORINFOF_PRIMARY,
        WS_CAPTION, WS_THICKFRAME,
    };

    unsafe {
        let fg = GetForegroundWindow();
        let fg_raw = fg.0 as isize;
        let on_primary = if !fg.0.is_null() {
            let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONULL);
            if mon.is_invalid() {
                false
            } else {
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                GetMonitorInfoW(mon, &mut mi).as_bool() && (mi.dwFlags & MONITORINFOF_PRIMARY != 0)
            }
        } else {
            false
        };

        let quns_fs = if on_primary {
            SHQueryUserNotificationState().is_ok_and(|state| {
                state == QUNS_BUSY
                    || state == QUNS_RUNNING_D3D_FULL_SCREEN
                    || state == QUNS_PRESENTATION_MODE
            })
        } else {
            false
        };

        if fg.0.is_null() || fg_raw == island_hwnd_raw || !IsWindowVisible(fg).as_bool() {
            return (quns_fs, false, false);
        }
        if !on_primary {
            return (false, false, false);
        }

        let mut class_buf = [0u16; 64];
        let len = GetClassNameW(fg, &mut class_buf);
        if len > 0 {
            let cls = String::from_utf16_lossy(&class_buf[..len as usize]);
            if is_shell_or_self(&cls) {
                return (false, false, false);
            }
        }

        let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONULL);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mon_rect = if !mon.is_invalid() && GetMonitorInfoW(mon, &mut mi).as_bool() {
            mi.rcMonitor
        } else {
            return (quns_fs, false, false);
        };

        let mut rect = RECT::default();
        let got_rect = DwmGetWindowAttribute(
            fg,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rect as *mut _ as *mut _,
            std::mem::size_of::<RECT>() as u32,
        )
        .is_ok()
            || GetWindowRect(fg, &mut rect).is_ok();
        if !got_rect {
            return (quns_fs, false, false);
        }

        let zoomed = IsZoomed(fg).as_bool();
        let style = GetWindowLongW(fg, GWL_STYLE) as u32;
        let has_frame = (style & (WS_CAPTION.0 | WS_THICKFRAME.0)) != 0;
        let covers_monitor = rect.left <= mon_rect.left + 1
            && rect.top <= mon_rect.top + 1
            && rect.right >= mon_rect.right - 2
            && rect.bottom >= mon_rect.bottom - 2;

        if zoomed {
            if fg_raw != *last_hwnd {
                *last_hwnd = fg_raw;
                let mut pid = 0u32;
                GetWindowThreadProcessId(fg, Some(&mut pid));
                *last_is_browser = crate::services::process_exe_basename(pid)
                    .is_some_and(|b| is_browser_exe(&b));
            }
            compute_window_states(true, *last_is_browser, covers_monitor, has_frame, quns_fs)
        } else {
            compute_window_states(false, false, covers_monitor, has_frame, quns_fs)
        }
    }
}

#[cfg(not(windows))]
fn sample_foreground_state(
    _island_hwnd_raw: isize,
    _last_hwnd: &mut isize,
    _last_is_browser: &mut bool,
) -> (bool, bool, bool) {
    (false, false, false)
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

    #[test]
    fn compute_window_states_distinguishes_browser_maximized_and_fullscreen() {
        // Maximized browser covering full monitor with frame -> not fullscreen, maximized & browser-slim.
        assert_eq!(compute_window_states(true, true, true, true, false), (false, true, true));
        // Unmaximized browser -> neither maximized nor browser-slim.
        assert_eq!(compute_window_states(false, true, false, true, false), (false, false, false));
        // Maximized Telegram / non-browser -> maximized (for Dock), NOT browser-slim (for Island).
        assert_eq!(compute_window_states(true, false, true, true, false), (false, true, false));
        // Borderless fullscreen game -> fullscreen, not maximized.
        assert_eq!(compute_window_states(false, false, true, false, false), (true, false, false));
        // QUNS fullscreen overrides zoomed browser.
        assert_eq!(compute_window_states(true, true, true, true, true), (true, false, false));
    }
}
