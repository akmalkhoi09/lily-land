use crate::events::AppEvent;
use crate::services::{atomic_write_file, http_agent, now_unix, percent_encode_uri};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

const CACHE_TTL_SECS: u64 = 30 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WeatherIcon {
    ClearDay,
    ClearNight,
    PartlyCloudy,
    Cloudy,
    Fog,
    Rain,
    Storm,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DailyForecast {
    pub date: NaiveDate,
    pub temp_min: f32,
    pub temp_max: f32,
    pub icon: WeatherIcon,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeatherSnapshot {
    pub temp_c: f32,
    pub feels_like_c: f32,
    pub humidity_pct: u8,
    pub wind_kmh: f32,
    pub condition_label: String,
    pub icon: WeatherIcon,
    pub forecast: Vec<DailyForecast>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum WeatherState {
    Loading,
    Ready(WeatherSnapshot),
    Error(String),
}

#[derive(Debug, Serialize, Deserialize)]
struct CachedWeather {
    fetched_at_unix: u64,
    snapshot: WeatherSnapshot,
}

#[derive(Debug, Deserialize)]
struct OpenMeteoResponse {
    current: OpenMeteoCurrent,
    daily: Option<OpenMeteoDaily>,
}

#[derive(Debug, Deserialize)]
struct OpenMeteoCurrent {
    temperature_2m: f32,
    relative_humidity_2m: f32,
    apparent_temperature: f32,
    is_day: Option<u8>,
    weather_code: u32,
    wind_speed_10m: f32,
}

#[derive(Debug, Deserialize)]
struct OpenMeteoDaily {
    time: Vec<String>,
    weather_code: Vec<u32>,
    temperature_2m_max: Vec<f32>,
    temperature_2m_min: Vec<f32>,
}

pub fn wmo_to_indonesian(code: u32, is_day: bool) -> (&'static str, WeatherIcon) {
    match code {
        0 => (
            "Cerah",
            if is_day {
                WeatherIcon::ClearDay
            } else {
                WeatherIcon::ClearNight
            },
        ),
        1 | 2 => ("Cerah berawan", WeatherIcon::PartlyCloudy),
        3 => ("Berawan", WeatherIcon::Cloudy),
        45 | 48 => ("Berkabut", WeatherIcon::Fog),
        51 | 53 | 55 | 56 | 57 => ("Gerimis", WeatherIcon::Rain),
        61 | 63 | 65 | 66 | 67 | 80 | 81 | 82 => ("Hujan", WeatherIcon::Rain),
        71 | 73 | 75 | 77 | 85 | 86 => ("Salju", WeatherIcon::Cloudy),
        95 | 96 | 99 => ("Badai petir", WeatherIcon::Storm),
        _ => ("Berawan", WeatherIcon::Cloudy),
    }
}

pub fn parse_open_meteo_json(raw: &str) -> Result<WeatherSnapshot, String> {
    let parsed: OpenMeteoResponse =
        serde_json::from_str(raw).map_err(|e| format!("Format JSON cuaca tidak valid: {e}"))?;
    let is_day = parsed.current.is_day.unwrap_or(1) == 1;
    let (label, icon) = wmo_to_indonesian(parsed.current.weather_code, is_day);

    let mut forecast = Vec::new();
    if let Some(daily) = parsed.daily {
        for i in 0..daily.time.len().min(3) {
            let Some(date) = NaiveDate::parse_from_str(&daily.time[i], "%Y-%m-%d").ok() else {
                continue;
            };
            let code = daily.weather_code.get(i).copied().unwrap_or(3);
            let (_, d_icon) = wmo_to_indonesian(code, true);
            forecast.push(DailyForecast {
                date,
                temp_min: daily.temperature_2m_min.get(i).copied().unwrap_or(0.0),
                temp_max: daily.temperature_2m_max.get(i).copied().unwrap_or(0.0),
                icon: d_icon,
            });
        }
    }

    Ok(WeatherSnapshot {
        temp_c: parsed.current.temperature_2m,
        feels_like_c: parsed.current.apparent_temperature,
        humidity_pct: parsed.current.relative_humidity_2m.round().clamp(0.0, 100.0) as u8,
        wind_kmh: parsed.current.wind_speed_10m,
        condition_label: label.to_string(),
        icon,
        forecast,
    })
}

fn cache_path(cache_root: &Path, lat: f64, lon: f64) -> PathBuf {
    let lat_k = (lat * 100.0).round() as i32;
    let lon_k = (lon * 100.0).round() as i32;
    cache_root
        .join("weather")
        .join(format!("{lat_k}_{lon_k}.json"))
}

fn read_cache(cache_root: &Path, lat: f64, lon: f64, unix: u64) -> Option<(u64, WeatherSnapshot)> {
    let raw = fs::read_to_string(cache_path(cache_root, lat, lon)).ok()?;
    let cached: CachedWeather = serde_json::from_str(&raw).ok()?;
    if unix.saturating_sub(cached.fetched_at_unix) <= CACHE_TTL_SECS {
        Some((cached.fetched_at_unix, cached.snapshot))
    } else {
        None
    }
}

fn write_cache(cache_root: &Path, lat: f64, lon: f64, snap: &WeatherSnapshot, unix: u64) {
    let path = cache_path(cache_root, lat, lon);
    let payload = CachedWeather {
        fetched_at_unix: unix,
        snapshot: snap.clone(),
    };
    if let Ok(json) = serde_json::to_string(&payload) {
        let _ = atomic_write_file(&path, json.as_bytes());
    }
}

#[derive(Debug, Deserialize)]
struct GeocodeResponse {
    results: Option<Vec<GeocodeResult>>,
}

#[derive(Debug, Deserialize)]
struct GeocodeResult {
    latitude: f64,
    longitude: f64,
}

pub fn clean_city_query(city_name: &str) -> String {
    let trimmed = city_name.trim();
    let upper = trimmed.to_ascii_uppercase();
    for prefix in ["KOTA ADM. ", "KOTA ", "KAB. ", "KABUPATEN ", "KAB "] {
        if upper.starts_with(prefix) {
            return trimmed[prefix.len()..].trim().to_string();
        }
    }
    trimmed.to_string()
}

fn parse_geocode_json(raw: &str) -> Option<(f64, f64)> {
    let parsed: GeocodeResponse = serde_json::from_str(raw).ok()?;
    let first = parsed.results?.into_iter().next()?;
    Some((first.latitude, first.longitude))
}

pub fn geocode_id_city(city_name: &str) -> Option<(f64, f64)> {
    let cleaned = clean_city_query(city_name);
    if cleaned.len() < 2 {
        return None;
    }
    let url = format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={}&count=1&countryCode=ID",
        percent_encode_uri(&cleaned)
    );
    let agent = http_agent(5);
    let body = agent.get(&url).call().ok()?.into_string().ok()?;
    parse_geocode_json(&body)
}

fn fetch_open_meteo(agent: &ureq::Agent, lat: f64, lon: f64) -> Result<WeatherSnapshot, String> {
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.4}&longitude={lon:.4}&current=temperature_2m,relative_humidity_2m,apparent_temperature,is_day,weather_code,wind_speed_10m&daily=weather_code,temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=3"
    );
    let resp = agent
        .get(&url)
        .call()
        .map_err(|e| format!("Gagal mengambil cuaca: {e}"))?;
    let body = resp
        .into_string()
        .map_err(|e| format!("Gagal membaca data cuaca: {e}"))?;
    parse_open_meteo_json(&body)
}

