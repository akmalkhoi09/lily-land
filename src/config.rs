use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, SystemTime};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AppConfig {
    pub island: IslandConfig,
    pub dock: DockConfig,
    pub media: MediaConfig,
    pub prayer: PrayerConfig,
    pub notifications: NotificationConfig,
    pub general: GeneralConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            island: IslandConfig::default(),
            dock: DockConfig::default(),
            media: MediaConfig::default(),
            prayer: PrayerConfig::default(),
            notifications: NotificationConfig::default(),
            general: GeneralConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DockConfig {
    pub enabled: bool,
    pub hide_windows_taskbar: bool,
    pub auto_hide_on_maximized: bool,
    pub magnify_on_hover: bool,
    pub pinned_apps: Vec<String>,
}

impl Default for DockConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            hide_windows_taskbar: true,
            auto_hide_on_maximized: true,
            magnify_on_hover: true,
            pinned_apps: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum IslandStyle {
    DynamicPill,
    FlushNotch,
}

impl Default for IslandStyle {
    fn default() -> Self {
        Self::DynamicPill
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct IslandConfig {
    pub enabled: bool,
    pub style: IslandStyle,
    pub glass_effect: bool,
    pub show_date_in_standby: bool,
    pub top_offset_px: i32,
    pub hover_delay_ms: u64,
    pub hover_to_expand: bool,
    pub show_mic_toggle: bool,
    pub focus_minutes: u32,
    pub hide_in_fullscreen: bool,
    pub prayer_override_fullscreen: bool,
    pub auto_slim_on_maximized: bool,
    pub reduced_motion: Option<bool>,
}

impl Default for IslandConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            style: IslandStyle::DynamicPill,
            glass_effect: true,
            show_date_in_standby: false,
            top_offset_px: 6,
            hover_delay_ms: 200,
            hover_to_expand: true,
            show_mic_toggle: true,
            focus_minutes: 25,
            hide_in_fullscreen: true,
            prayer_override_fullscreen: true,
            auto_slim_on_maximized: true,
            reduced_motion: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct MediaConfig {
    pub enabled: bool,
    pub lyrics_enabled: bool,
    pub ignored_apps: Vec<String>,
    pub skip_short_or_untitled: bool,
}

impl Default for MediaConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            lyrics_enabled: true,
            ignored_apps: Vec::new(),
            skip_short_or_untitled: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PrayerConfig {
    pub enabled: bool,
    pub city_id: String,
    pub city_name: String,
    pub latitude: f64,
    pub longitude: f64,
    pub timezone_offset_hours: i32,
    pub countdown_minutes: u32,
    pub chime_enabled: bool,
}

impl Default for PrayerConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            city_id: "1301".to_string(),
            city_name: "Kota Jakarta".to_string(),
            latitude: -6.2088,
            longitude: 106.8456,
            timezone_offset_hours: 7,
            countdown_minutes: 15,
            chime_enabled: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct NotificationConfig {
    pub enabled: bool,
    pub ignored_apps: Vec<String>,
    pub display_seconds: u64,
    pub privacy_hide_body: bool,
}

impl Default for NotificationConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            ignored_apps: Vec::new(),
            display_seconds: 5,
            privacy_hide_body: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct GeneralConfig {
    pub auto_start: bool,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self { auto_start: false }
    }
}

pub fn config_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.trim().is_empty() {
            return PathBuf::from(appdata).join("LilyLand");
        }
    }
    PathBuf::from(".").join("LilyLand")
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.toml")
}

pub fn cache_dir() -> PathBuf {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        if !local.trim().is_empty() {
            return PathBuf::from(local).join("LilyLand").join("cache");
        }
    }
    config_dir().join("cache")
}

impl AppConfig {
    pub fn sanitize(&mut self) {
        if !self.prayer.latitude.is_finite() {
            self.prayer.latitude = -6.2088;
        } else {
            self.prayer.latitude = self.prayer.latitude.clamp(-90.0, 90.0);
        }
        if !self.prayer.longitude.is_finite() {
            self.prayer.longitude = 106.8456;
        } else {
            self.prayer.longitude = self.prayer.longitude.clamp(-180.0, 180.0);
        }
        self.island.hover_delay_ms = self.island.hover_delay_ms.min(5_000);
        self.island.top_offset_px = self.island.top_offset_px.clamp(0, 64);
    }

