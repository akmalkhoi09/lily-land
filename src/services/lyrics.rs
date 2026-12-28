use crate::services::{atomic_write_file, http_agent, now_unix};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::SystemTime;

const NEGATIVE_CACHE_TTL_SECS: u64 = 60 * 60 * 24 * 3; // 3 days
const MAX_LYRICS_CACHE_FILES: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricLine {
    pub time_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LrcTrack {
    pub synced: Vec<LyricLine>,
    pub plain: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LyricsState {
    Idle,
    Loading,
    Synced(LrcTrack),
    Plain(String),
    NotFound,
    Error(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedLyrics {
    cached_at_unix: u64,
    track: Option<LrcTrack>,
}

#[derive(Debug, Deserialize)]
struct LrclibResponse {
    #[serde(rename = "syncedLyrics")]
    synced_lyrics: Option<String>,
    #[serde(rename = "plainLyrics")]
    plain_lyrics: Option<String>,
}

pub fn parse_lrc(raw: &str) -> Vec<LyricLine> {
    let mut lines = Vec::new();
    for line in raw.trim_start_matches('\u{FEFF}').lines() {
        let mut rest = line.trim();
        let mut timestamps = Vec::new();
        while rest.starts_with('[') {
            let Some(end) = rest.find(']') else { break };
            let tag = &rest[1..end];
            if let Some(ms) = parse_timestamp_tag(tag) {
                timestamps.push(ms);
                rest = rest[end + 1..].trim_start();
            } else {
                // Only discard metadata lines like [ar:...] before any timestamp tag.
                if timestamps.is_empty() {
                    rest = "";
                }
                break;
            }
        }
        let text = rest.trim();
        if !timestamps.is_empty() && !text.is_empty() {
            for time_ms in timestamps {
                lines.push(LyricLine {
                    time_ms,
                    text: text.to_string(),
                });
            }
        }
    }
    lines.sort_by_key(|l| l.time_ms);
    lines
}

fn parse_timestamp_tag(tag: &str) -> Option<u64> {
    let (min_s, sec_part) = tag.split_once(':')?;
    if !min_s.bytes().all(|b| b.is_ascii_digit()) || min_s.is_empty() {
        return None;
    }
    let minutes: u64 = min_s.parse().ok()?;
    let (sec_s, frac_s) = match sec_part.split_once('.') {
        Some((s, f)) => (s, Some(f)),
        None => (sec_part, None),
    };
    if !sec_s.bytes().all(|b| b.is_ascii_digit()) || sec_s.is_empty() {
        return None;
    }
    let seconds: u64 = sec_s.parse().ok()?;
    let millis: u64 = match frac_s {
        None => 0,
        Some(f) if f.len() == 1 && f.bytes().all(|b| b.is_ascii_digit()) => {
            f.parse::<u64>().ok()? * 100
        }
        Some(f) if f.len() == 2 && f.bytes().all(|b| b.is_ascii_digit()) => {
            f.parse::<u64>().ok()? * 10
        }
        Some(f) if f.len() >= 3 && f.bytes().all(|b| b.is_ascii_digit()) => {
            f[..3].parse::<u64>().ok()?
        }
        _ => return None,
    };
    let min_ms = minutes.checked_mul(60_000)?;
    let sec_ms = seconds.checked_mul(1_000)?;
    min_ms.checked_add(sec_ms)?.checked_add(millis)
}

pub fn active_line_index(lines: &[LyricLine], pos_ms: u64) -> Option<usize> {
    if lines.is_empty() {
        return None;
    }
    let idx = lines.partition_point(|l| l.time_ms <= pos_ms);
    if idx == 0 {
        None
    } else {
        Some(idx - 1)
    }
}

pub fn sanitize_cache_key(key: &str) -> String {
    let mut out = String::with_capacity(key.len().min(80));
    for ch in key.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if ch == ' ' || ch == '-' || ch == '_' || ch == '|' {
            if !out.ends_with('_') {
                out.push('_');
            }
        }
        if out.len() >= 72 {
            break;
        }
    }
    // Append a short deterministic FNV-1a hash so truncated/unicode titles never collide.
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in key.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{}_{hash:016x}", out.trim_matches('_'))
}

fn cache_file_path(cache_root: &Path, key: &str) -> PathBuf {
    cache_root
        .join("lyrics")
        .join(format!("{}.json", sanitize_cache_key(key)))
}

fn read_cache(cache_root: &Path, key: &str, current_unix: u64) -> Option<Option<LrcTrack>> {
    let path = cache_file_path(cache_root, key);
    let raw = fs::read_to_string(path).ok()?;
    let cached: CachedLyrics = serde_json::from_str(&raw).ok()?;
    if cached.track.is_none()
        && current_unix.saturating_sub(cached.cached_at_unix) > NEGATIVE_CACHE_TTL_SECS
    {
        return None;
    }
    Some(cached.track)
}

fn write_cache(cache_root: &Path, key: &str, track: Option<&LrcTrack>, current_unix: u64) {
    let path = cache_file_path(cache_root, key);
    let payload = CachedLyrics {
        cached_at_unix: current_unix,
        track: track.cloned(),
    };
    if let Ok(json) = serde_json::to_string(&payload) {
        let _ = atomic_write_file(&path, json.as_bytes());
    }
}

fn prune_lyrics_cache(cache_root: &Path, max_files: usize) {
    let dir = cache_root.join("lyrics");
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) != Some("json") {
                return None;
            }
            let modified = e.metadata().and_then(|m| m.modified()).ok()?;
            Some((modified, p))
        })
        .collect();
    if files.len() <= max_files {
        return;
    }
    files.sort_by_key(|(m, _)| *m);
    let remove_count = files.len() - max_files;
    for (_, p) in files.into_iter().take(remove_count) {
        let _ = fs::remove_file(p);
    }
}

