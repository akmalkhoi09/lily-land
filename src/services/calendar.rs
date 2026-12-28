use chrono::{Datelike, Duration, NaiveDate, Weekday};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarTask {
    pub id: u64,
    pub date: String,
    pub text: String,
    pub done: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskStore {
    pub tasks: Vec<CalendarTask>,
}

pub fn tasks_path() -> PathBuf {
    crate::config::config_dir().join("tasks.json")
}

impl TaskStore {
    pub fn load(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Gagal membuat folder tugas: {e}"))?;
        }
        let body = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Gagal memformat tasks.json: {e}"))?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, body).map_err(|e| format!("Gagal menulis tugas sementara: {e}"))?;
        fs::rename(&tmp, path).map_err(|e| format!("Gagal memperbarui tasks.json: {e}"))?;
        Ok(())
    }

    pub fn for_date(&self, date: NaiveDate) -> Vec<&CalendarTask> {
        let key = date.format("%Y-%m-%d").to_string();
        self.tasks.iter().filter(|t| t.date == key).collect()
    }

    pub fn has_pending_tasks(&self, date: NaiveDate) -> bool {
        let key = date.format("%Y-%m-%d").to_string();
        self.tasks.iter().any(|t| t.date == key && !t.done)
    }

    pub fn add(&mut self, date: NaiveDate, text: &str) -> Option<u64> {
        let cleaned = text.trim();
        if cleaned.is_empty() {
            return None;
        }
        let id = self.tasks.iter().map(|t| t.id).max().unwrap_or(0) + 1;
        self.tasks.push(CalendarTask {
            id,
            date: date.format("%Y-%m-%d").to_string(),
            text: cleaned.to_string(),
            done: false,
        });
        Some(id)
    }

    pub fn toggle_done(&mut self, id: u64) -> bool {
        if let Some(t) = self.tasks.iter_mut().find(|t| t.id == id) {
            t.done = !t.done;
            true
        } else {
            false
        }
    }

    pub fn delete(&mut self, id: u64) -> bool {
        let before = self.tasks.len();
        self.tasks.retain(|t| t.id != id);
        self.tasks.len() != before
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CalendarCell {
    pub date: NaiveDate,
    pub day: u32,
    pub in_month: bool,
    pub is_today: bool,
    pub is_holiday: bool,
}

// Curated Indonesian national holidays (2026-2027).
const ID_HOLIDAYS: &[(i32, u32, u32, &str)] = &[
    (2026, 1, 1, "Tahun Baru Masehi"),
    (2026, 1, 16, "Isra Miraj"),
    (2026, 2, 17, "Tahun Baru Imlek"),
    (2026, 3, 19, "Hari Suci Nyepi"),
    (2026, 3, 21, "Idul Fitri 1447 H"),
    (2026, 3, 22, "Idul Fitri 1447 H"),
    (2026, 4, 3, "Wafat Yesus Kristus"),
    (2026, 5, 1, "Hari Buruh Internasional"),
    (2026, 5, 14, "Kenaikan Yesus Kristus"),
    (2026, 5, 27, "Idul Adha 1447 H"),
    (2026, 5, 31, "Hari Raya Waisak"),
    (2026, 6, 1, "Hari Lahir Pancasila"),
    (2026, 6, 16, "Tahun Baru Islam 1448 H"),
    (2026, 8, 17, "Hari Kemerdekaan RI"),
    (2026, 8, 25, "Maulid Nabi Muhammad"),
    (2026, 12, 25, "Hari Raya Natal"),
    (2027, 1, 1, "Tahun Baru Masehi"),
    (2027, 1, 5, "Isra Miraj"),
    (2027, 2, 6, "Tahun Baru Imlek"),
    (2027, 3, 9, "Hari Suci Nyepi"),
    (2027, 3, 10, "Idul Fitri 1448 H"),
    (2027, 3, 11, "Idul Fitri 1448 H"),
    (2027, 3, 26, "Wafat Yesus Kristus"),
    (2027, 5, 1, "Hari Buruh Internasional"),
    (2027, 5, 6, "Kenaikan Yesus Kristus"),
    (2027, 5, 17, "Idul Adha 1448 H"),
    (2027, 5, 20, "Hari Raya Waisak"),
    (2027, 6, 1, "Hari Lahir Pancasila"),
    (2027, 6, 6, "Tahun Baru Islam 1449 H"),
    (2027, 8, 15, "Maulid Nabi Muhammad"),
    (2027, 8, 17, "Hari Kemerdekaan RI"),
    (2027, 12, 25, "Hari Raya Natal"),
];

pub fn holiday_name(date: NaiveDate) -> Option<&'static str> {
    ID_HOLIDAYS
        .iter()
        .find(|(y, m, d, _)| *y == date.year() && *m == date.month() && *d == date.day())
        .map(|(_, _, _, name)| *name)
}

pub fn is_id_holiday(date: NaiveDate) -> bool {
    holiday_name(date).is_some()
}

pub fn upcoming_id_holiday(today: NaiveDate) -> Option<(&'static str, NaiveDate, i64)> {
    ID_HOLIDAYS
        .iter()
        .filter_map(|(y, m, d, name)| {
            let dt = NaiveDate::from_ymd_opt(*y, *m, *d)?;
            let diff = (dt - today).num_days();
            if diff >= 0 {
                Some((*name, dt, diff))
            } else {
                None
            }
        })
        .min_by_key(|(_, _, diff)| *diff)
}

pub fn build_month_grid(year: i32, month: u32, today: NaiveDate) -> Vec<CalendarCell> {
    let first = NaiveDate::from_ymd_opt(year, month, 1).unwrap_or(today);
    let offset = first.weekday().num_days_from_monday() as i64;
    let start = first - Duration::days(offset);
    let mut cells = Vec::with_capacity(42);
    for i in 0..42i64 {
        let d = start + Duration::days(i);
        cells.push(CalendarCell {
            date: d,
            day: d.day(),
            in_month: d.month() == month && d.year() == year,
            is_today: d == today,
            is_holiday: is_id_holiday(d) || d.weekday() == Weekday::Sun,
        });
    }
    cells
}

pub fn step_month(year: i32, month: u32, delta: i32) -> (i32, u32) {
    let total = year * 12 + (month as i32 - 1) + delta;
    let y = total.div_euclid(12);
    let m = (total.rem_euclid(12) + 1) as u32;
    (y, m)
}

pub fn id_weekday_full(w: Weekday) -> &'static str {
    match w {
        Weekday::Mon => "Senin",
        Weekday::Tue => "Selasa",
        Weekday::Wed => "Rabu",
        Weekday::Thu => "Kamis",
        Weekday::Fri => "Jumat",
        Weekday::Sat => "Sabtu",
        Weekday::Sun => "Minggu",
    }
}