    pub fn load_or_create(path: &Path) -> (Self, Option<String>) {
        if !path.exists() {
            let defaults = Self::default();
            if let Err(err) = defaults.save(path) {
                return (
                    defaults,
                    Some(format!("Gagal membuat config.toml default: {err}")),
                );
            }
            return (defaults, None);
        }

        let content = match fs::read_to_string(path) {
            Ok(c) => c,
            Err(err) => {
                return (
                    Self::default(),
                    Some(format!("Gagal membaca config.toml: {err}")),
                );
            }
        };

        match toml::from_str::<Self>(&content) {
            Ok(mut cfg) => {
                cfg.sanitize();
                (cfg, None)
            }
            Err(err) => (
                Self::default(),
                Some(format!(
                    "Format config.toml tidak valid, memakai pengaturan default: {err}"
                )),
            ),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let body = toml::to_string_pretty(self)
            .map_err(|e| format!("Gagal menulis format TOML: {e}"))?;
        crate::services::atomic_write_file(path, body.as_bytes())
            .map_err(|e| format!("Gagal memperbarui config.toml: {e}"))
    }
}

pub fn is_app_ignored(ignored: &[String], app_id: &str, app_name: &str) -> bool {
    let id_low = app_id.to_ascii_lowercase();
    let name_low = app_name.to_ascii_lowercase();
    ignored.iter().any(|entry| {
        let needle = entry.trim().to_ascii_lowercase();
        !needle.is_empty() && (id_low.contains(&needle) || name_low.contains(&needle))
    })
}

#[cfg(windows)]
pub fn sync_windows_autostart(enabled: bool, exe_path: &Path) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_SET_VALUE, REG_SZ,
    };

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    let subkey = to_wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let value_name = to_wide("LilyLand");
    let mut hkey = HKEY::default();

    unsafe {
        let status = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        );
        if status.is_err() {
            return Err(format!("Gagal membuka registry Run: {:?}", status));
        }

        let res = if enabled {
            let quoted = format!("\"{}\" --minimized", exe_path.to_string_lossy());
            let data = to_wide(&quoted);
            let bytes = std::slice::from_raw_parts(data.as_ptr() as *const u8, data.len() * 2);
            RegSetValueExW(hkey, PCWSTR(value_name.as_ptr()), 0, REG_SZ, Some(bytes))
        } else {
            let del = RegDeleteValueW(hkey, PCWSTR(value_name.as_ptr()));
            // Ignore ERROR_FILE_NOT_FOUND when already absent.
            if del.0 == 2 {
                windows::Win32::Foundation::WIN32_ERROR(0)
            } else {
                del
            }
        };

        let _ = RegCloseKey(hkey);
        if res.is_err() {
            return Err(format!("Gagal memperbarui auto-start Windows: {:?}", res));
        }
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn sync_windows_autostart(_enabled: bool, _exe_path: &Path) -> Result<(), String> {
    Ok(())
}

