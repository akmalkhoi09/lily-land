pub mod dock;
pub mod spring;

use crate::config::AppConfig;
use crate::events::{ExpandedTab, MediaSnapshot, NotificationItem, PlaybackStatus, UiAction};
use crate::services::calendar::{step_month, tasks_path, TaskStore};
use crate::services::controls::ControlsSnapshot;
use crate::services::lyrics::LyricsState;
use crate::services::notifications::NotificationAccessState;
use crate::services::prayer::{next_prayer_status, DailyPrayerSchedule, PrayerName, PrayerSource, PrayerStatus};
use crate::services::weather::WeatherState;
use chrono::{Datelike, Local, NaiveDate, NaiveDateTime, NaiveTime};
use spring::Spring;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub const MAX_WINDOW_WIDTH: i32 = 560;
pub const MAX_WINDOW_HEIGHT: i32 = 286;
pub const PRAYER_ALERT_DURATION: Duration = Duration::from_secs(6);
pub const FOCUS_ALERT_DURATION: Duration = Duration::from_secs(6);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusPhase {
    Idle,
    Running,
    Paused,
    Finished,
}

#[derive(Debug, Clone)]
pub struct FocusTimerState {
    pub phase: FocusPhase,
    pub preset_minutes: u32,
    pub total_secs: u64,
    pub remaining_secs: u64,
    pub last_tick: Option<Instant>,
    pub finished_at: Option<Instant>,
    pub alert_dismissed: bool,
}

impl FocusTimerState {
    pub fn new(preset_minutes: u32) -> Self {
        let mins = preset_minutes.clamp(1, 180);
        let secs = mins as u64 * 60;
        Self {
            phase: FocusPhase::Idle,
            preset_minutes: mins,
            total_secs: secs,
            remaining_secs: secs,
            last_tick: None,
            finished_at: None,
            alert_dismissed: false,
        }
    }

    pub fn is_running(&self) -> bool {
        self.phase == FocusPhase::Running
    }

    pub fn is_alert_active(&self, now: Instant) -> bool {
        self.phase == FocusPhase::Finished
            && !self.alert_dismissed
            && self
                .finished_at
                .map(|t| now.saturating_duration_since(t) < FOCUS_ALERT_DURATION)
                .unwrap_or(false)
    }

    pub fn start_or_pause(&mut self, now: Instant) {
        match self.phase {
            FocusPhase::Idle | FocusPhase::Finished => {
                if self.remaining_secs == 0 || self.phase == FocusPhase::Finished {
                    self.total_secs = self.preset_minutes as u64 * 60;
                    self.remaining_secs = self.total_secs;
                }
                self.phase = FocusPhase::Running;
                self.last_tick = Some(now);
                self.finished_at = None;
                self.alert_dismissed = false;
            }
            FocusPhase::Running => {
                self.phase = FocusPhase::Paused;
                self.last_tick = None;
            }
            FocusPhase::Paused => {
                self.phase = FocusPhase::Running;
                self.last_tick = Some(now);
            }
        }
    }

    pub fn reset(&mut self) {
        self.phase = FocusPhase::Idle;
        self.total_secs = self.preset_minutes as u64 * 60;
        self.remaining_secs = self.total_secs;
        self.last_tick = None;
        self.finished_at = None;
        self.alert_dismissed = false;
    }

    pub fn set_preset(&mut self, minutes: u32) {
        let mins = minutes.clamp(1, 180);
        self.preset_minutes = mins;
        if matches!(
            self.phase,
            FocusPhase::Idle | FocusPhase::Paused | FocusPhase::Finished
        ) {
            self.total_secs = mins as u64 * 60;
            self.remaining_secs = self.total_secs;
            self.last_tick = None;
            if self.phase != FocusPhase::Idle {
                self.phase = FocusPhase::Idle;
                self.finished_at = None;
                self.alert_dismissed = false;
            }
        }
    }

    pub fn dismiss_alert(&mut self) {
        self.alert_dismissed = true;
    }

    /// Returns `(display_changed, just_finished)`.
    pub fn tick(&mut self, now: Instant) -> (bool, bool) {
        if self.phase != FocusPhase::Running {
            return (false, false);
        }
        let Some(prev) = self.last_tick else {
            self.last_tick = Some(now);
            return (false, false);
        };
        let elapsed_secs = now.saturating_duration_since(prev).as_secs();
        if elapsed_secs == 0 {
            return (false, false);
        }
        self.last_tick = Some(prev + Duration::from_secs(elapsed_secs));
        if elapsed_secs >= self.remaining_secs {
            self.remaining_secs = 0;
            self.phase = FocusPhase::Finished;
            self.last_tick = None;
            self.finished_at = Some(now);
            self.alert_dismissed = false;
            (true, true)
        } else {
            self.remaining_secs -= elapsed_secs;
            (true, false)
        }
    }

