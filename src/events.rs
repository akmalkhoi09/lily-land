use crate::config::AppConfig;
use crate::services::controls::ControlsSnapshot;
use crate::services::lyrics::LyricsState;
use crate::services::notifications::NotificationAccessState;
use crate::services::prayer::{DailyPrayerSchedule, PrayerSource};
use crate::services::weather::WeatherState;
use chrono::NaiveDateTime;
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackStatus {
    Stopped,
    Paused,
    Playing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlbumArt {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct MediaSnapshot {
    pub app_id: String,
    pub title: String,
    pub artist: String,
    pub status: PlaybackStatus,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub updated_at: Instant,
    pub art: Option<AlbumArt>,
}

impl MediaSnapshot {
    pub fn track_key(&self) -> String {
        format!(
            "{}|{}|{}",
            self.artist.trim().to_lowercase(),
            self.title.trim().to_lowercase(),
            self.duration_ms / 1000
        )
    }

    pub fn current_position_ms(&self, now: Instant) -> u64 {
        let elapsed = if self.status == PlaybackStatus::Playing {
            now.saturating_duration_since(self.updated_at).as_millis() as u64
        } else {
            0
        };
        let pos = self.position_ms.saturating_add(elapsed);
        if self.duration_ms > 0 {
            pos.min(self.duration_ms)
        } else {
            pos
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationItem {
    pub id: u32,
    pub app_id: String,
    pub app_name: String,
    pub title: String,
    pub body: String,
    pub received_at: NaiveDateTime,
}

#[derive(Debug, Clone)]
pub enum AppEvent {
    ConfigReloaded(AppConfig, Option<String>),
    MediaUpdated(Option<MediaSnapshot>),
    LyricsUpdated {
        track_key: String,
        state: LyricsState,
    },
    PrayerScheduleUpdated {
        today: DailyPrayerSchedule,
        tomorrow: DailyPrayerSchedule,
        source: PrayerSource,
    },
    PrayerArrived {
        name: crate::services::prayer::PrayerName,
        time: chrono::NaiveTime,
    },
    WeatherUpdated(WeatherState),
    CityGeocoded {
        city_id: String,
        lat: f64,
        lon: f64,
        tz_hours: i32,
    },
    ControlsUpdated(ControlsSnapshot),
    FlyoutDataUpdated(crate::services::controls::FlyoutData),
    NotificationAccessChanged(NotificationAccessState),
    NotificationReceived(NotificationItem),
    FullscreenChanged(bool),
    MaximizedWindowChanged(bool),
    SlimContextChanged(bool),
    DockAppsUpdated {
        apps: Vec<crate::services::dock::RunningApp>,
        foreground_exe: Option<String>,
        foreground_hwnd: Option<isize>,
    },
    OpenIslandTab(ExpandedTab),
    DockControlCommand(crate::services::controls::ControlCommand),
    RestoreWindowsTaskbar,
    ToggleIslandExpand,
    RefreshNotificationAccess,
    RefreshWeather,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaCommand {
    PlayPause,
    Next,
    Previous,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotificationCommand {
    Dismiss(u32),
    FocusApp { app_id: String, app_name: String },
    RefreshAccess,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpandedTab {
    Music,
    Calendar,
    Prayer,
    Focus,
    Weather,
    Notifications,
    Controls,
}

impl ExpandedTab {
    pub const BASE_TABS: [ExpandedTab; 6] = [
        ExpandedTab::Calendar,
        ExpandedTab::Prayer,
        ExpandedTab::Focus,
        ExpandedTab::Weather,
        ExpandedTab::Notifications,
        ExpandedTab::Controls,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ExpandedTab::Music => "Musik",
            ExpandedTab::Calendar => "Kalender",
            ExpandedTab::Prayer => "Sholat",
            ExpandedTab::Focus => "Fokus",
            ExpandedTab::Weather => "Cuaca",
            ExpandedTab::Notifications => "Notif",
            ExpandedTab::Controls => "Kontrol",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiAction {
    ToggleExpand,
    Collapse,
    SwitchTab(ExpandedTab),
    SwapSplitFocus,
    MediaPlayPause,
    MediaPrev,
    MediaNext,
    CalendarPrevMonth,
    CalendarNextMonth,
    CalendarSelectDate(chrono::NaiveDate),
    CalendarResetToday,
    CalendarFocusTaskInput,
    CalendarToggleTask(u64),
    CalendarDeleteTask(u64),
    FocusStartPause,
    FocusReset,
    FocusSetPreset(u32),
    DismissFocusAlert,
    RefreshWeather,
    ControlToggleDarkMode,
    ControlToggleMute,
    ControlToggleMicMute,
    ControlOpenWifi,
    ControlOpenBluetooth,
    ControlOpenNightLight,
    ControlOpenPower,
    ControlLockScreen,
    DismissPrayerAlert,
    DismissNotification(u32),
    ClickNotification { id: u32, app_id: String, app_name: String },
    OpenSettings,
}