pub fn spawn_config_watcher(
    path: PathBuf,
    tx: Sender<crate::events::AppEvent>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut last_mtime: Option<SystemTime> = fs::metadata(&path).and_then(|m| m.modified()).ok();
        loop {
            thread::sleep(Duration::from_secs(1));
            let current = fs::metadata(&path).and_then(|m| m.modified()).ok();
            if current.is_some() && current != last_mtime {
                last_mtime = current;
                let (cfg, warn) = AppConfig::load_or_create(&path);
                if tx
                    .send(crate::events::AppEvent::ConfigReloaded(cfg, warn))
                    .is_err()
                {
                    break;
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_config_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lily-land-cfg-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir.join("config.toml")
    }

    #[test]
    fn round_trip_default_toml() {
        let path = temp_config_path("roundtrip");
        let original = AppConfig::default();
        original.save(&path).expect("save should succeed");
        let (loaded, warn) = AppConfig::load_or_create(&path);
        assert!(warn.is_none(), "unexpected warning: {warn:?}");
        assert_eq!(loaded, original);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn partial_toml_keeps_defaults() {
        let path = temp_config_path("partial");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            "[prayer]\ncity_id = \"1219\"\ncity_name = \"Kota Bandung\"\n",
        )
        .unwrap();
        let (loaded, warn) = AppConfig::load_or_create(&path);
        assert!(warn.is_none());
        assert_eq!(loaded.prayer.city_id, "1219");
        assert_eq!(loaded.prayer.city_name, "Kota Bandung");
        assert_eq!(loaded.prayer.countdown_minutes, 15);
        assert_eq!(loaded.island.hover_delay_ms, 200);
        assert_eq!(loaded.notifications.display_seconds, 5);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn invalid_toml_falls_back_with_warning() {
        let path = temp_config_path("invalid");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "[prayer\ncity_id = ").unwrap();
        let (loaded, warn) = AppConfig::load_or_create(&path);
        assert!(warn.is_some());
        assert_eq!(loaded, AppConfig::default());
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn flush_notch_and_standby_date_round_trip() {
        let path = temp_config_path("style");
        let mut cfg = AppConfig::default();
        cfg.island.style = IslandStyle::FlushNotch;
        cfg.island.show_date_in_standby = true;
        cfg.save(&path).expect("save should succeed");
        let (loaded, warn) = AppConfig::load_or_create(&path);
        assert!(warn.is_none());
        assert_eq!(loaded.island.style, IslandStyle::FlushNotch);
        assert!(loaded.island.show_date_in_standby);
        assert!(loaded.island.auto_slim_on_maximized);
        assert!(loaded.island.hover_to_expand);
        assert!(loaded.island.show_mic_toggle);
        assert_eq!(loaded.island.focus_minutes, 25);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn glass_effect_defaults_true_and_round_trips_false() {
        assert!(AppConfig::default().island.glass_effect);

        let partial_path = temp_config_path("glass-partial");
        fs::create_dir_all(partial_path.parent().unwrap()).unwrap();
        fs::write(&partial_path, "[island]\nenabled = true\n").unwrap();
        let (loaded, warn) = AppConfig::load_or_create(&partial_path);
        assert!(warn.is_none());
        assert!(loaded.island.glass_effect);
        let _ = fs::remove_dir_all(partial_path.parent().unwrap());

        let rt_path = temp_config_path("glass-false");
        let mut cfg = AppConfig::default();
        cfg.island.glass_effect = false;
        cfg.save(&rt_path).expect("save should succeed");
        let (loaded, warn) = AppConfig::load_or_create(&rt_path);
        assert!(warn.is_none());
        assert!(!loaded.island.glass_effect);
        let _ = fs::remove_dir_all(rt_path.parent().unwrap());
    }

    #[test]
    fn dock_config_defaults_and_round_trips() {
        let partial_path = temp_config_path("dock-partial");
        fs::create_dir_all(partial_path.parent().unwrap()).unwrap();
        fs::write(&partial_path, "[island]\nenabled = true\n").unwrap();
        let (loaded, warn) = AppConfig::load_or_create(&partial_path);
        assert!(warn.is_none());
        assert!(loaded.dock.enabled);
        assert!(loaded.dock.hide_windows_taskbar);
        assert!(loaded.dock.auto_hide_on_maximized);
        assert!(loaded.dock.magnify_on_hover);
        assert!(loaded.dock.pinned_apps.is_empty());
        let _ = fs::remove_dir_all(partial_path.parent().unwrap());

        let rt_path = temp_config_path("dock-rt");
        let mut cfg = AppConfig::default();
        cfg.dock.hide_windows_taskbar = false;
        cfg.dock.magnify_on_hover = false;
        cfg.dock.pinned_apps = vec!["C:\\Windows\\explorer.exe".to_string()];
        cfg.save(&rt_path).expect("save should succeed");
        let (loaded, warn) = AppConfig::load_or_create(&rt_path);
        assert!(warn.is_none());
        assert_eq!(loaded.dock, cfg.dock);
        let _ = fs::remove_dir_all(rt_path.parent().unwrap());
    }

    #[test]
    fn app_ignore_matches_case_insensitively() {
        let ignored = vec!["chrome.exe".to_string(), "discord".to_string()];
        assert!(is_app_ignored(&ignored, "Chrome.exe", "Google Chrome"));
        assert!(is_app_ignored(&ignored, "com.squirrel.discord", "Discord"));
        assert!(!is_app_ignored(&ignored, "Spotify.exe", "Spotify"));
    }

    #[test]
    fn sanitize_clamps_nan_coords_and_extreme_bounds() {
        let mut cfg = AppConfig::default();
        cfg.prayer.latitude = f64::NAN;
        cfg.prayer.longitude = f64::INFINITY;
        cfg.island.hover_delay_ms = u64::MAX;
        cfg.island.top_offset_px = 500;
        cfg.sanitize();
        assert_eq!(cfg.prayer.latitude, -6.2088);
        assert_eq!(cfg.prayer.longitude, 106.8456);
        assert_eq!(cfg.island.hover_delay_ms, 5_000);
        assert_eq!(cfg.island.top_offset_px, 64);

        cfg.prayer.latitude = 999.0;
        cfg.prayer.longitude = -999.0;
        cfg.island.top_offset_px = -10;
        cfg.sanitize();
        assert_eq!(cfg.prayer.latitude, 90.0);
        assert_eq!(cfg.prayer.longitude, -180.0);
        assert_eq!(cfg.island.top_offset_px, 0);
    }
}