    pub fn format_mmss(&self) -> String {
        format!("{:02}:{:02}", self.remaining_secs / 60, self.remaining_secs % 60)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IslandMode {
    Slim,
    Standby,
    Preview,
    CompactMusic,
    SplitMusicPrayer,
    PrayerAlert,
    FocusAlert,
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
    pub fn for_mode_and_config(mode: IslandMode, show_date_in_standby: bool) -> Self {
        match mode {
            IslandMode::Slim => Self {
                width: 74.0,
                height: 22.0,
                corner_radius: 11.0,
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
            IslandMode::FocusAlert => Self {
                width: 334.0,
                height: 56.0,
                corner_radius: 22.0,
            },
            IslandMode::NotificationToast => Self {
                width: 368.0,
                height: 66.0,
                corner_radius: 22.0,
            },
            IslandMode::Expanded(tab) => {
                let h = match tab {
                    ExpandedTab::Music => 252.0,
                    ExpandedTab::Calendar => 272.0,
                    ExpandedTab::Prayer => 216.0,
                    ExpandedTab::Focus => 214.0,
                    ExpandedTab::Weather => 226.0,
                    ExpandedTab::Notifications => 222.0,
                    ExpandedTab::Controls => 244.0,
                };
                Self {
                    width: 464.0,
                    height: h,
                    corner_radius: 24.0,
                }
            }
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
pub enum PrayerLoadState {
    Loading,
    Ready {
        today: DailyPrayerSchedule,
        tomorrow: DailyPrayerSchedule,
        source: PrayerSource,
    },
}

pub struct IslandState {
    pub config: AppConfig,
    pub visible: bool,
    pub fullscreen: bool,
    pub slim_context: bool,
    pub hover_active: bool,
    pub expanded: bool,
    pub expanded_at: Instant,
    pub collapsed_at: Instant,
    pub active_tab: ExpandedTab,
    pub focused_control_index: Option<usize>,

    pub media: Option<MediaSnapshot>,
    pub lyrics: LyricsState,
    pub lyrics_track_key: String,

    pub prayer: PrayerLoadState,
    pub prayer_alert: Option<PrayerAlert>,

    pub weather: WeatherState,
    pub controls: ControlsSnapshot,
    pub calendar_year: i32,
    pub calendar_month: u32,
    pub selected_date: NaiveDate,
    pub tasks: TaskStore,
    pub task_input_active: bool,
    pub task_draft: String,
    pub focus: FocusTimerState,

    pub notification_access: NotificationAccessState,
    pub recent_notifications: VecDeque<NotificationItem>,
    pub active_toast: Option<ActiveToast>,

    pub width_spring: Spring,
    pub height_spring: Spring,
    pub radius_spring: Spring,
    pub tab_anim: Spring,
    pub tab_slide_dir: f32,
    pub current_mode: IslandMode,
}

impl IslandState {
    pub fn new(config: AppConfig) -> Self {
        let now_local = Local::now();
        let geom = PillGeometry::for_mode_and_config(
            IslandMode::Standby,
            config.island.show_date_in_standby,
        );
        let mut tab_anim = Spring::new(1.0);
        tab_anim.stiffness = 460.0;
        tab_anim.damping = 34.0;
        let initial_visible = config.island.enabled;
        let initial_focus_mins = config.island.focus_minutes;
        Self {
            config,
            visible: initial_visible,
            fullscreen: false,
            slim_context: false,
            hover_active: false,
            expanded: false,
            expanded_at: Instant::now(),
            collapsed_at: Instant::now(),
            active_tab: ExpandedTab::Calendar,
            focused_control_index: None,
            media: None,
            lyrics: LyricsState::Idle,
            lyrics_track_key: String::new(),
            prayer: PrayerLoadState::Loading,
            prayer_alert: None,
            weather: WeatherState::Loading,
            controls: ControlsSnapshot::default(),
            calendar_year: now_local.year(),
            calendar_month: now_local.month(),
            selected_date: now_local.date_naive(),
            tasks: TaskStore::load(&tasks_path()),
            task_input_active: false,
            task_draft: String::new(),
            focus: FocusTimerState::new(initial_focus_mins),
            notification_access: NotificationAccessState::Unavailable(
                "Memeriksa izin notifikasi...".to_string(),
            ),
            recent_notifications: VecDeque::new(),
            active_toast: None,
            width_spring: Spring::new(geom.width),
            height_spring: Spring::new(geom.height),
            radius_spring: Spring::new(geom.corner_radius),
            tab_anim,
            tab_slide_dir: 1.0,
            current_mode: IslandMode::Standby,
        }
    }

    pub fn visible_tabs(&self) -> Vec<ExpandedTab> {
        let mut tabs = Vec::with_capacity(6);
        if self.is_media_playing() {
            tabs.push(ExpandedTab::Music);
        }
        tabs.extend_from_slice(&ExpandedTab::BASE_TABS);
        tabs
    }

    pub fn ensure_valid_active_tab(&mut self) {
        if self.active_tab == ExpandedTab::Music && !self.is_media_playing() {
            self.active_tab = ExpandedTab::Calendar;
        }
    }

    pub fn switch_tab(&mut self, next: ExpandedTab) {
        if next == ExpandedTab::Music && !self.is_media_playing() {
            return;
        }
        let tabs = self.visible_tabs();
        let old_pos = tabs.iter().position(|t| *t == self.active_tab).unwrap_or(0);
        let new_pos = tabs.iter().position(|t| *t == next).unwrap_or(old_pos);
        if next != self.active_tab {
            self.tab_slide_dir = if new_pos >= old_pos { 1.0 } else { -1.0 };
            self.tab_anim.snap(0.0);
            self.tab_anim.set_target(1.0);
        }
        self.active_tab = next;
        self.expanded = true;
        self.task_input_active = false;
    }

    pub fn step_calendar_month(&mut self, delta: i32) {
        let (y, m) = step_month(self.calendar_year, self.calendar_month, delta);
        self.calendar_year = y;
        self.calendar_month = m;
    }

    pub fn select_calendar_date(&mut self, date: NaiveDate) {
        self.selected_date = date;
        self.calendar_year = date.year();
        self.calendar_month = date.month();
        self.task_input_active = false;
    }

    pub fn reset_calendar_today(&mut self, today: NaiveDate) {
        self.selected_date = today;
        self.calendar_year = today.year();
        self.calendar_month = today.month();
        self.task_input_active = false;
    }

    pub fn open_expanded_from_hover(&mut self) {
        self.expanded = true;
        self.hover_active = false;
        self.expanded_at = Instant::now();
        self.focused_control_index = None;
        if self.is_media_playing()
            && matches!(self.current_mode, IslandMode::CompactMusic | IslandMode::SplitMusicPrayer)
        {
            self.active_tab = ExpandedTab::Music;
        } else {
            self.active_tab = ExpandedTab::Calendar;
        }
        self.tab_anim.snap(1.0);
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
            || self.focus.is_running()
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
            let tab = if self.active_tab == ExpandedTab::Music && !self.is_media_playing() {
                ExpandedTab::Calendar
            } else {
                self.active_tab
            };
            return IslandMode::Expanded(tab);
        }
        if self.is_prayer_alert_active(now) {
            return IslandMode::PrayerAlert;
        }
        if self.focus.is_alert_active(now) {
            return IslandMode::FocusAlert;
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
        self.ensure_valid_active_tab();
        let new_visible = self.is_visible(now);
        let new_mode = self.target_mode(now_dt, now);
        let mut geom = PillGeometry::for_mode_and_config(new_mode, self.config.island.show_date_in_standby);
        if self.focus.is_running() {
            match new_mode {
                IslandMode::Slim => geom.width = 106.0,
                IslandMode::Standby => {
                    geom.width = if self.config.island.show_date_in_standby {
                        204.0
                    } else {
                        142.0
                    };
                }
                _ => {}
            }
        }
        let changed = new_visible != self.visible
            || new_mode != self.current_mode
            || (self.width_spring.target - geom.width).abs() > 0.1;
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
        let m4 = self.tab_anim.step(dt_secs, reduced_motion);
        m1 || m2 || m3 || m4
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
                || self.current_mode == IslandMode::FocusAlert
                || self.current_mode == IslandMode::NotificationToast
            {
                return 1;
            }
            return 0;
        }
        // visible tabs + settings button + close button
        self.visible_tabs().len() + 2
    }

    pub fn move_focus(&mut self, delta: isize) {
        let count = self.focusable_count();
        if count == 0 {
            self.focused_control_index = None;
            return;
        }
        let next = match self.focused_control_index {
            None => {
                if delta >= 0 { 0 } else { count - 1 }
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
                IslandMode::FocusAlert => Some(UiAction::DismissFocusAlert),
                IslandMode::NotificationToast => self
                    .active_toast
                    .as_ref()
                    .map(|t| UiAction::DismissNotification(t.item.id)),
                _ => Some(UiAction::ToggleExpand),
            };
        }
        let tabs = self.visible_tabs();
        if idx < tabs.len() {
            Some(UiAction::SwitchTab(tabs[idx]))
        } else if idx == tabs.len() {
            Some(UiAction::OpenSettings)
        } else if idx == tabs.len() + 1 {
            Some(UiAction::Collapse)
        } else {
            None
        }
    }

    pub fn collapse(&mut self) {
        self.expanded = false;
        self.hover_active = false;
        self.focused_control_index = None;
        self.task_input_active = false;
        self.collapsed_at = Instant::now();
    }

    pub fn toggle_expand(&mut self) {
        if self.expanded {
            self.collapse();
        } else {
            self.expanded = true;
            self.expanded_at = Instant::now();
            self.focused_control_index = Some(0);
            if self.is_media_playing() {
                self.active_tab = ExpandedTab::Music;
            } else {
                self.ensure_valid_active_tab();
            }
            self.tab_anim.snap(1.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::prayer::offline::calculate_kemenag_schedule;
    use chrono::NaiveDate;

    fn make_state() -> IslandState {
        let mut s = IslandState::new(AppConfig::default());
        let d1 = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        let d2 = NaiveDate::from_ymd_opt(2026, 12, 30).unwrap();
        let today = calculate_kemenag_schedule(d1, -6.2088, 106.8456, 7);
        let tomorrow = calculate_kemenag_schedule(d2, -6.2088, 106.8456, 7);
        s.prayer = PrayerLoadState::Ready {
            today,
            tomorrow,
            source: PrayerSource::OfflineKemenagFallback,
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

        assert_eq!(state.target_mode(within_15m, t0), IslandMode::SplitMusicPrayer);
        assert_eq!(state.target_mode(outside_15m, t0), IslandMode::CompactMusic);
    }

    #[test]
    fn keyboard_focus_and_escape_collapse() {
        let mut state = make_state();
        state.toggle_expand();
        assert!(state.expanded);
        assert_eq!(state.focused_control_index, Some(0));
        assert_eq!(state.activate_focused(), Some(UiAction::SwitchTab(ExpandedTab::Calendar)));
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
    fn music_tab_hidden_when_not_playing_and_tab_slide_animates() {
        let mut state = make_state();
        assert!(!state.visible_tabs().contains(&ExpandedTab::Music));
        state.active_tab = ExpandedTab::Music;
        state.ensure_valid_active_tab();
        assert_eq!(state.active_tab, ExpandedTab::Calendar);

        state.media = Some(playing_media());
        assert_eq!(state.visible_tabs()[0], ExpandedTab::Music);

        state.switch_tab(ExpandedTab::Prayer);
        assert_eq!(state.active_tab, ExpandedTab::Prayer);
        assert_eq!(state.tab_anim.value, 0.0);
        assert_eq!(state.tab_anim.target, 1.0);
        assert_eq!(state.tab_slide_dir, 1.0);

        state.switch_tab(ExpandedTab::Music);
        assert_eq!(state.tab_slide_dir, -1.0);
    }

    #[test]
    fn slim_mode_uses_compact_clock_pill_and_respects_overrides() {
        let mut state = make_state();
        state.media = Some(playing_media());
        let d = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        let now_dt = NaiveDateTime::new(d, NaiveTime::from_hms_opt(10, 0, 0).unwrap());
        let t0 = Instant::now();

        state.slim_context = true;
        assert_eq!(state.target_mode(now_dt, t0), IslandMode::Slim);
        let geom = PillGeometry::for_mode_and_config(IslandMode::Slim, true);
        assert_eq!(geom.width, 74.0);
        assert_eq!(geom.height, 22.0);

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

        state.config.island.auto_slim_on_maximized = false;
        assert_eq!(state.target_mode(now_dt, t0), IslandMode::CompactMusic);
    }

    #[test]
    fn calendar_select_date_jumps_month_and_resets_today() {
        let mut state = make_state();
        let target = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
        state.select_calendar_date(target);
        assert_eq!(state.selected_date, target);
        assert_eq!(state.calendar_year, 2027);
        assert_eq!(state.calendar_month, 1);

        let today = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        state.reset_calendar_today(today);
        assert_eq!(state.selected_date, today);
        assert_eq!(state.calendar_year, 2026);
        assert_eq!(state.calendar_month, 12);
    }

    #[test]
    fn open_expanded_from_hover_picks_music_only_from_music_pill() {
        let mut state = make_state();
        state.media = Some(playing_media());
        state.current_mode = IslandMode::Slim;
        state.open_expanded_from_hover();
        assert!(state.expanded);
        assert_eq!(state.active_tab, ExpandedTab::Calendar);

        state.collapse();
        state.current_mode = IslandMode::CompactMusic;
        state.open_expanded_from_hover();
        assert_eq!(state.active_tab, ExpandedTab::Music);

        state.collapse();
        state.media = None;
        state.current_mode = IslandMode::Standby;
        state.open_expanded_from_hover();
        assert_eq!(state.active_tab, ExpandedTab::Calendar);
    }

    #[test]
    fn disabled_island_is_never_visible_even_with_alerts_or_expand() {
        let mut cfg = AppConfig::default();
        cfg.island.enabled = false;
        let mut state = IslandState::new(cfg);
        let t0 = Instant::now();
        assert!(!state.visible);
        assert!(!state.is_visible(t0));
        state.prayer_alert = Some(PrayerAlert {
            name: PrayerName::Maghrib,
            time: NaiveTime::from_hms_opt(18, 10, 0).unwrap(),
            shown_at: t0,
            dismissed: false,
        });
        state.expanded = true;
        assert!(!state.is_visible(t0));
    }

    #[test]
    fn focus_timer_counts_down_pauses_resumes_and_finishes() {
        let mut f = FocusTimerState::new(1);
        let t0 = Instant::now();
        assert_eq!(f.remaining_secs, 60);
        assert_eq!(f.tick(t0 + Duration::from_secs(5)), (false, false));

        f.start_or_pause(t0);
        assert!(f.is_running());
        assert_eq!(f.tick(t0 + Duration::from_secs(10)), (true, false));
        assert_eq!(f.remaining_secs, 50);
        assert_eq!(f.format_mmss(), "00:50");

        f.start_or_pause(t0 + Duration::from_secs(12));
        assert_eq!(f.phase, FocusPhase::Paused);
        assert_eq!(f.tick(t0 + Duration::from_secs(20)), (false, false));
        assert_eq!(f.remaining_secs, 50);

        let t1 = t0 + Duration::from_secs(20);
        f.start_or_pause(t1);
        assert_eq!(f.tick(t1 + Duration::from_secs(50)), (true, true));
        assert_eq!(f.phase, FocusPhase::Finished);
        assert!(f.is_alert_active(t1 + Duration::from_secs(51)));
        assert!(!f.is_alert_active(t1 + Duration::from_secs(57)));
    }

    #[test]
    fn focus_alert_mode_and_dismiss() {
        let mut state = make_state();
        let d = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        let now_dt = NaiveDateTime::new(d, NaiveTime::from_hms_opt(10, 0, 0).unwrap());
        let t0 = Instant::now();
        state.focus.set_preset(15);
        state.focus.start_or_pause(t0);
        assert_eq!(state.focus.tick(t0 + Duration::from_secs(15 * 60)), (true, true));
        assert_eq!(
            state.target_mode(now_dt, t0 + Duration::from_secs(15 * 60)),
            IslandMode::FocusAlert
        );
        state.focus.dismiss_alert();
        assert_eq!(
            state.target_mode(now_dt, t0 + Duration::from_secs(15 * 60)),
            IslandMode::Standby
        );
    }

    #[test]
    fn toggle_expand_collapse_clears_task_input_and_sets_cooldown() {
        let mut state = make_state();
        state.toggle_expand();
        state.task_input_active = true;
        let before = Instant::now();
        state.toggle_expand();
        assert!(!state.expanded);
        assert!(!state.task_input_active);
        assert!(state.collapsed_at >= before);
    }

    #[test]
    fn focus_set_preset_while_paused_resets_duration() {
        let mut f = FocusTimerState::new(25);
        let t0 = Instant::now();
        f.start_or_pause(t0);
        f.tick(t0 + Duration::from_secs(10));
        f.start_or_pause(t0 + Duration::from_secs(10));
        assert_eq!(f.phase, FocusPhase::Paused);
        f.set_preset(45);
        assert_eq!(f.phase, FocusPhase::Idle);
        assert_eq!(f.remaining_secs, 45 * 60);
        assert_eq!(f.total_secs, 45 * 60);
    }
}
