use super::{DailyPrayerSchedule, PrayerName};
use chrono::{Datelike, NaiveDate, NaiveTime};

/// Pure-Rust astronomical prayer time calculation using Kemenag RI parameters:
/// - Fajr (Subuh): 20.0 degrees below horizon
/// - Isha (Isya): 18.0 degrees below horizon
/// - Asr (Ashar): Shafii shadow factor 1.0
/// - Ihtiyat safety margin: +2 minutes rounded up
pub fn calculate_kemenag_schedule(
    date: NaiveDate,
    lat_deg: f64,
    lon_deg: f64,
    tz_hours: i32,
) -> DailyPrayerSchedule {
    let lat_deg = if lat_deg.is_finite() {
        lat_deg.clamp(-66.0, 66.0)
    } else {
        -6.2088
    };
    let lon_deg = if lon_deg.is_finite() {
        lon_deg.clamp(-180.0, 180.0)
    } else {
        106.8456
    };
    let jd = julian_day(date.year(), date.month(), date.day());
    let d = jd - 2_451_545.0;

    // Solar coordinates (low-precision NOAA/Meeus approximation, accurate within ~1 min).
    let g = (357.529 + 0.985_600_28 * d).rem_euclid(360.0);
    let q = (280.459 + 0.985_647_36 * d).rem_euclid(360.0);
    let l = (q + 1.915 * sin_deg(g) + 0.020 * sin_deg(2.0 * g)).rem_euclid(360.0);
    let e = 23.439 - 0.000_000_36 * d;

    let ra_deg = atan2_deg(cos_deg(e) * sin_deg(l), cos_deg(l));
    let mut ra_hours = ra_deg / 15.0;
    if ra_hours < 0.0 {
        ra_hours += 24.0;
    }
    let decl_deg = asin_deg(sin_deg(e) * sin_deg(l));
    let eq_time_hours = normalize_hours_signed(q / 15.0 - ra_hours);

    let dhuhr_hours = 12.0 + tz_hours as f64 - lon_deg / 15.0 - eq_time_hours;
    let fajr_offset = hour_angle_hours(lat_deg, decl_deg, -20.0);
    let sunset_offset = hour_angle_hours(lat_deg, decl_deg, -0.8333);
    let isha_offset = hour_angle_hours(lat_deg, decl_deg, -18.0);
    let asr_alt = acot_deg(1.0 + tan_deg((lat_deg - decl_deg).abs()));
    let asr_offset = hour_angle_hours(lat_deg, decl_deg, asr_alt);

    // Apply Kemenag +2 min ihtiyat margin and ceil to whole minute.
    let fajr = hours_to_time_ihtiyat(dhuhr_hours - fajr_offset, 2.0);
    let dhuhr = hours_to_time_ihtiyat(dhuhr_hours, 2.0);
    let asr = hours_to_time_ihtiyat(dhuhr_hours + asr_offset, 2.0);
    let maghrib = hours_to_time_ihtiyat(dhuhr_hours + sunset_offset, 2.0);
    let isha = hours_to_time_ihtiyat(dhuhr_hours + isha_offset, 2.0);

    DailyPrayerSchedule {
        date,
        times: [
            (PrayerName::Subuh, fajr),
            (PrayerName::Dzuhur, dhuhr),
            (PrayerName::Ashar, asr),
            (PrayerName::Maghrib, maghrib),
            (PrayerName::Isya, isha),
        ],
    }
}

fn julian_day(year: i32, month: u32, day: u32) -> f64 {
    let (mut y, mut m) = (year as f64, month as f64);
    if month <= 2 {
        y -= 1.0;
        m += 12.0;
    }
    let a = (y / 100.0).floor();
    let b = 2.0 - a + (a / 4.0).floor();
    (365.25 * (y + 4716.0)).floor() + (30.6001 * (m + 1.0)).floor() + day as f64 + b - 1524.5
}

