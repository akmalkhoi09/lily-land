#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod events;
mod services;
mod state;
mod ui;

use config::{cache_dir, config_path, spawn_config_watcher, AppConfig};
use services::controls::ControlsService;
use services::dock::{restore_windows_taskbar, DockService};
use services::lyrics::LyricsService;
use services::notifications::NotificationService;
use services::prayer::PrayerService;
use services::smtc::SmtcService;
use services::weather::WeatherService;
use std::sync::mpsc;

#[cfg(windows)]
struct SingleInstance(windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for SingleInstance {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0.0.is_null() {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

#[cfg(windows)]
fn acquire_single_instance() -> Option<SingleInstance> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::CreateMutexW;

    let name: Vec<u16> = "Local\\LilyLandSingleInstance\0".encode_utf16().collect();
    unsafe {
        let handle = CreateMutexW(None, false, PCWSTR(name.as_ptr())).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = windows::Win32::Foundation::CloseHandle(handle);
            return None;
        }
        Some(SingleInstance(handle))
    }
}

#[cfg(windows)]
fn notify_existing_instance() {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW};

    let cls: Vec<u16> = "LilyLandIsland\0".encode_utf16().collect();
    unsafe {
        if let Ok(hwnd) = FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR::null()) {
            if !hwnd.0.is_null() {
                let _ = PostMessageW(hwnd, ui::WM_OPEN_DASHBOARD, WPARAM(0), LPARAM(0));
            }
        }
    }
}

fn main() {
    if std::env::args().any(|a| a == "--restore-taskbar") {
        restore_windows_taskbar();
        return;
    }

    if let Some((pid, wa)) = services::dock::parse_watchdog_args(std::env::args()) {
        services::dock::run_taskbar_watchdog(pid, wa);
        return;
    }

    #[cfg(windows)]
    let _instance = match acquire_single_instance() {
        Some(guard) => guard,
        None => {
            notify_existing_instance();
            return;
        }
    };

    // Always restore Windows taskbar on unexpected panic.
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_windows_taskbar();
        prev_hook(info);
    }));

    let minimized = std::env::args().any(|a| a == "--minimized");
    let cfg_path = config_path();
    let (mut cfg, warn) = AppConfig::load_or_create(&cfg_path);
    if cfg.dock.pinned_apps.is_empty() {
        let seeded = services::dock::default_pinned_apps();
        if !seeded.is_empty() {
            cfg.dock.pinned_apps = seeded;
            let _ = cfg.save(&cfg_path);
        }
    }
    let cache_root = cache_dir();

    let (app_tx, app_rx) = mpsc::channel();
    let _cfg_watcher = spawn_config_watcher(cfg_path, app_tx.clone());
    let lyrics_svc = LyricsService::spawn(cache_root.clone(), app_tx.clone());
    let prayer_svc = PrayerService::spawn(cache_root.clone(), cfg.prayer.clone(), app_tx.clone());
    let weather_svc = WeatherService::spawn(
        cache_root,
        cfg.prayer.latitude,
        cfg.prayer.longitude,
        app_tx.clone(),
    );
    let controls_svc = ControlsService::spawn(app_tx.clone());
    let smtc_svc = SmtcService::spawn(
        cfg.media.ignored_apps.clone(),
        cfg.media.skip_short_or_untitled,
        app_tx.clone(),
    );
    let notif_svc =
        NotificationService::spawn(cfg.notifications.ignored_apps.clone(), app_tx.clone());
    let dock_svc = DockService::spawn(app_tx.clone());

    ui::run_app(
        cfg,
        warn,
        !minimized,
        app_tx,
        app_rx,
        lyrics_svc,
        prayer_svc,
        weather_svc,
        controls_svc,
        smtc_svc,
        notif_svc,
        dock_svc,
    );
}
