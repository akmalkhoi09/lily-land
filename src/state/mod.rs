pub mod spring;

use crate::config::AppConfig;
use crate::events::{ExpandedTab, MediaSnapshot, NotificationItem, PlaybackStatus, UiAction};
use crate::services::lyrics::LyricsState;
use crate::services::notifications::NotificationAccessState;
use crate::services::prayer::{next_prayer_status, DailyPrayerSchedule, PrayerName, PrayerSource, PrayerStatus};
use chrono::{NaiveDateTime, NaiveTime};
use spring::Spring;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub const MAX_WINDOW_WIDTH: i32 = 460;
pub const MAX_WINDOW_HEIGHT: i32 = 280;
pub const PRAYER_ALERT_DURATION: Duration = Duration::from_secs(6);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IslandMode {
    Slim,
    Standby,
    Preview,
    CompactMusic,
    SplitMusicPrayer,
    PrayerAlert,
    NotificationToast,
    Expanded(ExpandedTab),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PillGeometry {
    pub width: f32,
    pub height: f32,
    pub corner_radius: f32,
}

impl PillGeometry {
    pub fn for_mode(mode: IslandMode) -> Self {
        Self::for_mode_and_config(mode, false)
    }

    pub fn for_mode_and_config(mode: IslandMode, show_date_in_standby: bool) -> Self {
        match mode {
            IslandMode::Slim => Self {
                width: 88.0,
                height: 8.0,
                corner_radius: 4.0,
            },
            IslandMode::Standby => Self {
                width: if show_date_in_standby { 186.0 } else { 112.0 },
                height: 30.0,
                corner_radius: 15.0,
            },
            IslandMode::Preview => Self {
                width: 248.0,
                height: 36.0,
                corner_radius: 18.0,
            },
            IslandMode::CompactMusic => Self {
                width: 310.0,
                height: 38.0,
                corner_radius: 19.0,
            },
            IslandMode::SplitMusicPrayer => Self {
                width: 388.0,
                height: 38.0,
                corner_radius: 19.0,
            },
            IslandMode::PrayerAlert => Self {
                width: 344.0,
                height: 58.0,
                corner_radius: 22.0,
            },
            IslandMode::NotificationToast => Self {
                width: 368.0,
                height: 66.0,
                corner_radius: 22.0,
            },
            IslandMode::Expanded(_) => Self {
                width: 432.0,
                height: 238.0,
                corner_radius: 24.0,
            },
        }
    }
}

#[derive(Debug, Clone)]
pub struct PrayerAlert {
    pub name: PrayerName,
    pub time: NaiveTime,
    pub shown_at: Instant,
    pub dismissed: bool,
}

#[derive(Debug, Clone)]
pub struct ActiveToast {
    pub item: NotificationItem,
    pub shown_at: Instant,
    pub dismissed: bool,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum PrayerLoadState {
    Loading,
    Ready {
        today: DailyPrayerSchedule,
        tomorrow: DailyPrayerSchedule,
        source: PrayerSource,
        warning: Option<String>,
    },
    Error(String),
}

pub struct IslandState {
    pub config: AppConfig,
    pub config_warning: Option<String>,
    pub visible: bool,
    pub fullscreen: bool,
    pub slim_context: bool,
    pub hover_active: bool,
    pub expanded: bool,
    pub expanded_at: Instant,
    pub active_tab: ExpandedTab,
    pub focused_control_index: Option<usize>,

    pub media: Option<MediaSnapshot>,
    pub lyrics: LyricsState,
    pub lyrics_track_key: String,

    pub prayer: PrayerLoadState,
    pub prayer_alert: Option<PrayerAlert>,

    pub notification_access: NotificationAccessState,
    pub recent_notifications: VecDeque<NotificationItem>,
    pub active_toast: Option<ActiveToast>,

    pub width_spring: Spring,
    pub height_spring: Spring,
    pub radius_spring: Spring,
    pub current_mode: IslandMode,
}

impl IslandState {
    pub fn new(config: AppConfig, config_warning: Option<String>) -> Self {
        let geom = PillGeometry::for_mode(IslandMode::Standby);
        Self {
            config,
            config_warning,
            visible: true,
            fullscreen: false,
            slim_context: false,
            hover_active: false,
            expanded: false,
            expanded_at: Instant::now(),
            active_tab: ExpandedTab::Music,
            focused_control_index: None,
            media: None,
            lyrics: LyricsState::Idle,
            lyrics_track_key: String::new(),
            prayer: PrayerLoadState::Loading,
            prayer_alert: None,
            notification_access: NotificationAccessState::Unavailable(
                "Memeriksa izin notifikasi...".to_string(),
            ),
            recent_notifications: VecDeque::new(),
            active_toast: None,
            width_spring: Spring::new(geom.width),
            height_spring: Spring::new(geom.height),
            radius_spring: Spring::new(geom.corner_radius),
            current_mode: IslandMode::Standby,
        }
    }

    pub fn prayer_status(&self, now_dt: NaiveDateTime) -> Option<PrayerStatus> {
        if !self.config.prayer.enabled {
            return None;
        }
        match &self.prayer {
            PrayerLoadState::Ready { today, tomorrow, .. } => Some(next_prayer_status(
                today,
                tomorrow,
                now_dt,
                self.config.prayer.countdown_minutes,
            )),
            _ => None,
        }
    }

    pub fn is_media_playing(&self) -> bool {
        self.config.media.enabled
            && self
                .media
                .as_ref()
                .map(|m| m.status == PlaybackStatus::Playing)
                .unwrap_or(false)
    }

    pub fn has_live_indicator(&self, now_dt: NaiveDateTime) -> bool {
        self.is_media_playing()
            || self
                .prayer_status(now_dt)
                .map(|s| s.in_countdown)
                .unwrap_or(false)
    }

    pub fn is_prayer_alert_active(&self, now: Instant) -> bool {
        self.prayer_alert
            .as_ref()
            .map(|a| !a.dismissed && now.saturating_duration_since(a.shown_at) < PRAYER_ALERT_DURATION)
            .unwrap_or(false)
    }

    pub fn is_toast_active(&self, now: Instant) -> bool {
        let timeout = Duration::from_secs(self.config.notifications.display_seconds.max(1));
        self.active_toast
            .as_ref()
            .map(|t| !t.dismissed && now.saturating_duration_since(t.shown_at) < timeout)
            .unwrap_or(false)
    }

    pub fn is_visible(&self, now: Instant) -> bool {
        if !self.config.island.enabled {
            return false;
        }
        if self.fullscreen && self.config.island.hide_in_fullscreen {
            return self.is_prayer_alert_active(now)
                && self.config.island.prayer_override_fullscreen;
        }
        true
    }

    pub fn target_mode(&self, now_dt: NaiveDateTime, now: Instant) -> IslandMode {
        if self.expanded {
            return IslandMode::Expanded(self.active_tab);
        }
        if self.is_prayer_alert_active(now) {
            return IslandMode::PrayerAlert;
        }
        if self.is_toast_active(now) {
            return IslandMode::NotificationToast;
        }
        let playing = self.is_media_playing();
        let in_countdown = self
            .prayer_status(now_dt)
            .map(|s| s.in_countdown)
            .unwrap_or(false);

        if self.hover_active {
            if playing && in_countdown {
                return IslandMode::SplitMusicPrayer;
            }
            if playing {
                return IslandMode::CompactMusic;
            }
            return IslandMode::Preview;
        }
        if self.slim_context && self.config.island.auto_slim_on_maximized {
            return IslandMode::Slim;
        }
        if playing && in_countdown {
            return IslandMode::SplitMusicPrayer;
        }
        if playing {
            return IslandMode::CompactMusic;
        }
        if in_countdown {
            return IslandMode::SplitMusicPrayer;
        }
        IslandMode::Standby
    }

    pub fn sync_targets(&mut self, now_dt: NaiveDateTime, now: Instant) -> bool {
        let new_visible = self.is_visible(now);
        let new_mode = self.target_mode(now_dt, now);
        let geom = PillGeometry::for_mode_and_config(new_mode, self.config.island.show_date_in_standby);
        let changed = new_visible != self.visible || new_mode != self.current_mode;
        self.visible = new_visible;
        self.current_mode = new_mode;
        self.width_spring.set_target(geom.width);
        self.height_spring.set_target(geom.height);
        self.radius_spring.set_target(geom.corner_radius);
        changed
    }

    pub fn step_animations(&mut self, dt_secs: f32, reduced_motion: bool) -> bool {
        let m1 = self.width_spring.step(dt_secs, reduced_motion);
        let m2 = self.height_spring.step(dt_secs, reduced_motion);
        let m3 = self.radius_spring.step(dt_secs, reduced_motion);
        m1 || m2 || m3
    }

    pub fn push_notification(&mut self, item: NotificationItem, now: Instant) {
        self.active_toast = Some(ActiveToast {
            item: item.clone(),
            shown_at: now,
            dismissed: false,
        });
        self.recent_notifications.push_front(item);
        while self.recent_notifications.len() > 20 {
            self.recent_notifications.pop_back();
        }
    }

    pub fn dismiss_toast(&mut self) {
        if let Some(t) = self.active_toast.as_mut() {
            t.dismissed = true;
        }
    }

    pub fn dismiss_prayer_alert(&mut self) {
        if let Some(a) = self.prayer_alert.as_mut() {
            a.dismissed = true;
        }
    }

    pub fn focusable_count(&self) -> usize {
        if !self.expanded {
            if self.current_mode == IslandMode::PrayerAlert
                || self.current_mode == IslandMode::NotificationToast
            {
                return 1;
            }
            return 0;
        }
        // 3 tab buttons + settings button + close button + tab-specific controls
        let base = 5;
        match self.active_tab {
            ExpandedTab::Music => base + 3, // Prev, Play/Pause, Next
            ExpandedTab::Prayer => base,
            ExpandedTab::Notifications => base + self.recent_notifications.len().min(3),
        }
    }

    pub fn move_focus(&mut self, delta: isize) {
        let count = self.focusable_count();
        if count == 0 {
            self.focused_control_index = None;
            return;
        }
        let next = match self.focused_control_index {
            None => {
                if delta >= 0 {
                    0
                } else {
                    count - 1
                }
            }
            Some(idx) => {
                let n = count as isize;
                ((idx as isize + delta).rem_euclid(n)) as usize
            }
        };
        self.focused_control_index = Some(next);
    }

    pub fn activate_focused(&self) -> Option<UiAction> {
        let idx = self.focused_control_index?;
        if !self.expanded {
            return match self.current_mode {
                IslandMode::PrayerAlert => Some(UiAction::DismissPrayerAlert),
                IslandMode::NotificationToast => self
                    .active_toast
                    .as_ref()
                    .map(|t| UiAction::DismissNotification(t.item.id)),
                _ => Some(UiAction::ToggleExpand),
            };
        }
        match idx {
            0 => Some(UiAction::SwitchTab(ExpandedTab::Music)),
            1 => Some(UiAction::SwitchTab(ExpandedTab::Prayer)),
            2 => Some(UiAction::SwitchTab(ExpandedTab::Notifications)),
            3 => Some(UiAction::OpenSettings),
            4 => Some(UiAction::Collapse),
            i if self.active_tab == ExpandedTab::Music => match i {
                5 => Some(UiAction::MediaPrev),
                6 => Some(UiAction::MediaPlayPause),
                7 => Some(UiAction::MediaNext),
                _ => None,
            },
            i if self.active_tab == ExpandedTab::Notifications => {
                let item = self.recent_notifications.get(i - 5)?;
                Some(UiAction::ClickNotification {
                    id: item.id,
                    app_id: item.app_id.clone(),
                    app_name: item.app_name.clone(),
                })
            }
            _ => None,
        }
    }

    pub fn collapse(&mut self) {
        self.expanded = false;
        self.focused_control_index = None;
    }

    pub fn toggle_expand(&mut self) {
        self.expanded = !self.expanded;
        if self.expanded {
            self.expanded_at = Instant::now();
            self.focused_control_index = Some(0);
            if self.is_media_playing() {
                self.active_tab = ExpandedTab::Music;
            }
        } else {
            self.focused_control_index = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::prayer::offline::calculate_kemenag_schedule;
    use chrono::NaiveDate;

    fn make_state() -> IslandState {
        let mut s = IslandState::new(AppConfig::default(), None);
        let d1 = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        let d2 = NaiveDate::from_ymd_opt(2026, 12, 30).unwrap();
        let today = calculate_kemenag_schedule(d1, -6.2088, 106.8456, 7);
        let tomorrow = calculate_kemenag_schedule(d2, -6.2088, 106.8456, 7);
        s.prayer = PrayerLoadState::Ready {
            today,
            tomorrow,
            source: PrayerSource::OfflineKemenagFallback,
            warning: None,
        };
        s
    }

    fn playing_media() -> MediaSnapshot {
        MediaSnapshot {
            app_id: "Spotify.exe".into(),
            title: "Test Song".into(),
            artist: "Test Artist".into(),
            status: PlaybackStatus::Playing,
            position_ms: 10_000,
            duration_ms: 180_000,
            updated_at: Instant::now(),
            art: None,
        }
    }

    #[test]
    fn notification_interrupts_music_then_restores_after_timeout() {
        let mut state = make_state();
        state.media = Some(playing_media());
        let d = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        let now_dt = NaiveDateTime::new(d, NaiveTime::from_hms_opt(10, 0, 0).unwrap());
        let t0 = Instant::now();

        assert_eq!(state.target_mode(now_dt, t0), IslandMode::CompactMusic);

        state.push_notification(
            NotificationItem {
                id: 1,
                app_id: "WhatsApp".into(),
                app_name: "WhatsApp".into(),
                title: "Budi".into(),
                body: "Assalamualaikum".into(),
                received_at: now_dt,
            },
            t0,
        );
        assert_eq!(state.target_mode(now_dt, t0), IslandMode::NotificationToast);
        assert_eq!(
            state.target_mode(now_dt, t0 + Duration::from_secs(6)),
            IslandMode::CompactMusic
        );
    }

    #[test]
    fn prayer_alert_interrupts_music_and_overrides_fullscreen() {
        let mut state = make_state();
        state.media = Some(playing_media());
        state.fullscreen = true;
        let d = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        let now_dt = NaiveDateTime::new(d, NaiveTime::from_hms_opt(18, 10, 0).unwrap());
        let t0 = Instant::now();

        assert!(!state.is_visible(t0));

        state.prayer_alert = Some(PrayerAlert {
            name: PrayerName::Maghrib,
            time: NaiveTime::from_hms_opt(18, 10, 0).unwrap(),
            shown_at: t0,
            dismissed: false,
        });
        assert!(state.is_visible(t0));
        assert_eq!(state.target_mode(now_dt, t0), IslandMode::PrayerAlert);

        state.config.island.prayer_override_fullscreen = false;
        assert!(!state.is_visible(t0));
    }

    #[test]
    fn split_pill_coexists_for_music_and_15m_prayer_countdown() {
        let mut state = make_state();
        state.media = Some(playing_media());
        let maghrib = match &state.prayer {
            PrayerLoadState::Ready { today, .. } => today.time_of(PrayerName::Maghrib),
            _ => unreachable!(),
        };
        let d = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        let within_15m = NaiveDateTime::new(d, maghrib) - chrono::Duration::minutes(10);
        let outside_15m = NaiveDateTime::new(d, maghrib) - chrono::Duration::minutes(20);
        let t0 = Instant::now();

        assert_eq!(
            state.target_mode(within_15m, t0),
            IslandMode::SplitMusicPrayer
        );
        assert_eq!(state.target_mode(outside_15m, t0), IslandMode::CompactMusic);
    }

    #[test]
    fn keyboard_focus_and_escape_collapse() {
        let mut state = make_state();
        state.toggle_expand();
        assert!(state.expanded);
        assert_eq!(state.focused_control_index, Some(0));
        state.move_focus(1);
        assert_eq!(state.activate_focused(), Some(UiAction::SwitchTab(ExpandedTab::Prayer)));
        state.collapse();
        assert!(!state.expanded);
        assert_eq!(state.focused_control_index, None);
    }

    #[test]
    fn standby_width_expands_when_date_enabled() {
        assert_eq!(PillGeometry::for_mode_and_config(IslandMode::Standby, false).width, 112.0);
        assert_eq!(PillGeometry::for_mode_and_config(IslandMode::Standby, true).width, 186.0);
    }

    #[test]
    fn slim_mode_shrinks_over_browser_and_respects_overrides() {
        let mut state = make_state();
        state.media = Some(playing_media());
        let d = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        let now_dt = NaiveDateTime::new(d, NaiveTime::from_hms_opt(10, 0, 0).unwrap());
        let t0 = Instant::now();

        state.slim_context = true;
        assert_eq!(state.target_mode(now_dt, t0), IslandMode::Slim);
        let geom = PillGeometry::for_mode_and_config(IslandMode::Slim, true);
        assert_eq!(geom.width, 88.0);
        assert_eq!(geom.height, 8.0);

        state.hover_active = true;
        assert_eq!(state.target_mode(now_dt, t0), IslandMode::CompactMusic);
        state.hover_active = false;

        state.push_notification(
            NotificationItem {
                id: 7,
                app_id: "WhatsApp".into(),
                app_name: "WhatsApp".into(),
                title: "Info".into(),
                body: "Pesan baru".into(),
                received_at: now_dt,
            },
            t0,
        );
        assert_eq!(state.target_mode(now_dt, t0), IslandMode::NotificationToast);
        state.dismiss_toast();

        state.prayer_alert = Some(PrayerAlert {
            name: PrayerName::Dzuhur,
            time: NaiveTime::from_hms_opt(11, 57, 0).unwrap(),
            shown_at: t0,
            dismissed: false,
        });
        assert_eq!(state.target_mode(now_dt, t0), IslandMode::PrayerAlert);
        state.dismiss_prayer_alert();

        state.expanded = true;
        assert_eq!(state.target_mode(now_dt, t0), IslandMode::Expanded(ExpandedTab::Music));
        state.expanded = false;

        state.config.island.auto_slim_on_maximized = false;
        assert_eq!(state.target_mode(now_dt, t0), IslandMode::CompactMusic);
    }
}