fn hour_angle_hours(lat_deg: f64, decl_deg: f64, alt_deg: f64) -> f64 {
    let num = sin_deg(alt_deg) - sin_deg(lat_deg) * sin_deg(decl_deg);
    let den = cos_deg(lat_deg) * cos_deg(decl_deg);
    if den.abs() < 1e-9 {
        return 0.0;
    }
    let cos_h = (num / den).clamp(-1.0, 1.0);
    acos_deg(cos_h) / 15.0
}

fn normalize_hours_signed(h: f64) -> f64 {
    if !h.is_finite() {
        return 0.0;
    }
    (h + 12.0).rem_euclid(24.0) - 12.0
}

fn hours_to_time_ihtiyat(hours: f64, ihtiyat_minutes: f64) -> NaiveTime {
    let total_mins = (hours * 60.0 + ihtiyat_minutes).ceil() as i32;
    let wrapped = total_mins.rem_euclid(24 * 60) as u32;
    NaiveTime::from_hms_opt(wrapped / 60, wrapped % 60, 0).unwrap_or(NaiveTime::MIN)
}

fn sin_deg(d: f64) -> f64 {
    d.to_radians().sin()
}

fn cos_deg(d: f64) -> f64 {
    d.to_radians().cos()
}

fn tan_deg(d: f64) -> f64 {
    d.to_radians().tan()
}

fn asin_deg(v: f64) -> f64 {
    v.clamp(-1.0, 1.0).asin().to_degrees()
}

fn acos_deg(v: f64) -> f64 {
    v.clamp(-1.0, 1.0).acos().to_degrees()
}

fn atan2_deg(y: f64, x: f64) -> f64 {
    y.atan2(x).to_degrees()
}

fn acot_deg(x: f64) -> f64 {
    (1.0 / x).atan().to_degrees()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Timelike;

    fn mins(t: NaiveTime) -> u32 {
        t.hour() * 60 + t.minute()
    }

    #[test]
    fn jakarta_kemenag_times_within_realistic_bounds_across_seasons() {
        let dates = [
            NaiveDate::from_ymd_opt(2026, 3, 21).unwrap(),
            NaiveDate::from_ymd_opt(2026, 6, 21).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 21).unwrap(),
        ];
        for date in dates {
            let sched = calculate_kemenag_schedule(date, -6.2088, 106.8456, 7);
            let subuh = mins(sched.time_of(PrayerName::Subuh));
            let dzuhur = mins(sched.time_of(PrayerName::Dzuhur));
            let ashar = mins(sched.time_of(PrayerName::Ashar));
            let maghrib = mins(sched.time_of(PrayerName::Maghrib));
            let isya = mins(sched.time_of(PrayerName::Isya));

            assert!((245..=290).contains(&subuh), "subuh={subuh} on {date}");
            assert!((700..=735).contains(&dzuhur), "dzuhur={dzuhur} on {date}");
            assert!((895..=935).contains(&ashar), "ashar={ashar} on {date}");
            assert!((1065..=1100).contains(&maghrib), "maghrib={maghrib} on {date}");
            assert!((1135..=1175).contains(&isya), "isya={isya} on {date}");
            assert!(subuh < dzuhur && dzuhur < ashar && ashar < maghrib && maghrib < isya);
        }
    }

    #[test]
    fn non_finite_polar_and_eastern_tz_terminate_cleanly() {
        let d = NaiveDate::from_ymd_opt(2026, 6, 21).unwrap();
        let inf = calculate_kemenag_schedule(d, f64::INFINITY, f64::NEG_INFINITY, 7);
        let nan = calculate_kemenag_schedule(d, f64::NAN, f64::NAN, 7);
        let pole = calculate_kemenag_schedule(d, 90.0, 0.0, 0);
        let wita = calculate_kemenag_schedule(d, -8.65, 115.22, 8);
        let wit = calculate_kemenag_schedule(d, -2.53, 140.72, 9);
        assert_eq!(inf.times, nan.times);
        assert!(pole.time_of(PrayerName::Dzuhur) < NaiveTime::from_hms_opt(23, 59, 0).unwrap());
        assert!(wita.time_of(PrayerName::Subuh) < wita.time_of(PrayerName::Maghrib));
        assert!(wit.time_of(PrayerName::Subuh) < wit.time_of(PrayerName::Maghrib));
    }
}
