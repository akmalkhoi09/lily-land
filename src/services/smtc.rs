use crate::config::is_app_ignored;
use crate::events::{AlbumArt, AppEvent, MediaCommand, MediaSnapshot, PlaybackStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, RwLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const WINDOWS_EPOCH_DIFF_SECS: u64 = 11_644_473_600;
const MAX_PLAYBACK_EXTRAPOLATE_MS: u64 = 6 * 3_600_000;

fn now_windows_100ns() -> i64 {
    let unix_100ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs().saturating_mul(10_000_000) + (d.subsec_nanos() / 100) as u64)
        .unwrap_or(0);
    unix_100ns.saturating_add(WINDOWS_EPOCH_DIFF_SECS * 10_000_000) as i64
}

fn adjust_playing_position_ms(
    base_pos_ms: u64,
    duration_ms: u64,
    last_updated_100ns: i64,
    now_100ns: i64,
    playing: bool,
) -> u64 {
    if !playing || last_updated_100ns <= 0 || now_100ns <= last_updated_100ns {
        return base_pos_ms;
    }
    let delta_ms = ((now_100ns - last_updated_100ns) / 10_000) as u64;
    if delta_ms > MAX_PLAYBACK_EXTRAPOLATE_MS {
        return base_pos_ms;
    }
    let adjusted = base_pos_ms.saturating_add(delta_ms);
    if duration_ms > 0 {
        adjusted.min(duration_ms)
    } else {
        adjusted
    }
}

pub struct SmtcService {
    cmd_tx: Sender<MediaCommand>,
    ignored_apps: Arc<RwLock<Vec<String>>>,
    skip_short_or_untitled: Arc<AtomicBool>,
}

impl SmtcService {
    pub fn spawn(
        ignored_apps: Vec<String>,
        skip_short_or_untitled: bool,
        app_tx: Sender<AppEvent>,
    ) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let ignored = Arc::new(RwLock::new(ignored_apps));
        let skip = Arc::new(AtomicBool::new(skip_short_or_untitled));
        let ignored_worker = Arc::clone(&ignored);
        let skip_worker = Arc::clone(&skip);
        thread::spawn(move || run_smtc_worker(ignored_worker, skip_worker, cmd_rx, app_tx));
        Self {
            cmd_tx,
            ignored_apps: ignored,
            skip_short_or_untitled: skip,
        }
    }

    pub fn update_media_config(&self, apps: Vec<String>, skip_short_or_untitled: bool) {
        if let Ok(mut guard) = self.ignored_apps.write() {
            *guard = apps;
        }
        self.skip_short_or_untitled
            .store(skip_short_or_untitled, Ordering::Relaxed);
    }

    pub fn send(&self, cmd: MediaCommand) {
        let _ = self.cmd_tx.send(cmd);
    }
}

pub(crate) fn should_filter_media(
    title: &str,
    status: PlaybackStatus,
    duration_ms: u64,
    skip_short_or_untitled: bool,
) -> bool {
    let empty_title = title.trim().is_empty();
    if empty_title && status == PlaybackStatus::Stopped {
        return true;
    }
    if skip_short_or_untitled && (empty_title || (duration_ms > 0 && duration_ms < 15_000)) {
        return true;
    }
    false
}

