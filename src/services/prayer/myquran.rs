use super::{DailyPrayerSchedule, PrayerName};
use crate::services::{atomic_write_file, http_agent, percent_encode_uri};
use chrono::{NaiveDate, NaiveTime};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CityOption {
    pub id: String,
    pub lokasi: String,
}

#[derive(Debug, Deserialize)]
struct MyQuranMonthResponse {
    status: bool,
    data: Option<MyQuranMonthData>,
}

#[derive(Debug, Deserialize)]
struct MyQuranMonthData {
    jadwal: Vec<MyQuranDay>,
}

#[derive(Debug, Deserialize)]
struct MyQuranDay {
    date: String,
    subuh: String,
    dzuhur: String,
    ashar: String,
    maghrib: String,
    isya: String,
}

#[derive(Debug, Deserialize)]
struct MyQuranCitySearchResponse {
    status: bool,
    data: Option<Vec<CityOption>>,
}

#[derive(Debug, Serialize, Deserialize)]
struct CachedMonth {
    city_id: String,
    year: i32,
    month: u32,
    days: Vec<DailyPrayerSchedule>,
}

pub(crate) fn is_valid_city_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 16 && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

pub fn monthly_cache_path(cache_root: &Path, city_id: &str, year: i32, month: u32) -> Option<PathBuf> {
    if !is_valid_city_id(city_id) {
        return None;
    }
    Some(
        cache_root
            .join("prayer")
            .join(format!("{city_id}-{year}-{month:02}.json")),
    )
}

pub fn read_monthly_cache(
    cache_root: &Path,
    city_id: &str,
    year: i32,
    month: u32,
) -> Option<Vec<DailyPrayerSchedule>> {
    let path = monthly_cache_path(cache_root, city_id, year, month)?;
    let raw = fs::read_to_string(path).ok()?;
    let cached: CachedMonth = serde_json::from_str(&raw).ok()?;
    if cached.city_id == city_id && cached.year == year && cached.month == month && !cached.days.is_empty() {
        Some(cached.days)
    } else {
        None
    }
}

pub fn write_monthly_cache(
    cache_root: &Path,
    city_id: &str,
    year: i32,
    month: u32,
    days: &[DailyPrayerSchedule],
) {
    let Some(path) = monthly_cache_path(cache_root, city_id, year, month) else {
        return;
    };
    let payload = CachedMonth {
        city_id: city_id.to_string(),
        year,
        month,
        days: days.to_vec(),
    };
    if let Ok(json) = serde_json::to_string(&payload) {
        let _ = atomic_write_file(&path, json.as_bytes());
    }
}

pub fn parse_myquran_month_json(raw: &str) -> Result<Vec<DailyPrayerSchedule>, String> {
    let parsed: MyQuranMonthResponse =
        serde_json::from_str(raw).map_err(|e| format!("Format JSON MyQuran tidak valid: {e}"))?;
    if !parsed.status {
        return Err("API MyQuran mengembalikan status false".to_string());
    }
    let data = parsed
        .data
        .ok_or_else(|| "Data jadwal MyQuran kosong".to_string())?;
    let mut out = Vec::with_capacity(data.jadwal.len());
    for d in data.jadwal {
        let date = NaiveDate::parse_from_str(&d.date, "%Y-%m-%d")
            .map_err(|e| format!("Tanggal MyQuran tidak valid ({}): {e}", d.date))?;
        let times = [
            (PrayerName::Subuh, parse_hhmm(&d.subuh)?),
            (PrayerName::Dzuhur, parse_hhmm(&d.dzuhur)?),
            (PrayerName::Ashar, parse_hhmm(&d.ashar)?),
            (PrayerName::Maghrib, parse_hhmm(&d.maghrib)?),
            (PrayerName::Isya, parse_hhmm(&d.isya)?),
        ];
        out.push(DailyPrayerSchedule { date, times });
    }
    if out.is_empty() {
        return Err("Jadwal bulanan MyQuran kosong".to_string());
    }
    Ok(out)
}