pub fn id_month_full(month: u32) -> &'static str {
    match month {
        1 => "Januari",
        2 => "Februari",
        3 => "Maret",
        4 => "April",
        5 => "Mei",
        6 => "Juni",
        7 => "Juli",
        8 => "Agustus",
        9 => "September",
        10 => "Oktober",
        11 => "November",
        _ => "Desember",
    }
}

pub fn id_weekday_short(w: Weekday) -> &'static str {
    match w {
        Weekday::Mon => "Sen",
        Weekday::Tue => "Sel",
        Weekday::Wed => "Rab",
        Weekday::Thu => "Kam",
        Weekday::Fri => "Jum",
        Weekday::Sat => "Sab",
        Weekday::Sun => "Min",
    }
}

pub fn id_month_short(month: u32) -> &'static str {
    match month {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "Mei",
        6 => "Jun",
        7 => "Jul",
        8 => "Agu",
        9 => "Sep",
        10 => "Okt",
        11 => "Nov",
        _ => "Des",
    }
}

pub fn format_full_id_date(date: NaiveDate) -> String {
    format!(
        "{}, {} {} {}",
        id_weekday_full(date.weekday()),
        date.day(),
        id_month_full(date.month()),
        date.year()
    )
}

pub fn format_id_month_year(year: i32, month: u32) -> String {
    format!("{} {year}", id_month_full(month))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn december_2026_grid_starts_on_tuesday_with_42_cells() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        let grid = build_month_grid(2026, 12, today);
        assert_eq!(grid.len(), 42);
        assert!(!grid[0].in_month);
        assert_eq!(grid[0].day, 30);
        assert!(grid[1].in_month);
        assert_eq!(grid[1].day, 1);
        let today_cell = grid.iter().find(|c| c.is_today).expect("today must exist");
        assert_eq!(today_cell.day, 29);
        assert_eq!(today_cell.date, today);
        assert_eq!(grid[0].date, NaiveDate::from_ymd_opt(2026, 11, 30).unwrap());
        assert!(grid.iter().any(|c| c.in_month && c.day == 25 && c.is_holiday));
    }

    #[test]
    fn holiday_name_matches_national_holidays() {
        assert_eq!(
            holiday_name(NaiveDate::from_ymd_opt(2026, 12, 25).unwrap()),
            Some("Hari Raya Natal")
        );
        assert_eq!(
            holiday_name(NaiveDate::from_ymd_opt(2027, 1, 1).unwrap()),
            Some("Tahun Baru Masehi")
        );
        assert_eq!(
            holiday_name(NaiveDate::from_ymd_opt(2026, 12, 29).unwrap()),
            None
        );
    }

    #[test]
    fn upcoming_holiday_from_dec_29_2026_is_new_year() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        let (name, dt, days) = upcoming_id_holiday(today).expect("holiday should exist");
        assert_eq!(name, "Tahun Baru Masehi");
        assert_eq!(dt, NaiveDate::from_ymd_opt(2027, 1, 1).unwrap());
        assert_eq!(days, 3);
    }

    #[test]
    fn step_month_rolls_year_boundaries() {
        assert_eq!(step_month(2026, 12, 1), (2027, 1));
        assert_eq!(step_month(2027, 1, -1), (2026, 12));
    }

    #[test]
    fn task_store_crud_date_filter_and_round_trip() {
        let dir = std::env::temp_dir().join(format!("lily-land-tasks-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("tasks.json");

        let d1 = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        let d2 = NaiveDate::from_ymd_opt(2026, 12, 30).unwrap();
        let mut store = TaskStore::default();
        assert!(store.add(d1, "   ").is_none());

        let id1 = store.add(d1, "Kirim laporan").expect("task should be added");
        let id2 = store.add(d2, "Rapat pagi").expect("task should be added");
        assert!(store.has_pending_tasks(d1));
        assert_eq!(store.for_date(d1).len(), 1);
        assert_eq!(store.for_date(d2).len(), 1);

        assert!(store.toggle_done(id1));
        assert!(!store.has_pending_tasks(d1));
        assert!(store.has_pending_tasks(d2));

        store.save(&path).expect("save should succeed");
        let mut loaded = TaskStore::load(&path);
        assert_eq!(loaded, store);
        assert!(loaded.delete(id2));
        assert!(loaded.for_date(d2).is_empty());
        assert!(!loaded.delete(999));

        let _ = fs::remove_dir_all(&dir);
    }
}