#[cfg(windows)]
fn run_smtc_worker(
    ignored_apps: Arc<RwLock<Vec<String>>>,
    skip_short_or_untitled: Arc<AtomicBool>,
    cmd_rx: Receiver<MediaCommand>,
    app_tx: Sender<AppEvent>,
) {
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSession,
        GlobalSystemMediaTransportControlsSessionManager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus,
    };
    use windows::Win32::Graphics::Imaging::{CLSID_WICImagingFactory, IWICImagingFactory};
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }

    // Retry SMTC init with backoff in case app starts before the media broker is ready.
    let mut backoff_secs = 1u64;
    let manager = loop {
        match GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
            .and_then(|op| op.get())
        {
            Ok(m) => break m,
            Err(_) => {
                let _ = app_tx.send(AppEvent::MediaUpdated(None));
                match cmd_rx.recv_timeout(Duration::from_secs(backoff_secs)) {
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    _ => backoff_secs = (backoff_secs * 2).min(5),
                }
            }
        }
    };

    let wic_factory: Option<IWICImagingFactory> =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok() };

    let pick_session = || -> Option<GlobalSystemMediaTransportControlsSession> {
        let is_ignored_id = |id: &str| {
            ignored_apps
                .read()
                .map(|list| is_app_ignored(&list, id, id))
                .unwrap_or(false)
        };
        if let Ok(cur) = manager.GetCurrentSession() {
            let app_id = cur
                .SourceAppUserModelId()
                .map(|s| s.to_string_lossy())
                .unwrap_or_default();
            if !is_ignored_id(&app_id) {
                return Some(cur);
            }
        }
        let sessions = manager.GetSessions().ok()?;
        let count = sessions.Size().ok()?;
        for i in 0..count {
            let Ok(s) = sessions.GetAt(i) else { continue };
            let app_id = s
                .SourceAppUserModelId()
                .map(|v| v.to_string_lossy())
                .unwrap_or_default();
            if is_ignored_id(&app_id) {
                continue;
            }
            let playing = s
                .GetPlaybackInfo()
                .and_then(|p| p.PlaybackStatus())
                .is_ok_and(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing);
            if playing {
                return Some(s);
            }
        }
        None
    };

    let mut last_track_id = String::new();
    let mut cached_art: Option<AlbumArt> = None;
    let mut retried_art = false;
    let mut last_sent_sig = String::new();
    let mut last_poll: Option<Instant> = None;

    loop {
        if last_poll.is_none_or(|t| t.elapsed() >= Duration::from_millis(300)) {
            last_poll = Some(Instant::now());
            let skip_flag = skip_short_or_untitled.load(Ordering::Relaxed);
            let snapshot = match pick_session() {
                Some(session) => {
                    let app_id = session
                        .SourceAppUserModelId()
                        .map(|s| s.to_string_lossy())
                        .unwrap_or_default();
                    let playback = session.GetPlaybackInfo().ok();
                    let status = playback
                        .as_ref()
                        .and_then(|p| p.PlaybackStatus().ok())
                        .map(|s| {
                            if s == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing {
                                PlaybackStatus::Playing
                            } else if s == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused {
                                PlaybackStatus::Paused
                            } else {
                                PlaybackStatus::Stopped
                            }
                        })
                        .unwrap_or(PlaybackStatus::Stopped);

                    let props = session
                        .TryGetMediaPropertiesAsync()
                        .and_then(|op| op.get())
                        .ok();

                    let title = props
                        .as_ref()
                        .and_then(|p| p.Title().ok())
                        .map(|s| s.to_string_lossy())
                        .unwrap_or_default();
                    let artist = props
                        .as_ref()
                        .and_then(|p| p.Artist().ok())
                        .map(|s| s.to_string_lossy())
                        .unwrap_or_default();
                    let timeline = session.GetTimelineProperties().ok();
                    let raw_position_ms = timeline
                        .as_ref()
                        .and_then(|t| t.Position().ok())
                        .map(|ts| (ts.Duration / 10_000).max(0) as u64)
                        .unwrap_or(0);
                    let duration_ms = timeline
                        .as_ref()
                        .and_then(|t| t.EndTime().ok())
                        .map(|ts| (ts.Duration / 10_000).max(0) as u64)
                        .unwrap_or(0);
                    let last_updated_100ns = timeline
                        .as_ref()
                        .and_then(|t| t.LastUpdatedTime().ok())
                        .map(|dt| dt.UniversalTime)
                        .unwrap_or(0);
                    let position_ms = adjust_playing_position_ms(
                        raw_position_ms,
                        duration_ms,
                        last_updated_100ns,
                        now_windows_100ns(),
                        status == PlaybackStatus::Playing,
                    );

                    if should_filter_media(&title, status, duration_ms, skip_flag) {
                        None
                    } else {
                        let track_id = format!("{app_id}|{artist}|{title}|{duration_ms}");
                        if track_id != last_track_id {
                            last_track_id = track_id;
                            retried_art = false;
                            cached_art = wic_factory.as_ref().and_then(|f| {
                                props
                                    .as_ref()
                                    .and_then(|p| p.Thumbnail().ok())
                                    .and_then(|thumb| decode_thumbnail_bgra(f, &thumb))
                            });
                        } else if cached_art.is_none() && !retried_art {
                            retried_art = true;
                            cached_art = wic_factory.as_ref().and_then(|f| {
                                props
                                    .as_ref()
                                    .and_then(|p| p.Thumbnail().ok())
                                    .and_then(|thumb| decode_thumbnail_bgra(f, &thumb))
                            });
                        }

                        Some(MediaSnapshot {
                            app_id,
                            title,
                            artist,
                            status,
                            position_ms,
                            duration_ms,
                            updated_at: Instant::now(),
                            art: cached_art.clone(),
                        })
                    }
                }
                None => {
                    last_track_id.clear();
                    cached_art = None;
                    retried_art = false;
                    None
                }
            };

            let sig = match &snapshot {
                Some(s) => format!(
                    "{}|{:?}|{}|{}|{}",
                    s.track_key(),
                    s.status,
                    s.app_id,
                    s.position_ms / 1500,
                    s.art.is_some()
                ),
                None => "none".to_string(),
            };
            if sig != last_sent_sig {
                last_sent_sig = sig;
                if app_tx.send(AppEvent::MediaUpdated(snapshot)).is_err() {
                    break;
                }
            }
        }

        match cmd_rx.recv_timeout(Duration::from_millis(300)) {
            Ok(cmd) => {
                let mut pending = Some(cmd);
                while let Some(c) = pending.take().or_else(|| cmd_rx.try_recv().ok()) {
                    if let Some(session) = pick_session() {
                        match c {
                            MediaCommand::PlayPause => {
                                let _ = session.TryTogglePlayPauseAsync();
                            }
                            MediaCommand::Next => {
                                let _ = session.TrySkipNextAsync();
                            }
                            MediaCommand::Previous => {
                                let _ = session.TrySkipPreviousAsync();
                            }
                        }
                    }
                }
                last_poll = None;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

#[cfg(windows)]
fn decode_thumbnail_bgra(
    factory: &windows::Win32::Graphics::Imaging::IWICImagingFactory,
    thumb: &windows::Storage::Streams::IRandomAccessStreamReference,
) -> Option<AlbumArt> {
    use windows::Storage::Streams::DataReader;
    use windows::Win32::Foundation::HGLOBAL;
    use windows::Win32::Graphics::Imaging::{
        GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant,
        WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
    };
    use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;

    let stream = thumb.OpenReadAsync().ok()?.get().ok()?;
    let size = stream.Size().ok()?;
    if size == 0 || size > 4 * 1024 * 1024 {
        return None;
    }
    let reader = DataReader::CreateDataReader(&stream).ok()?;
    let loaded = reader.LoadAsync(size as u32).ok()?.get().ok()?;
    let mut bytes = vec![0u8; loaded as usize];
    reader.ReadBytes(&mut bytes).ok()?;

    unsafe {
        let istream = CreateStreamOnHGlobal(HGLOBAL::default(), true).ok()?;
        let mut written = 0u32;
        let hr = istream.Write(bytes.as_ptr() as *const _, bytes.len() as u32, Some(&mut written));
        if hr.is_err() {
            return None;
        }
        istream
            .Seek(0, windows::Win32::System::Com::STREAM_SEEK_SET, None)
            .ok()?;

        let decoder = factory
            .CreateDecoderFromStream(&istream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;

        let target = 96u32;
        let scaler = factory.CreateBitmapScaler().ok()?;
        scaler
            .Initialize(&frame, target, target, WICBitmapInterpolationModeFant)
            .ok()?;

        let converter = factory.CreateFormatConverter().ok()?;
        converter
            .Initialize(
                &scaler,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;

        let stride = target * 4;
        let mut bgra = vec![0u8; (stride * target) as usize];
        converter
            .CopyPixels(std::ptr::null(), stride, &mut bgra)
            .ok()?;

        Some(AlbumArt {
            width: target,
            height: target,
            bgra,
        })
    }
}

#[cfg(not(windows))]
fn run_smtc_worker(
    _ignored_apps: Arc<RwLock<Vec<String>>>,
    _skip_short_or_untitled: Arc<AtomicBool>,
    _cmd_rx: Receiver<MediaCommand>,
    _app_tx: Sender<AppEvent>,
) {
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_untitled_and_short_media_when_enabled() {
        assert!(should_filter_media("", PlaybackStatus::Stopped, 0, false));
        assert!(!should_filter_media("", PlaybackStatus::Playing, 120_000, false));
        assert!(should_filter_media("", PlaybackStatus::Playing, 120_000, true));
        assert!(should_filter_media("Ding", PlaybackStatus::Playing, 5_000, true));
        assert!(!should_filter_media("Song", PlaybackStatus::Playing, 180_000, true));
        assert!(!should_filter_media("Live", PlaybackStatus::Playing, 0, true));
    }

    #[test]
    fn adjust_playing_position_extrapolates_and_clamps_safely() {
        let t0 = 134_000_000_000_000_000i64;
        assert_eq!(
            adjust_playing_position_ms(10_000, 180_000, t0, t0 + 15_000 * 10_000, true),
            25_000
        );
        // Paused never extrapolates.
        assert_eq!(
            adjust_playing_position_ms(10_000, 180_000, t0, t0 + 15_000 * 10_000, false),
            10_000
        );
        // Clamp at track duration.
        assert_eq!(
            adjust_playing_position_ms(175_000, 180_000, t0, t0 + 15_000 * 10_000, true),
            180_000
        );
        // Zero / future / excessive delta ignored.
        assert_eq!(adjust_playing_position_ms(10_000, 180_000, 0, t0, true), 10_000);
        assert_eq!(adjust_playing_position_ms(10_000, 180_000, t0 + 100, t0, true), 10_000);
        assert_eq!(
            adjust_playing_position_ms(10_000, 180_000, t0, t0 + 7 * 3_600_000 * 10_000, true),
            10_000
        );
    }
}