fn parse_hhmm(s: &str) -> Result<NaiveTime, String> {
    let clean = s.trim();
    NaiveTime::parse_from_str(clean, "%H:%M")
        .or_else(|_| NaiveTime::parse_from_str(clean, "%H:%M:%S"))
        .map_err(|e| format!("Jam sholat tidak valid ({clean}): {e}"))
}

pub fn fetch_monthly_schedule(
    city_id: &str,
    year: i32,
    month: u32,
) -> Result<Vec<DailyPrayerSchedule>, String> {
    if !is_valid_city_id(city_id) {
        return Err("ID kota tidak valid".to_string());
    }
    let url = format!("https://api.myquran.com/v2/sholat/jadwal/{city_id}/{year}/{month:02}");
    let agent = http_agent(8);
    let resp = agent
        .get(&url)
        .call()
        .map_err(|e| format!("Gagal mengambil jadwal MyQuran: {e}"))?;
    let body = resp
        .into_string()
        .map_err(|e| format!("Gagal membaca respons MyQuran: {e}"))?;
    parse_myquran_month_json(&body)
}

pub fn search_cities(query: &str) -> Result<Vec<CityOption>, String> {
    let q = query.trim();
    if q.len() < 2 {
        return Ok(Vec::new());
    }
    let encoded = percent_encode_uri(q);
    let url = format!("https://api.myquran.com/v2/sholat/kota/cari/{encoded}");
    let agent = http_agent(6);
    let resp = agent
        .get(&url)
        .call()
        .map_err(|e| format!("Gagal mencari kota: {e}"))?;
    let body: MyQuranCitySearchResponse = resp
        .into_json()
        .map_err(|e| format!("Hasil pencarian kota tidak valid: {e}"))?;
    if !body.status {
        return Ok(Vec::new());
    }
    Ok(body.data.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_myquran_fixture_json() {
        let json = r#"{
          "status": true,
          "data": {
            "id": "1301",
            "lokasi": "KOTA JAKARTA",
            "jadwal": [
              {
                "date": "2026-12-29",
                "subuh": "04:15",
                "dzuhur": "11:57",
                "ashar": "15:23",
                "maghrib": "18:10",
                "isya": "19:26"
              }
            ]
          }
        }"#;
        let days = parse_myquran_month_json(json).expect("fixture should parse");
        assert_eq!(days.len(), 1);
        assert_eq!(days[0].date, NaiveDate::from_ymd_opt(2026, 12, 29).unwrap());
        assert_eq!(
            days[0].time_of(PrayerName::Maghrib),
            NaiveTime::from_hms_opt(18, 10, 0).unwrap()
        );
    }

    #[test]
    fn monthly_cache_round_trip() {
        let dir = std::env::temp_dir().join(format!("lily-land-prayer-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let day = DailyPrayerSchedule {
            date: NaiveDate::from_ymd_opt(2026, 12, 29).unwrap(),
            times: [
                (PrayerName::Subuh, NaiveTime::from_hms_opt(4, 15, 0).unwrap()),
                (PrayerName::Dzuhur, NaiveTime::from_hms_opt(11, 57, 0).unwrap()),
                (PrayerName::Ashar, NaiveTime::from_hms_opt(15, 23, 0).unwrap()),
                (PrayerName::Maghrib, NaiveTime::from_hms_opt(18, 10, 0).unwrap()),
                (PrayerName::Isya, NaiveTime::from_hms_opt(19, 26, 0).unwrap()),
            ],
        };
        write_monthly_cache(&dir, "1301", 2026, 12, &[day.clone()]);
        let loaded = read_monthly_cache(&dir, "1301", 2026, 12).expect("cache should exist");
        assert_eq!(loaded, vec![day]);
        assert!(read_monthly_cache(&dir, "1301", 2027, 1).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_invalid_and_traversal_city_ids() {
        let dir = std::env::temp_dir().join("lily-land-city-id-test");
        assert!(monthly_cache_path(&dir, "../evil", 2026, 12).is_none());
        assert!(monthly_cache_path(&dir, "1301/x", 2026, 12).is_none());
        assert!(monthly_cache_path(&dir, "", 2026, 12).is_none());
        assert!(fetch_monthly_schedule("../../evil", 2026, 12).is_err());
        assert!(monthly_cache_path(&dir, "1301", 2026, 12).is_some());
    }
}