fn lrclib_response_to_track(resp: LrclibResponse) -> Option<LrcTrack> {
    let synced = resp
        .synced_lyrics
        .as_deref()
        .map(parse_lrc)
        .unwrap_or_default();
    let plain = resp
        .plain_lyrics
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if synced.is_empty() && plain.is_none() {
        None
    } else {
        Some(LrcTrack { synced, plain })
    }
}

fn fetch_lrclib(
    agent: &ureq::Agent,
    artist: &str,
    title: &str,
    duration_secs: u64,
) -> Result<Option<LrcTrack>, String> {
    let mut req = agent
        .get("https://lrclib.net/api/get")
        .query("artist_name", artist.trim())
        .query("track_name", title.trim());
    if duration_secs > 0 {
        req = req.query("duration", &duration_secs.to_string());
    }

    match req.call() {
        Ok(resp) => {
            let body: LrclibResponse = resp
                .into_json()
                .map_err(|e| format!("Respons lirik tidak valid: {e}"))?;
            Ok(lrclib_response_to_track(body))
        }
        Err(ureq::Error::Status(404, _)) => search_lrclib_fallback(agent, artist, title),
        Err(ureq::Error::Status(code, _)) => {
            Err(format!("LRCLIB mengembalikan status HTTP {code}"))
        }
        Err(ureq::Error::Transport(e)) => Err(format!("Tidak dapat terhubung ke LRCLIB: {e}")),
    }
}

fn search_lrclib_fallback(
    agent: &ureq::Agent,
    artist: &str,
    title: &str,
) -> Result<Option<LrcTrack>, String> {
    let resp = agent
        .get("https://lrclib.net/api/search")
        .query("track_name", title.trim())
        .query("artist_name", artist.trim())
        .call();

    match resp {
        Ok(r) => {
            let items: Vec<LrclibResponse> = r
                .into_json()
                .map_err(|e| format!("Hasil pencarian lirik tidak valid: {e}"))?;
            let best = items
                .into_iter()
                .filter_map(lrclib_response_to_track)
                .max_by_key(|t| (!t.synced.is_empty(), t.plain.is_some()));
            Ok(best)
        }
        Err(ureq::Error::Status(404, _)) => Ok(None),
        Err(e) => Err(format!("Gagal mencari lirik: {e}")),
    }
}

pub struct LyricsRequest {
    pub track_key: String,
    pub artist: String,
    pub title: String,
    pub duration_secs: u64,
}

pub struct LyricsService {
    tx: Sender<LyricsRequest>,
}