pub enum WeatherCmd {
    UpdateLocation(f64, f64),
    RefreshNow,
}

pub struct WeatherService {
    tx: Sender<WeatherCmd>,
}

fn coords_changed(old_lat: f64, old_lon: f64, new_lat: f64, new_lon: f64, eps: f64) -> bool {
    new_lat.is_finite()
        && new_lon.is_finite()
        && (!old_lat.is_finite()
            || !old_lon.is_finite()
            || (new_lat - old_lat).abs() > eps
            || (new_lon - old_lon).abs() > eps)
}

impl WeatherService {
    pub fn spawn(
        cache_root: PathBuf,
        initial_lat: f64,
        initial_lon: f64,
        app_tx: Sender<AppEvent>,
    ) -> Self {
        let (tx, rx): (Sender<WeatherCmd>, mpsc::Receiver<WeatherCmd>) = mpsc::channel();
        thread::spawn(move || {
            let agent = http_agent(7);
            let mut lat = initial_lat;
            let mut lon = initial_lon;
            let mut has_good_snapshot = false;
            let mut next_fetch_at = Instant::now();
            let mut force = false;

            loop {
                let now = Instant::now();
                if force || now >= next_fetch_at {
                    let unix = now_unix();
                    let cached = if !force {
                        read_cache(&cache_root, lat, lon, unix)
                    } else {
                        None
                    };
                    let state_opt = if let Some((fetched_at_unix, snap)) = cached {
                        let age = unix.saturating_sub(fetched_at_unix);
                        let remain = CACHE_TTL_SECS.saturating_sub(age).max(60);
                        next_fetch_at = Instant::now() + Duration::from_secs(remain);
                        has_good_snapshot = true;
                        Some(WeatherState::Ready(snap))
                    } else {
                        match fetch_open_meteo(&agent, lat, lon) {
                            Ok(snap) => {
                                write_cache(&cache_root, lat, lon, &snap, unix);
                                next_fetch_at = Instant::now() + Duration::from_secs(CACHE_TTL_SECS);
                                has_good_snapshot = true;
                                Some(WeatherState::Ready(snap))
                            }
                            Err(err) => {
                                next_fetch_at = Instant::now() + Duration::from_secs(120);
                                if !has_good_snapshot {
                                    Some(WeatherState::Error(err))
                                } else {
                                    None
                                }
                            }
                        }
                    };
                    force = false;
                    if let Some(state) = state_opt {
                        if app_tx.send(AppEvent::WeatherUpdated(state)).is_err() {
                            break;
                        }
                    }
                }

                let wait = next_fetch_at.saturating_duration_since(Instant::now());
                match rx.recv_timeout(wait) {
                    Ok(cmd) => {
                        let mut pending = Some(cmd);
                        while let Some(c) = pending.take().or_else(|| rx.try_recv().ok()) {
                            match c {
                                WeatherCmd::UpdateLocation(nlat, nlon) => {
                                    if coords_changed(lat, lon, nlat, nlon, 0.01) {
                                        lat = nlat;
                                        lon = nlon;
                                        has_good_snapshot = false;
                                        next_fetch_at = Instant::now();
                                        force = true;
                                    }
                                }
                                WeatherCmd::RefreshNow => {
                                    force = true;
                                }
                            }
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        });
        Self { tx }
    }

    pub fn update_location(&self, lat: f64, lon: f64) {
        let _ = self.tx.send(WeatherCmd::UpdateLocation(lat, lon));
    }

    pub fn refresh_now(&self) {
        let _ = self.tx.send(WeatherCmd::RefreshNow);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_open_meteo_fixture() {
        let json = r#"{
          "current": {
            "temperature_2m": 29.4,
            "relative_humidity_2m": 74,
            "apparent_temperature": 33.1,
            "is_day": 0,
            "weather_code": 2,
            "wind_speed_10m": 11.2
          },
          "daily": {
            "time": ["2026-12-29", "2026-12-30", "2026-12-31"],
            "weather_code": [61, 3, 0],
            "temperature_2m_max": [31.5, 30.0, 32.1],
            "temperature_2m_min": [24.2, 23.8, 24.5]
          }
        }"#;
        let snap = parse_open_meteo_json(json).expect("fixture should parse");
        assert_eq!(snap.condition_label, "Cerah berawan");
        assert_eq!(snap.icon, WeatherIcon::PartlyCloudy);
        assert_eq!(snap.humidity_pct, 74);
        assert_eq!(snap.forecast.len(), 3);
        assert_eq!(snap.forecast[0].icon, WeatherIcon::Rain);
    }

    #[test]
    fn wmo_code_distinguishes_day_and_night_clear() {
        assert_eq!(wmo_to_indonesian(0, true), ("Cerah", WeatherIcon::ClearDay));
        assert_eq!(wmo_to_indonesian(0, false), ("Cerah", WeatherIcon::ClearNight));
        assert_eq!(wmo_to_indonesian(95, true), ("Badai petir", WeatherIcon::Storm));
    }

    #[test]
    fn weather_cache_respects_ttl() {
        let dir = std::env::temp_dir().join(format!("lily-land-weather-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let snap = WeatherSnapshot {
            temp_c: 28.0,
            feels_like_c: 31.0,
            humidity_pct: 70,
            wind_kmh: 9.0,
            condition_label: "Cerah".into(),
            icon: WeatherIcon::ClearDay,
            forecast: Vec::new(),
        };
        write_cache(&dir, -6.2088, 106.8456, &snap, 10_000);
        assert_eq!(read_cache(&dir, -6.2088, 106.8456, 10_500), Some((10_000, snap)));
        assert!(read_cache(&dir, -6.2088, 106.8456, 10_000 + CACHE_TTL_SECS + 1).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn clean_city_query_strips_admin_prefixes() {
        assert_eq!(clean_city_query("KOTA BANDUNG"), "BANDUNG");
        assert_eq!(clean_city_query("KAB. BOGOR"), "BOGOR");
        assert_eq!(clean_city_query("Kota Adm. Jakarta Selatan"), "Jakarta Selatan");
        assert_eq!(clean_city_query("Surabaya"), "Surabaya");
        let geo = r#"{"results":[{"latitude":-6.9175,"longitude":107.6191}]}"#;
        assert_eq!(parse_geocode_json(geo), Some((-6.9175, 107.6191)));
        assert_eq!(parse_geocode_json(r#"{"results":[]}"#), None);
    }

    #[test]
    fn coords_changed_handles_nan_and_invalid_values() {
        assert!(coords_changed(f64::NAN, 106.8, -6.2, 106.8, 0.01));
        assert!(coords_changed(-6.2, f64::INFINITY, -6.2, 106.8, 0.01));
        assert!(!coords_changed(-6.2, 106.8, f64::NAN, 106.8, 0.01));
        assert!(!coords_changed(-6.2, 106.8, -6.2, f64::INFINITY, 0.01));
        assert!(!coords_changed(-6.2, 106.8, -6.205, 106.805, 0.01));
        assert!(coords_changed(-6.2, 106.8, -6.9, 107.6, 0.01));
    }
}
