use crate::config::is_app_ignored;
use crate::events::{AlbumArt, AppEvent, MediaCommand, MediaSnapshot, PlaybackStatus};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, RwLock};
use std::thread;
use std::time::{Duration, Instant};

pub struct SmtcService {
    cmd_tx: Sender<MediaCommand>,
    ignored_apps: Arc<RwLock<Vec<String>>>,
}

impl SmtcService {
    pub fn spawn(ignored_apps: Vec<String>, app_tx: Sender<AppEvent>) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let ignored = Arc::new(RwLock::new(ignored_apps));
        let ignored_worker = Arc::clone(&ignored);
        thread::spawn(move || run_smtc_worker(ignored_worker, cmd_rx, app_tx));
        Self {
            cmd_tx,
            ignored_apps: ignored,
        }
    }

    pub fn update_ignored_apps(&self, apps: Vec<String>) {
        if let Ok(mut guard) = self.ignored_apps.write() {
            *guard = apps;
        }
    }

    pub fn send(&self, cmd: MediaCommand) {
        let _ = self.cmd_tx.send(cmd);
    }
}

#[cfg(windows)]
fn run_smtc_worker(
    ignored_apps: Arc<RwLock<Vec<String>>>,
    cmd_rx: Receiver<MediaCommand>,
    app_tx: Sender<AppEvent>,
) {
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSessionManager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus,
    };
    use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }

    let manager = match GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
        .and_then(|op| op.get())
    {
        Ok(m) => m,
        Err(_) => {
            let _ = app_tx.send(AppEvent::MediaUpdated(None));
            return;
        }
    };

    let mut last_track_id = String::new();
    let mut cached_art: Option<AlbumArt> = None;
    let mut last_sent_sig = String::new();
    let mut last_poll = Instant::now() - Duration::from_secs(1);

    loop {
        while let Ok(cmd) = cmd_rx.try_recv() {
            if let Ok(session) = manager.GetCurrentSession() {
                match cmd {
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
            last_poll = Instant::now() - Duration::from_secs(1);
        }

        if last_poll.elapsed() >= Duration::from_millis(300) {
            last_poll = Instant::now();
            let snapshot = match manager.GetCurrentSession() {
                Ok(session) => {
                    let app_id = session
                        .SourceAppUserModelId()
                        .map(|s| s.to_string_lossy())
                        .unwrap_or_default();

                    let is_ignored = ignored_apps
                        .read()
                        .map(|list| is_app_ignored(&list, &app_id, &app_id))
                        .unwrap_or(false);

                    if is_ignored {
                        None
                    } else {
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
                        let position_ms = timeline
                            .as_ref()
                            .and_then(|t| t.Position().ok())
                            .map(|ts| (ts.Duration / 10_000).max(0) as u64)
                            .unwrap_or(0);
                        let duration_ms = timeline
                            .as_ref()
                            .and_then(|t| t.EndTime().ok())
                            .map(|ts| (ts.Duration / 10_000).max(0) as u64)
                            .unwrap_or(0);

                        let track_id = format!("{app_id}|{artist}|{title}|{duration_ms}");
                        if track_id != last_track_id {
                            last_track_id = track_id.clone();
                            cached_art = props
                                .as_ref()
                                .and_then(|p| p.Thumbnail().ok())
                                .and_then(|thumb| decode_thumbnail_bgra(&thumb));
                        }

                        if title.trim().is_empty() && status == PlaybackStatus::Stopped {
                            None
                        } else {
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
                }
                Err(_) => None,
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

        thread::sleep(Duration::from_millis(80));
    }
}

#[cfg(windows)]
fn decode_thumbnail_bgra(
    thumb: &windows::Storage::Streams::IRandomAccessStreamReference,
) -> Option<AlbumArt> {
    use windows::Storage::Streams::DataReader;
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
        WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
        WICDecodeMetadataCacheOnDemand,
    };
    use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::Foundation::HGLOBAL;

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
        istream.Seek(0, windows::Win32::System::Com::STREAM_SEEK_SET, None).ok()?;

        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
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
        converter.CopyPixels(std::ptr::null(), stride, &mut bgra).ok()?;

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
    _cmd_rx: Receiver<MediaCommand>,
    _app_tx: Sender<AppEvent>,
) {
}