impl LyricsService {
    pub fn spawn(cache_root: PathBuf, app_tx: Sender<crate::events::AppEvent>) -> Self {
        let (tx, rx): (Sender<LyricsRequest>, Receiver<LyricsRequest>) = mpsc::channel();
        thread::spawn(move || {
            prune_lyrics_cache(&cache_root, MAX_LYRICS_CACHE_FILES);
            let agent = http_agent(6);
            while let Ok(mut req) = rx.recv() {
                // Coalesce queued track changes so rapid skips only fetch the newest track.
                while let Ok(newer) = rx.try_recv() {
                    req = newer;
                }
                if req.title.trim().is_empty() {
                    continue;
                }
                let unix = now_unix();
                let state = if let Some(cached) = read_cache(&cache_root, &req.track_key, unix) {
                    track_option_to_state(cached)
                } else {
                    match fetch_lrclib(&agent, &req.artist, &req.title, req.duration_secs) {
                        Ok(track) => {
                            write_cache(&cache_root, &req.track_key, track.as_ref(), unix);
                            track_option_to_state(track)
                        }
                        Err(err) => LyricsState::Error(err),
                    }
                };
                if app_tx
                    .send(crate::events::AppEvent::LyricsUpdated {
                        track_key: req.track_key,
                        state,
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Self { tx }
    }

    pub fn request(&self, req: LyricsRequest) {
        let _ = self.tx.send(req);
    }
}

fn track_option_to_state(track: Option<LrcTrack>) -> LyricsState {
    match track {
        Some(t) if !t.synced.is_empty() => LyricsState::Synced(t),
        Some(t) => match t.plain {
            Some(p) => LyricsState::Plain(p),
            None => LyricsState::NotFound,
        },
        None => LyricsState::NotFound,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_lrc_handles_multi_tags_fractions_metadata_and_sorting() {
        let raw = "\
[ar:Nadhif Basalamah]
[ti:Penjaga Hati]
[00:15.500]Baris kedua
[00:05.25][01:02.1]Reff ulang
[00:10.00]
[bad]Tidak valid
";
        let lines = parse_lrc(raw);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].time_ms, 5_250);
        assert_eq!(lines[0].text, "Reff ulang");
        assert_eq!(lines[1].time_ms, 15_500);
        assert_eq!(lines[1].text, "Baris kedua");
        assert_eq!(lines[2].time_ms, 62_100);
        assert_eq!(lines[2].text, "Reff ulang");
    }

    #[test]
    fn active_line_index_tracks_position_accurately() {
        let lines = vec![
            LyricLine {
                time_ms: 5_000,
                text: "A".into(),
            },
            LyricLine {
                time_ms: 10_000,
                text: "B".into(),
            },
            LyricLine {
                time_ms: 20_000,
                text: "C".into(),
            },
        ];
        assert_eq!(active_line_index(&lines, 0), None);
        assert_eq!(active_line_index(&lines, 4_999), None);
        assert_eq!(active_line_index(&lines, 5_000), Some(0));
        assert_eq!(active_line_index(&lines, 9_999), Some(0));
        assert_eq!(active_line_index(&lines, 15_000), Some(1));
        assert_eq!(active_line_index(&lines, 99_000), Some(2));
        assert_eq!(active_line_index(&[], 5_000), None);
    }

    #[test]
    fn disk_cache_round_trip_and_negative_ttl() {
        let dir = std::env::temp_dir().join(format!("lily-land-lrc-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);

        let track = LrcTrack {
            synced: vec![LyricLine {
                time_ms: 1_000,
                text: "Halo".into(),
            }],
            plain: Some("Halo".into()),
        };
        write_cache(&dir, "artist|title|180", Some(&track), 1_000);
        assert_eq!(
            read_cache(&dir, "artist|title|180", 1_010),
            Some(Some(track))
        );

        write_cache(&dir, "missing|song|120", None, 1_000);
        assert_eq!(read_cache(&dir, "missing|song|120", 1_500), Some(None));
        assert_eq!(
            read_cache(&dir, "missing|song|120", 1_000 + NEGATIVE_CACHE_TTL_SECS + 1),
            None
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn plain_only_response_falls_back_to_plain_state() {
        let state = track_option_to_state(lrclib_response_to_track(LrclibResponse {
            synced_lyrics: None,
            plain_lyrics: Some("  Lirik biasa  ".into()),
        }));
        assert_eq!(state, LyricsState::Plain("Lirik biasa".into()));
    }

    #[test]
    fn parse_lrc_keeps_bracketed_text_bom_and_rejects_overflow() {
        let raw = "\u{FEFF}[00:05.00]Pertama\n[00:15.00][Chorus] Halo\n[99999999999999999999:00.00]Overflow\n[ar:Artis]\n";
        let lines = parse_lrc(raw);
        assert_eq!(
            lines,
            vec![
                LyricLine {
                    time_ms: 5_000,
                    text: "Pertama".into(),
                },
                LyricLine {
                    time_ms: 15_000,
                    text: "[Chorus] Halo".into(),
                },
            ]
        );
    }
}
