pub mod myquran;
pub mod offline;

use crate::config::PrayerConfig;
use crate::events::AppEvent;
use chrono::{DateTime, Datelike, Duration as ChronoDuration, Local, NaiveDate, NaiveDateTime, NaiveTime};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PrayerName {
    Subuh,
    Dzuhur,
    Ashar,
    Maghrib,
    Isya,
}

impl PrayerName {
    pub fn label(self) -> &'static str {
        match self {
            PrayerName::Subuh => "Subuh",
            PrayerName::Dzuhur => "Dzuhur",
            PrayerName::Ashar => "Ashar",
            PrayerName::Maghrib => "Maghrib",
            PrayerName::Isya => "Isya",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrayerSource {
    MyQuranApi,
    OfflineKemenagFallback,
}

impl PrayerSource {
    pub fn label(self) -> &'static str {
        match self {
            PrayerSource::MyQuranApi => "Kemenag API",
            PrayerSource::OfflineKemenagFallback => "Mode offline",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyPrayerSchedule {
    pub date: NaiveDate,
    pub times: [(PrayerName, NaiveTime); 5],
}

impl DailyPrayerSchedule {
    pub fn time_of(&self, name: PrayerName) -> NaiveTime {
        self.times
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, t)| *t)
            .unwrap_or(NaiveTime::MIN)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrayerStatus {
    pub next_name: PrayerName,
    pub next_time: NaiveTime,
    pub remaining_secs: i64,
    pub in_countdown: bool,
    pub arrived_now: Option<(PrayerName, NaiveTime)>,
}

pub fn next_prayer_status(
    today: &DailyPrayerSchedule,
    tomorrow: &DailyPrayerSchedule,
    now: NaiveDateTime,
    countdown_minutes: u32,
) -> PrayerStatus {
    let arrived_now = today.times.iter().find_map(|(name, t)| {
        let dt = NaiveDateTime::new(today.date, *t);
        let diff = (now - dt).num_seconds();
        if (0..60).contains(&diff) {
            Some((*name, *t))
        } else {
            None
        }
    });

    for (name, t) in today.times {
        let dt = NaiveDateTime::new(today.date, t);
        let remaining_secs = (dt - now).num_seconds();
        if remaining_secs > 0 {
            return PrayerStatus {
                next_name: name,
                next_time: t,
                remaining_secs,
                in_countdown: remaining_secs <= countdown_minutes as i64 * 60,
                arrived_now,
            };
        }
    }

    let next_name = PrayerName::Subuh;
    let next_time = tomorrow.time_of(PrayerName::Subuh);
    let tomorrow_dt = NaiveDateTime::new(tomorrow.date, next_time);
    let remaining_secs = (tomorrow_dt - now).num_seconds().max(0);
    PrayerStatus {
        next_name,
        next_time,
        remaining_secs,
        in_countdown: remaining_secs > 0 && remaining_secs <= countdown_minutes as i64 * 60,
        arrived_now,
    }
}

pub fn format_countdown(remaining_secs: i64) -> String {
    let s = remaining_secs.max(0);
    let hours = s / 3600;
    let mins = (s % 3600) / 60;
    let secs = s % 60;
    if hours > 0 {
        format!("{hours}j {mins:02}m")
    } else if mins > 0 {
        format!("{mins}m {secs:02}d")
    } else {
        format!("{secs}d")
    }
}

#[derive(Debug, Clone)]
pub enum PrayerWorkerCmd {
    UpdateConfig(PrayerConfig),
}

pub struct PrayerService {
    tx: Sender<PrayerWorkerCmd>,
}

impl PrayerService {
    pub fn spawn(
        cache_root: PathBuf,
        initial_cfg: PrayerConfig,
        app_tx: Sender<AppEvent>,
    ) -> Self {
        let (tx, rx): (Sender<PrayerWorkerCmd>, Receiver<PrayerWorkerCmd>) = mpsc::channel();
        thread::spawn(move || run_prayer_worker(cache_root, initial_cfg, rx, app_tx));
        Self { tx }
    }

    pub fn update_config(&self, cfg: PrayerConfig) {
        let _ = self.tx.send(PrayerWorkerCmd::UpdateConfig(cfg));
    }
}

fn load_month_with_fallback(
    cache_root: &PathBuf,
    cfg: &PrayerConfig,
    year: i32,
    month: u32,
) -> (Vec<DailyPrayerSchedule>, PrayerSource, Option<String>) {
    if let Some(cached) = myquran::read_monthly_cache(cache_root, &cfg.city_id, year, month) {
        return (cached, PrayerSource::MyQuranApi, None);
    }
    match myquran::fetch_monthly_schedule(&cfg.city_id, year, month) {
        Ok(days) => {
            myquran::write_monthly_cache(cache_root, &cfg.city_id, year, month, &days);
            (days, PrayerSource::MyQuranApi, None)
        }
        Err(err) => {
            let mut fallback_days = Vec::with_capacity(31);
            let mut day = 1u32;
            while let Some(d) = NaiveDate::from_ymd_opt(year, month, day) {
                fallback_days.push(offline::calculate_kemenag_schedule(
                    d,
                    cfg.latitude,
                    cfg.longitude,
                    cfg.timezone_offset_hours,
                ));
                day += 1;
            }
            (
                fallback_days,
                PrayerSource::OfflineKemenagFallback,
                Some(err),
            )
        }
    }
}

fn run_prayer_worker(
    cache_root: PathBuf,
    mut cfg: PrayerConfig,
    rx: Receiver<PrayerWorkerCmd>,
    app_tx: Sender<AppEvent>,
) {
    let mut loaded_key: Option<(String, i32, u32, u32)> = None;
    let mut loaded_source = PrayerSource::OfflineKemenagFallback;
    let mut last_offline_retry: Option<std::time::Instant> = None;
    let mut today_sched: Option<DailyPrayerSchedule> = None;
    let mut tomorrow_sched: Option<DailyPrayerSchedule> = None;
    let mut last_fired: Option<(NaiveDate, PrayerName)> = None;

    loop {
        if cfg.enabled {
            let now: DateTime<Local> = Local::now();
            let today = now.date_naive();
            let tomorrow = today + ChronoDuration::days(1);
            let key = (cfg.city_id.clone(), today.year(), today.month(), today.day());
            let offline_retry_due = loaded_source == PrayerSource::OfflineKemenagFallback
                && last_offline_retry
                    .map(|t| t.elapsed() >= Duration::from_secs(900))
                    .unwrap_or(true);

            if loaded_key.as_ref() != Some(&key) || offline_retry_due {
                let (days, src, _err) =
                    load_month_with_fallback(&cache_root, &cfg, today.year(), today.month());

                let t_sched = days
                    .iter()
                    .find(|d| d.date == today)
                    .cloned()
                    .unwrap_or_else(|| {
                        offline::calculate_kemenag_schedule(
                            today,
                            cfg.latitude,
                            cfg.longitude,
                            cfg.timezone_offset_hours,
                        )
                    });

                let tm_sched = if tomorrow.month() == today.month() {
                    days.iter().find(|d| d.date == tomorrow).cloned()
                } else {
                    let (next_days, _, _) = load_month_with_fallback(
                        &cache_root,
                        &cfg,
                        tomorrow.year(),
                        tomorrow.month(),
                    );
                    next_days.iter().find(|d| d.date == tomorrow).cloned()
                }
                .unwrap_or_else(|| {
                    offline::calculate_kemenag_schedule(
                        tomorrow,
                        cfg.latitude,
                        cfg.longitude,
                        cfg.timezone_offset_hours,
                    )
                });

                today_sched = Some(t_sched.clone());
                tomorrow_sched = Some(tm_sched.clone());
                loaded_key = Some(key);
                loaded_source = src;
                last_offline_retry = if src == PrayerSource::OfflineKemenagFallback {
                    Some(std::time::Instant::now())
                } else {
                    None
                };

                if app_tx
                    .send(AppEvent::PrayerScheduleUpdated {
                        today: t_sched,
                        tomorrow: tm_sched,
                        source: src,
                    })
                    .is_err()
                {
                    break;
                }
            }

            if let (Some(t), Some(tm)) = (&today_sched, &tomorrow_sched) {
                let status = next_prayer_status(t, tm, now.naive_local(), cfg.countdown_minutes);
                if let Some((name, time)) = status.arrived_now {
                    let fire_key = (today, name);
                    if last_fired != Some(fire_key) {
                        last_fired = Some(fire_key);
                        if cfg.chime_enabled {
                            play_gentle_chime();
                        }
                        if app_tx.send(AppEvent::PrayerArrived { name, time }).is_err() {
                            break;
                        }
                    }
                }
            }
        }

        let wait = if cfg.enabled {
            Duration::from_secs(10)
        } else {
            Duration::from_secs(60)
        };
        match rx.recv_timeout(wait) {
            Ok(cmd) => {
                let mut pending = Some(cmd);
                while let Some(c) = pending.take().or_else(|| rx.try_recv().ok()) {
                    match c {
                        PrayerWorkerCmd::UpdateConfig(new_cfg) => {
                            let lat_changed = new_cfg.latitude.is_finite()
                                && (!cfg.latitude.is_finite()
                                    || (new_cfg.latitude - cfg.latitude).abs() > 1e-6);
                            let lon_changed = new_cfg.longitude.is_finite()
                                && (!cfg.longitude.is_finite()
                                    || (new_cfg.longitude - cfg.longitude).abs() > 1e-6);
                            if new_cfg.city_id != cfg.city_id
                                || lat_changed
                                || lon_changed
                                || new_cfg.timezone_offset_hours != cfg.timezone_offset_hours
                            {
                                loaded_key = None;
                                last_offline_retry = None;
                            }
                            cfg = new_cfg;
                        }
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

#[cfg(windows)]
pub fn play_gentle_chime() {
    use windows::Win32::System::Diagnostics::Debug::MessageBeep;
    use windows::Win32::UI::WindowsAndMessaging::MB_ICONASTERISK;
    unsafe {
        let _ = MessageBeep(MB_ICONASTERISK);
    }
}

#[cfg(not(windows))]
pub fn play_gentle_chime() {}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_day(date: NaiveDate) -> DailyPrayerSchedule {
        DailyPrayerSchedule {
            date,
            times: [
                (PrayerName::Subuh, NaiveTime::from_hms_opt(4, 15, 0).unwrap()),
                (PrayerName::Dzuhur, NaiveTime::from_hms_opt(11, 57, 0).unwrap()),
                (PrayerName::Ashar, NaiveTime::from_hms_opt(15, 23, 0).unwrap()),
                (PrayerName::Maghrib, NaiveTime::from_hms_opt(18, 10, 0).unwrap()),
                (PrayerName::Isya, NaiveTime::from_hms_opt(19, 26, 0).unwrap()),
            ],
        }
    }

    #[test]
    fn countdown_window_and_arrival_detection() {
        let d1 = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        let d2 = NaiveDate::from_ymd_opt(2026, 12, 30).unwrap();
        let today = sample_day(d1);
        let tomorrow = sample_day(d2);

        let t16 = NaiveDateTime::new(d1, NaiveTime::from_hms_opt(17, 54, 0).unwrap());
        let s16 = next_prayer_status(&today, &tomorrow, t16, 15);
        assert_eq!(s16.next_name, PrayerName::Maghrib);
        assert!(!s16.in_countdown);
        assert!(s16.arrived_now.is_none());

        let t15 = NaiveDateTime::new(d1, NaiveTime::from_hms_opt(17, 55, 0).unwrap());
        let s15 = next_prayer_status(&today, &tomorrow, t15, 15);
        assert_eq!(s15.next_name, PrayerName::Maghrib);
        assert!(s15.in_countdown);
        assert!(s15.arrived_now.is_none());

        let t0 = NaiveDateTime::new(d1, NaiveTime::from_hms_opt(18, 10, 12).unwrap());
        let s0 = next_prayer_status(&today, &tomorrow, t0, 15);
        assert_eq!(s0.next_name, PrayerName::Isya);
        assert_eq!(
            s0.arrived_now,
            Some((PrayerName::Maghrib, NaiveTime::from_hms_opt(18, 10, 0).unwrap()))
        );
    }

    #[test]
    fn midnight_rollover_targets_tomorrow_subuh() {
        let d1 = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        let d2 = NaiveDate::from_ymd_opt(2026, 12, 30).unwrap();
        let today = sample_day(d1);
        let tomorrow = sample_day(d2);

        let late = NaiveDateTime::new(d1, NaiveTime::from_hms_opt(23, 50, 0).unwrap());
        let status = next_prayer_status(&today, &tomorrow, late, 15);
        assert_eq!(status.next_name, PrayerName::Subuh);
        assert_eq!(status.next_time, NaiveTime::from_hms_opt(4, 15, 0).unwrap());
        assert_eq!(status.remaining_secs, (4 * 60 + 25) * 60);
    }

    #[test]
    fn post_sleep_past_tomorrow_does_not_trigger_countdown() {
        let d1 = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        let d2 = NaiveDate::from_ymd_opt(2026, 12, 30).unwrap();
        let d4 = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
        let status = next_prayer_status(
            &sample_day(d1),
            &sample_day(d2),
            NaiveDateTime::new(d4, NaiveTime::from_hms_opt(10, 0, 0).unwrap()),
            15,
        );
        assert_eq!(status.remaining_secs, 0);
        assert!(!status.in_countdown);
    }
}
