pub mod dashboard;
pub mod dcomp;
pub mod dock;
pub mod renderer;
pub mod tray;

use crate::config::{config_path, AppConfig, IslandStyle};
use crate::events::{AppEvent, ExpandedTab, MediaCommand, NotificationCommand, UiAction};
use crate::services::calendar::tasks_path;
use crate::services::controls::{ControlCommand, ControlsService};
use crate::services::dock::{DockService, TaskbarGuard};
use crate::services::lyrics::{LyricsRequest, LyricsService, LyricsState};
use crate::services::notifications::NotificationService;
use crate::services::prayer::PrayerService;
use crate::services::smtc::SmtcService;
use crate::services::weather::WeatherService;
use crate::state::{IslandMode, IslandState, PrayerAlert, PrayerLoadState, MAX_WINDOW_HEIGHT, MAX_WINDOW_WIDTH};
use chrono::{Local, NaiveDate, Timelike};
use dcomp::DCompContext;
use renderer::{HitRegion, IslandRenderer, SliderKind, SliderTrack};
use std::cell::RefCell;
use std::sync::mpsc::{Receiver, Sender};
use std::time::Instant;
use tray::{
    TrayIcon, CMD_OPEN_SETTINGS, CMD_QUIT, CMD_RELOAD_CONFIG, CMD_RESTORE_TASKBAR,
    CMD_TOGGLE_EXPAND, WM_TRAYICON,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Gdi::{
    CombineRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, ScreenToClient, SetWindowRgn,
    RGN_AND, RGN_OR,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, UnregisterHotKey,
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_WIN, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE, VK_RETURN,
    VK_SHIFT, VK_SPACE, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics,
    IsWindowVisible, KillTimer, LoadCursorW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SetCursor, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow,
    SystemParametersInfoW, TranslateMessage, CS_HREDRAW, CS_VREDRAW, HTCLIENT, HTTRANSPARENT,
    HWND_TOPMOST, IDC_ARROW, IDC_HAND, MSG, SM_CXSCREEN, SPI_GETCLIENTAREAANIMATION,
    SWP_NOACTIVATE, SW_HIDE, SW_SHOWNA, WM_ACTIVATE, WM_APP, WM_CAPTURECHANGED, WM_CHAR,
    WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_ENDSESSION, WM_HOTKEY, WM_KEYDOWN,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCHITTEST,
    WM_QUERYENDSESSION, WM_RBUTTONUP, WM_SETCURSOR, WM_SETTINGCHANGE, WM_TIMER, WA_INACTIVE, WNDCLASSW, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

pub const WM_OPEN_DASHBOARD: u32 = WM_APP + 20;

const HOTKEY_TOGGLE_ID: i32 = 1;
const TIMER_ANIM: usize = 1;
const TIMER_TICK: usize = 2;
const TIMER_HOVER: usize = 3;
const TIMER_LEAVE_COLLAPSE: usize = 4;

pub struct AppController {
    hwnd: HWND,
    scale: f32,
    state: IslandState,
    dcomp: Option<DCompContext>,
    renderer: IslandRenderer,
    tray: TrayIcon,
    app_tx: Sender<AppEvent>,
    app_rx: Receiver<AppEvent>,
    lyrics_svc: LyricsService,
    prayer_svc: PrayerService,
    weather_svc: WeatherService,
    controls_svc: ControlsService,
    smtc_svc: SmtcService,
    notif_svc: NotificationService,
    _dock_svc: DockService,
    taskbar_guard: TaskbarGuard,

    last_pill_rect: D2D_RECT_F,
    last_pill_radius: f32,
    last_side_rect: Option<(D2D_RECT_F, f32)>,
    last_backdrop_key: Option<(bool, (i32, i32, i32, i32, i32), bool, Option<(i32, i32, i32, i32, i32)>)>,
    last_rgn_key: Option<((i32, i32, i32, i32, i32), bool, Option<(i32, i32, i32, i32, i32)>)>,
    last_window_y: i32,
    last_hits: Vec<HitRegion>,
    last_sliders: Vec<SliderTrack>,
    dragging_slider: Option<(SliderKind, D2D_RECT_F)>,
    last_brightness_sent: Instant,
    last_frame_at: Instant,
    anim_timer_running: bool,
    hover_tracking: bool,
    hover_timer_armed: bool,
    leave_timer_armed: bool,
    outside_safe_ticks: u8,
    window_shown: bool,
    os_transparency: bool,
    os_reduced_motion: bool,
    taskbar_created_msg: u32,
    last_date: NaiveDate,
    last_clock_min: u32,
    last_clock_sec: u32,
}

thread_local! {
    static APP_CTX: RefCell<Option<Box<AppController>>> = const { RefCell::new(None) };
}

pub(super) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn os_transparency_enabled() -> bool {
    let subkey = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let value = wide("EnableTransparency");
    let mut data: u32 = 1;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let err = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut data as *mut _ as *mut _),
            Some(&mut size),
        )
    };
    if err.is_ok() {
        data != 0
    } else {
        true
    }
}

fn os_reduced_motion() -> bool {
    let mut anim_enabled = BOOL(1);
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut anim_enabled as *mut _ as *mut _),
            Default::default(),
        );
    }
    !anim_enabled.as_bool()
}

fn rect_region_key(
    rect: D2D_RECT_F,
    radius: f32,
    is_notch: bool,
    scale: f32,
) -> (i32, i32, i32, i32, i32) {
    let l = ((rect.left * scale).floor() as i32 - 1).max(0);
    let t = if is_notch {
        0
    } else {
        ((rect.top * scale).floor() as i32 - 1).max(0)
    };
    let r = (rect.right * scale).ceil() as i32 + 2;
    let b = (rect.bottom * scale).ceil() as i32 + 2;
    let rad = (radius * scale).ceil() as i32;
    (l, t, r, b, rad)
}

fn apply_pill_window_region(
    hwnd: HWND,
    key: ((i32, i32, i32, i32, i32), bool, Option<(i32, i32, i32, i32, i32)>),
) {
    let ((l, t, r, b, rad), is_notch, side_key) = key;
    let diam = (rad * 2).max(2);
    unsafe {
        let main_rgn = if is_notch {
            let rr = CreateRoundRectRgn(l, t - rad, r, b, diam, diam);
            let clip = CreateRectRgn(l, t, r, b);
            let combined = CreateRectRgn(0, 0, 1, 1);
            CombineRgn(combined, rr, clip, RGN_AND);
            let _ = DeleteObject(rr);
            let _ = DeleteObject(clip);
            combined
        } else {
            CreateRoundRectRgn(l, t, r, b, diam, diam)
        };
        if let Some((sl, st, sr, sb, srad)) = side_key {
            let sdiam = (srad * 2).max(2);
            let side_rgn = CreateRoundRectRgn(sl, st, sr, sb, sdiam, sdiam);
            CombineRgn(main_rgn, main_rgn, side_rgn, RGN_OR);
            let _ = DeleteObject(side_rgn);
        }
        // Windows takes ownership of `main_rgn` on success.
        if SetWindowRgn(hwnd, main_rgn, false) == 0 {
            let _ = DeleteObject(main_rgn);
        }
    }
}

fn point_in_rect(x: f32, y: f32, r: D2D_RECT_F) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

fn point_in_rounded_rect(x: f32, y: f32, r: D2D_RECT_F, radius: f32, flush_top: bool) -> bool {
    if !point_in_rect(x, y, r) {
        return false;
    }
    let rad = radius.min((r.right - r.left) * 0.5).min((r.bottom - r.top) * 0.5);
    let cx = if x < r.left + rad {
        r.left + rad
    } else if x > r.right - rad {
        r.right - rad
    } else {
        return true;
    };
    let cy = if !flush_top && y < r.top + rad {
        r.top + rad
    } else if y > r.bottom - rad {
        r.bottom - rad
    } else {
        return true;
    };
    let dx = x - cx;
    let dy = y - cy;
    dx * dx + dy * dy <= rad * rad
}

impl AppController {
    fn is_flush_top(&self) -> bool {
        self.state.config.island.style == IslandStyle::FlushNotch
            || self.state.current_mode == IslandMode::Slim
    }

    fn reduced_motion(&self) -> bool {
        self.state
            .config
            .island
            .reduced_motion
            .unwrap_or(self.os_reduced_motion)
    }

    fn recreate_dcomp(&mut self) {
        self.renderer.invalidate_gpu();
        // Drop old DesktopWindowTarget before creating a new one on the same HWND.
        self.dcomp = None;
        self.last_backdrop_key = None;
        let phys_w = (MAX_WINDOW_WIDTH as f32 * self.scale).round().max(1.0) as u32;
        let phys_h = (MAX_WINDOW_HEIGHT as f32 * self.scale).round().max(1.0) as u32;
        self.dcomp = DCompContext::new(self.hwnd, phys_w, phys_h, self.scale * 96.0).ok();
    }

    fn reposition_window(&mut self, flush_top: bool) {
        let phys_w = (MAX_WINDOW_WIDTH as f32 * self.scale).round() as i32;
        let phys_h = (MAX_WINDOW_HEIGHT as f32 * self.scale).round() as i32;
        let want_y = if flush_top {
            0
        } else {
            (self.state.config.island.top_offset_px as f32 * self.scale).round() as i32
        };
        unsafe {
            let sw = GetSystemMetrics(SM_CXSCREEN);
            let x = (sw - phys_w) / 2;
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                x,
                want_y,
                phys_w,
                phys_h,
                SWP_NOACTIVATE,
            );
        }
        self.last_window_y = want_y;
    }

    fn needs_anim_timer(&self) -> bool {
        let springs_moving = !self.state.width_spring.is_settled()
            || !self.state.height_spring.is_settled()
            || !self.state.radius_spring.is_settled()
            || !self.state.tab_anim.is_settled();
        let eq_active = self.state.visible
            && !self.reduced_motion()
            && self.state.is_media_playing()
            && matches!(
                self.state.current_mode,
                IslandMode::CompactMusic | IslandMode::SplitMusicPrayer | IslandMode::Expanded(ExpandedTab::Music)
            );
        let sky_active = self.state.visible
            && !self.reduced_motion()
            && matches!(self.state.current_mode, IslandMode::Expanded(ExpandedTab::Prayer));
        springs_moving || eq_active || sky_active
    }

    fn sync_anim_timer(&mut self) {
        let want = self.needs_anim_timer();
        if want && !self.anim_timer_running {
            self.last_frame_at = Instant::now();
            unsafe {
                SetTimer(self.hwnd, TIMER_ANIM, 16, None);
            }
            self.anim_timer_running = true;
        } else if !want && self.anim_timer_running {
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_ANIM);
            }
            self.anim_timer_running = false;
        }
    }

    fn render_now(&mut self) {
        self.render_now_inner(true);
    }

    fn render_now_inner(&mut self, allow_retry: bool) {
        let now = Instant::now();
        let dt = now.saturating_duration_since(self.last_frame_at).as_secs_f32();
        self.last_frame_at = now;
        let reduced = self.reduced_motion();
        let _ = self.state.step_animations(dt, reduced);

        if !self.state.visible {
            if let Some(dcomp) = &self.dcomp {
                dcomp.hide_backdrop();
            }
            self.last_backdrop_key = None;
            if self.window_shown || unsafe { IsWindowVisible(self.hwnd).as_bool() } {
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
                self.window_shown = false;
            }
            if self.hover_timer_armed {
                unsafe {
                    let _ = KillTimer(self.hwnd, TIMER_HOVER);
                }
                self.hover_timer_armed = false;
            }
            if self.leave_timer_armed {
                unsafe {
                    let _ = KillTimer(self.hwnd, TIMER_LEAVE_COLLAPSE);
                }
                self.leave_timer_armed = false;
            }
            self.outside_safe_ticks = 0;
            self.sync_anim_timer();
            return;
        }

        if !self.window_shown {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNA);
            }
            self.window_shown = true;
        }

        let flush_top = self.is_flush_top();
        let want_y = if flush_top {
            0
        } else {
            (self.state.config.island.top_offset_px as f32 * self.scale).round() as i32
        };
        if want_y != self.last_window_y {
            self.reposition_window(flush_top);
        }

        if self.dcomp.is_none() {
            self.recreate_dcomp();
        }
        let Some(dcomp) = self.dcomp.as_ref() else {
            self.sync_anim_timer();
            return;
        };

        let glass_active = self.state.config.island.glass_effect
            && dcomp.has_backdrop_blur()
            && self.os_transparency;
        dcomp.begin_draw();
        let out = self.renderer.render(
            &dcomp.d2d_ctx,
            &dcomp.d2d_factory,
            &dcomp.dwrite_factory,
            MAX_WINDOW_WIDTH as f32,
            &self.state,
            now,
            reduced,
            glass_active,
        );
        self.last_pill_rect = out.pill_rect;
        self.last_pill_radius = out.corner_radius;
        self.last_side_rect = out.side_rect;
        self.last_hits = out.hits;
        self.last_sliders = out.sliders;

        let main_key = rect_region_key(out.pill_rect, out.corner_radius, flush_top, self.scale);
        let side_key = out
            .side_rect
            .map(|(sr, srad)| rect_region_key(sr, srad, false, self.scale));
        let rgn_key = (main_key, flush_top, side_key);
        let bd_key = (glass_active, main_key, flush_top, side_key);
        if self.last_backdrop_key != Some(bd_key) {
            dcomp.update_backdrop(
                glass_active,
                out.pill_rect,
                out.corner_radius,
                flush_top,
                out.side_rect,
            );
            self.last_backdrop_key = Some(bd_key);
        }
        if self.last_rgn_key != Some(rgn_key) {
            apply_pill_window_region(self.hwnd, rgn_key);
            self.last_rgn_key = Some(rgn_key);
        }

        let need_recreate = match dcomp.end_draw_and_present() {
            Ok(device_lost) => device_lost,
            Err(_) => true,
        };
        if need_recreate {
            self.recreate_dcomp();
            if allow_retry {
                self.render_now_inner(false);
                return;
            }
        }
        self.sync_anim_timer();
    }

    fn apply_config(&mut self, cfg: AppConfig, render_now: bool) {
        self.prayer_svc.update_config(cfg.prayer.clone());
        self.weather_svc.update_location(cfg.prayer.latitude, cfg.prayer.longitude);
        self.smtc_svc
            .update_media_config(cfg.media.ignored_apps.clone(), cfg.media.skip_short_or_untitled);
        self.notif_svc.update_ignored_apps(cfg.notifications.ignored_apps.clone());

        if self.state.focus.preset_minutes != cfg.island.focus_minutes {
            self.state.focus.set_preset(cfg.island.focus_minutes);
        }
        let disabled = !cfg.island.enabled;
        self.state.config = cfg;
        self.os_transparency = os_transparency_enabled();
        self.os_reduced_motion = os_reduced_motion();
        let want_hide_tb = self.state.config.dock.enabled && self.state.config.dock.hide_windows_taskbar;
        self.taskbar_guard.sync(want_hide_tb);
        dock::update_config(
            self.state.config.clone(),
            self.os_transparency,
            self.os_reduced_motion,
        );
        if disabled {
            self.state.collapse();
            if self.hover_timer_armed {
                unsafe {
                    let _ = KillTimer(self.hwnd, TIMER_HOVER);
                }
                self.hover_timer_armed = false;
            }
            if self.leave_timer_armed {
                unsafe {
                    let _ = KillTimer(self.hwnd, TIMER_LEAVE_COLLAPSE);
                }
                self.leave_timer_armed = false;
            }
            self.outside_safe_ticks = 0;
        }

        let now_dt = Local::now().naive_local();
        self.state.sync_targets(now_dt, Instant::now());
        self.reposition_window(self.is_flush_top());
        if render_now {
            self.render_now();
        }
    }

    fn apply_slider_at(&mut self, kind: SliderKind, rect: D2D_RECT_F, x: f32, force: bool) {
        let w = (rect.right - rect.left).max(1.0);
        let pct = (((x - rect.left) / w).clamp(0.0, 1.0) * 100.0).round() as u8;
        match kind {
            SliderKind::Volume => {
                self.state.controls.volume_pct = pct;
                self.state.controls.muted = pct == 0;
                self.controls_svc.send(ControlCommand::SetVolume(pct));
            }
            SliderKind::Brightness => {
                self.state.controls.brightness_pct = Some(pct);
                if force || self.last_brightness_sent.elapsed().as_millis() >= 120 {
                    self.last_brightness_sent = Instant::now();
                    self.controls_svc.send(ControlCommand::SetBrightness(pct));
                }
            }
        }
        self.render_now();
    }

    fn dispatch_action(&mut self, action: UiAction) {
        match action {
            UiAction::ToggleExpand => {
                if !self.state.config.island.enabled {
                    return;
                }
                self.state.toggle_expand();
                if self.state.expanded {
                    if self.state.active_tab == ExpandedTab::Controls {
                        self.controls_svc.send(ControlCommand::Refresh);
                    }
                    unsafe {
                        let _ = SetForegroundWindow(self.hwnd);
                    }
                } else {
                    if self.leave_timer_armed {
                        unsafe {
                            let _ = KillTimer(self.hwnd, TIMER_LEAVE_COLLAPSE);
                        }
                        self.leave_timer_armed = false;
                    }
                    self.outside_safe_ticks = 0;
                }
            }
            UiAction::Collapse => {
                if self.leave_timer_armed {
                    unsafe {
                        let _ = KillTimer(self.hwnd, TIMER_LEAVE_COLLAPSE);
                    }
                    self.leave_timer_armed = false;
                }
                self.outside_safe_ticks = 0;
                self.state.collapse();
            }
            UiAction::SwitchTab(tab) => {
                self.state.switch_tab(tab);
                if tab == ExpandedTab::Controls {
                    self.controls_svc.send(ControlCommand::Refresh);
                }
            }
            UiAction::SwapSplitFocus => {
                self.state.switch_tab(ExpandedTab::Prayer);
                self.state.focused_control_index = self
                    .state
                    .visible_tabs()
                    .iter()
                    .position(|t| *t == ExpandedTab::Prayer);
                unsafe {
                    let _ = SetForegroundWindow(self.hwnd);
                }
            }
            UiAction::MediaPlayPause => self.smtc_svc.send(MediaCommand::PlayPause),
            UiAction::MediaPrev => self.smtc_svc.send(MediaCommand::Previous),
            UiAction::MediaNext => self.smtc_svc.send(MediaCommand::Next),
            UiAction::CalendarPrevMonth => self.state.step_calendar_month(-1),
            UiAction::CalendarNextMonth => self.state.step_calendar_month(1),
            UiAction::CalendarSelectDate(d) => self.state.select_calendar_date(d),
            UiAction::CalendarResetToday => self.state.reset_calendar_today(Local::now().date_naive()),
            UiAction::CalendarFocusTaskInput => {
                self.state.task_input_active = true;
                unsafe {
                    let _ = SetForegroundWindow(self.hwnd);
                    let _ = SetFocus(self.hwnd);
                }
            }
            UiAction::CalendarToggleTask(id) => {
                if self.state.tasks.toggle_done(id) {
                    let _ = self.state.tasks.save(&tasks_path());
                }
            }
            UiAction::CalendarDeleteTask(id) => {
                if self.state.tasks.delete(id) {
                    let _ = self.state.tasks.save(&tasks_path());
                }
            }
            UiAction::FocusStartPause => {
                self.state.focus.start_or_pause(Instant::now());
            }
            UiAction::FocusReset => {
                self.state.focus.reset();
            }
            UiAction::FocusSetPreset(m) => {
                self.state.focus.set_preset(m);
            }
            UiAction::DismissFocusAlert => {
                self.state.focus.dismiss_alert();
            }
            UiAction::RefreshWeather => self.weather_svc.refresh_now(),
            UiAction::ControlToggleDarkMode => self.controls_svc.send(ControlCommand::ToggleDarkMode),
            UiAction::ControlToggleMute => self.controls_svc.send(ControlCommand::ToggleMute),
            UiAction::ControlToggleMicMute => {
                self.state.controls.mic_muted = !self.state.controls.mic_muted;
                self.controls_svc.send(ControlCommand::ToggleMicMute);
            }
            UiAction::ControlOpenWifi => self.controls_svc.send(ControlCommand::OpenWifi),
            UiAction::ControlOpenBluetooth => self.controls_svc.send(ControlCommand::OpenBluetooth),
            UiAction::ControlOpenNightLight => self.controls_svc.send(ControlCommand::OpenNightLight),
            UiAction::ControlOpenPower => self.controls_svc.send(ControlCommand::OpenPower),
            UiAction::ControlLockScreen => {
                self.state.collapse();
                self.controls_svc.send(ControlCommand::LockScreen);
            }
            UiAction::DismissPrayerAlert => self.state.dismiss_prayer_alert(),
            UiAction::DismissNotification(id) => {
                self.state.dismiss_toast();
                self.notif_svc.send(NotificationCommand::Dismiss(id));
            }
            UiAction::ClickNotification {
                id,
                app_id,
                app_name,
            } => {
                self.state.dismiss_toast();
                self.notif_svc.send(NotificationCommand::FocusApp { app_id, app_name });
                self.notif_svc.send(NotificationCommand::Dismiss(id));
            }
            UiAction::OpenSettings => {
                if self.state.expanded {
                    self.state.expanded = false;
                    self.state.task_input_active = false;
                    self.outside_safe_ticks = 0;
                    let now_dt = Local::now().naive_local();
                    self.state.sync_targets(now_dt, Instant::now());
                    self.render_now();
                }
                dashboard::open_dashboard(self.make_dashboard_snapshot(), self.app_tx.clone());
                return;
            }
        }
        let now_dt = Local::now().naive_local();
        self.state.sync_targets(now_dt, Instant::now());
        self.render_now();
        self.push_dashboard_snapshot();
    }

    fn make_dashboard_snapshot(&self) -> dashboard::DashboardSnapshot {
        dashboard::DashboardSnapshot {
            config: self.state.config.clone(),
            media: self.state.media.clone(),
            prayer: self.state.prayer.clone(),
            weather: self.state.weather.clone(),
            notification_access: self.state.notification_access.clone(),
            island_expanded: self.state.expanded,
        }
    }

    fn push_dashboard_snapshot(&self) {
        if dashboard::active_dashboard_hwnd().is_some() {
            dashboard::refresh_snapshot(self.make_dashboard_snapshot());
        }
    }

    fn drain_events(&mut self) {
        let mut dirty = false;
        let now = Instant::now();
        let now_local = Local::now();
        let now_dt = now_local.naive_local();

        while let Ok(ev) = self.app_rx.try_recv() {
            match ev {
                AppEvent::ConfigReloaded(cfg, warn) => {
                    if warn.is_none() {
                        self.apply_config(cfg, false);
                        dirty = true;
                    }
                }
                AppEvent::MediaUpdated(media) => {
                    if let Some(m) = &media {
                        let key = m.track_key();
                        if self.state.config.media.lyrics_enabled
                            && !m.title.trim().is_empty()
                            && key != self.state.lyrics_track_key
                        {
                            self.state.lyrics_track_key = key.clone();
                            self.state.lyrics = LyricsState::Loading;
                            self.lyrics_svc.request(LyricsRequest {
                                track_key: key,
                                artist: m.artist.clone(),
                                title: m.title.clone(),
                                duration_secs: m.duration_ms / 1000,
                            });
                        }
                    } else {
                        self.state.lyrics_track_key.clear();
                        self.state.lyrics = LyricsState::Idle;
                    }
                    self.state.media = media;
                    dirty = true;
                }
                AppEvent::LyricsUpdated { track_key, state } => {
                    if track_key == self.state.lyrics_track_key {
                        self.state.lyrics = state;
                        dirty = true;
                    }
                }
                AppEvent::PrayerScheduleUpdated {
                    today,
                    tomorrow,
                    source,
                } => {
                    self.state.prayer = PrayerLoadState::Ready {
                        today,
                        tomorrow,
                        source,
                    };
                    dirty = true;
                }
                AppEvent::PrayerArrived { name, time } => {
                    self.state.prayer_alert = Some(PrayerAlert {
                        name,
                        time,
                        shown_at: now,
                        dismissed: false,
                    });
                    dirty = true;
                }
                AppEvent::WeatherUpdated(weather) => {
                    self.state.weather = weather;
                    dirty = true;
                }
                AppEvent::CityGeocoded {
                    city_id,
                    lat,
                    lon,
                    tz_hours,
                } => {
                    if self.state.config.prayer.city_id == city_id {
                        self.state.config.prayer.latitude = lat;
                        self.state.config.prayer.longitude = lon;
                        self.state.config.prayer.timezone_offset_hours = tz_hours;
                        let _ = self.state.config.save(&config_path());
                        self.prayer_svc.update_config(self.state.config.prayer.clone());
                        self.weather_svc.update_location(lat, lon);
                        dirty = true;
                    }
                }
                AppEvent::ControlsUpdated(controls) => {
                    self.state.controls = controls.clone();
                    dock::update_controls(controls);
                    dirty = true;
                }
                AppEvent::NotificationAccessChanged(access) => {
                    self.state.notification_access = access;
                    dirty = true;
                }
                AppEvent::NotificationReceived(item) => {
                    if self.state.config.notifications.enabled {
                        self.state.push_notification(item, now);
                        dirty = true;
                    }
                }
                AppEvent::FullscreenChanged(fs) => {
                    self.state.fullscreen = fs;
                    if fs {
                        self.state.collapse();
                    }
                    dock::update_fullscreen(fs);
                    dirty = true;
                }
                AppEvent::MaximizedWindowChanged(max) => {
                    dock::update_slim_context(max);
                }
                AppEvent::SlimContextChanged(slim) => {
                    self.state.slim_context = slim;
                    dirty = true;
                }
                AppEvent::DockAppsUpdated {
                    apps,
                    foreground_exe,
                    foreground_hwnd,
                } => {
                    dock::update_apps(apps, foreground_exe, foreground_hwnd);
                }
                AppEvent::OpenIslandTab(tab) => {
                    if self.state.config.island.enabled {
                        self.state.switch_tab(tab);
                        self.state.expanded_at = now;
                        if tab == ExpandedTab::Controls {
                            self.controls_svc.send(ControlCommand::Refresh);
                        }
                        unsafe {
                            let _ = SetForegroundWindow(self.hwnd);
                        }
                        dirty = true;
                    }
                }
                AppEvent::DockControlCommand(cmd) => {
                    match cmd {
                        ControlCommand::ToggleMute => {
                            self.state.controls.muted = !self.state.controls.muted;
                            dock::update_controls(self.state.controls.clone());
                        }
                        ControlCommand::SetVolume(pct) => {
                            self.state.controls.volume_pct = pct.min(100);
                            self.state.controls.muted = pct == 0;
                            dock::update_controls(self.state.controls.clone());
                        }
                        _ => {}
                    }
                    self.controls_svc.send(cmd);
                    dirty = true;
                }
                AppEvent::RestoreWindowsTaskbar => {
                    self.taskbar_guard.restore();
                    self.state.config.dock.hide_windows_taskbar = false;
                    let _ = self.state.config.save(&config_path());
                    self.push_dashboard_snapshot();
                }
                AppEvent::ToggleIslandExpand => {
                    self.dispatch_action(UiAction::ToggleExpand);
                }
                AppEvent::RefreshNotificationAccess => {
                    self.notif_svc.send(NotificationCommand::RefreshAccess);
                }
                AppEvent::RefreshWeather => {
                    self.weather_svc.refresh_now();
                }
            }
        }

        let (focus_changed, focus_finished) = self.state.focus.tick(now);
        if focus_finished {
            crate::services::prayer::play_gentle_chime();
        }
        if focus_changed {
            dirty = true;
        }
        let cur_date = now_local.date_naive();
        if cur_date != self.last_date {
            if self.state.selected_date == self.last_date {
                self.state.reset_calendar_today(cur_date);
            }
            self.last_date = cur_date;
            dirty = true;
        }
        let cur_min = now_local.minute();
        if cur_min != self.last_clock_min {
            self.last_clock_min = cur_min;
            dock::redraw_if_visible();
            dirty = true;
        }
        let cur_sec = now_local.second();
        if cur_sec != self.last_clock_sec {
            self.last_clock_sec = cur_sec;
            let show_secs = matches!(
                self.state.current_mode,
                IslandMode::SplitMusicPrayer
                    | IslandMode::Preview
                    | IslandMode::Expanded(ExpandedTab::Prayer)
            ) && self
                .state
                .prayer_status(now_dt)
                .is_some_and(|ps| ps.remaining_secs > 0 && ps.remaining_secs < 3600);
            if show_secs {
                dirty = true;
            }
        }
        dock::poll_edge_reveal();
        if self.state.sync_targets(now_dt, now) {
            dirty = true;
        }
        if dirty {
            self.render_now();
            self.push_dashboard_snapshot();
        } else {
            self.sync_anim_timer();
        }
    }
}

pub fn run_app(
    config: AppConfig,
    _config_warning: Option<String>,
    open_dashboard_on_start: bool,
    app_tx: Sender<AppEvent>,
    app_rx: Receiver<AppEvent>,
    lyrics_svc: LyricsService,
    prayer_svc: PrayerService,
    weather_svc: WeatherService,
    controls_svc: ControlsService,
    smtc_svc: SmtcService,
    notif_svc: NotificationService,
    dock_svc: DockService,
) -> isize {
    let hinstance = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let class_name = wide("LilyLandIsland");

    let wc = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(island_wnd_proc),
        hInstance: hinstance.into(),
        hIcon: tray::load_app_icon(32),
        lpszClassName: PCWSTR(class_name.as_ptr()),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
        ..Default::default()
    };
    unsafe {
        let _ = RegisterClassW(&wc);
    }

    let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let x = (sw - MAX_WINDOW_WIDTH) / 2;
    let y = if config.island.style == IslandStyle::FlushNotch {
        0
    } else {
        config.island.top_offset_px
    };
    let title = wide("Lily-Land");

    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            x,
            y,
            MAX_WINDOW_WIDTH,
            MAX_WINDOW_HEIGHT,
            None,
            None,
            hinstance,
            None,
        )
        .expect("create island window")
    };

    let dpi = unsafe {
        let d = GetDpiForWindow(hwnd);
        if d == 0 { 96.0 } else { d as f32 }
    };
    let scale = dpi / 96.0;
    let phys_w = (MAX_WINDOW_WIDTH as f32 * scale).round().max(1.0) as u32;
    let phys_h = (MAX_WINDOW_HEIGHT as f32 * scale).round().max(1.0) as u32;
    if (scale - 1.0).abs() > 0.01 {
        let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
        let nx = (sw - phys_w as i32) / 2;
        unsafe {
            let _ = SetWindowPos(hwnd, HWND_TOPMOST, nx, y, phys_w as i32, phys_h as i32, SWP_NOACTIVATE);
        }
    }

    let dcomp = DCompContext::new(hwnd, phys_w, phys_h, dpi)
        .expect("DirectComposition initialization failed");
    let renderer = IslandRenderer::new(&dcomp.dwrite_factory).expect("DirectWrite renderer failed");
    let tray = TrayIcon::new(hwnd);
    let taskbar_created_msg = unsafe { RegisterWindowMessageW(PCWSTR(wide("TaskbarCreated").as_ptr())) };

    let os_transp = os_transparency_enabled();
    let os_red_motion = os_reduced_motion();
    let mut taskbar_guard = TaskbarGuard::new();
    taskbar_guard.sync(config.dock.enabled && config.dock.hide_windows_taskbar);
    let _ = dock::init_dock(config.clone(), os_transp, os_red_motion, app_tx.clone());

    let state = IslandState::new(config);
    let ctrl = Box::new(AppController {
        hwnd,
        scale,
        state,
        dcomp: Some(dcomp),
        renderer,
        tray,
        app_tx,
        app_rx,
        lyrics_svc,
        prayer_svc,
        weather_svc,
        controls_svc,
        smtc_svc,
        notif_svc,
        _dock_svc: dock_svc,
        taskbar_guard,
        last_pill_rect: D2D_RECT_F::default(),
        last_pill_radius: 15.0,
        last_side_rect: None,
        last_backdrop_key: None,
        last_rgn_key: None,
        last_window_y: y,
        last_hits: Vec::new(),
        last_sliders: Vec::new(),
        dragging_slider: None,
        last_brightness_sent: Instant::now(),
        last_frame_at: Instant::now(),
        anim_timer_running: false,
        hover_tracking: false,
        hover_timer_armed: false,
        leave_timer_armed: false,
        outside_safe_ticks: 0,
        window_shown: false,
        os_transparency: os_transp,
        os_reduced_motion: os_red_motion,
        taskbar_created_msg,
        last_date: Local::now().date_naive(),
        last_clock_min: 99,
        last_clock_sec: 99,
    });

    APP_CTX.with(|cell| {
        *cell.borrow_mut() = Some(ctrl);
    });

    // Spawn fullscreen watcher with the newly created HWND.
    let _ = crate::services::fullscreen::spawn_fullscreen_watcher(
        hwnd.0 as isize,
        APP_CTX.with(|c| c.borrow().as_ref().unwrap().app_tx.clone()),
    );

    unsafe {
        let _ = RegisterHotKey(
            hwnd,
            HOTKEY_TOGGLE_ID,
            HOT_KEY_MODIFIERS(MOD_WIN.0 | MOD_ALT.0),
            b'I' as u32,
        );
        SetTimer(hwnd, TIMER_TICK, 100, None);
    }

    APP_CTX.with(|cell| {
        if let Some(c) = cell.borrow_mut().as_mut() {
            c.state.sync_targets(Local::now().naive_local(), Instant::now());
            c.render_now();
            if open_dashboard_on_start {
                dashboard::open_dashboard(c.make_dashboard_snapshot(), c.app_tx.clone());
            }
        }
    });

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = UnregisterHotKey(hwnd, HOTKEY_TOGGLE_ID);
    }

    dock::shutdown_dock();
    APP_CTX.with(|cell| {
        cell.borrow_mut().take();
    });
    hwnd.0 as isize
}

fn handle_menu_cmd(ctrl: &mut AppController, cmd: usize) {
    match cmd {
        CMD_TOGGLE_EXPAND => ctrl.dispatch_action(UiAction::ToggleExpand),
        CMD_OPEN_SETTINGS => ctrl.dispatch_action(UiAction::OpenSettings),
        CMD_RELOAD_CONFIG => {
            let (cfg, _warn) = AppConfig::load_or_create(&config_path());
            ctrl.apply_config(cfg, true);
        }
        CMD_RESTORE_TASKBAR => {
            ctrl.taskbar_guard.restore();
            ctrl.state.config.dock.hide_windows_taskbar = false;
            let _ = ctrl.state.config.save(&config_path());
            ctrl.push_dashboard_snapshot();
        }
        CMD_QUIT => {
            ctrl.taskbar_guard.restore();
            unsafe { PostQuitMessage(0) };
        }
        _ => {}
    }
}

unsafe extern "system" fn island_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => {
            let screen_x = (lparam.0 as i32) & 0xFFFF;
            let screen_y = ((lparam.0 as i32) >> 16) & 0xFFFF;
            let mut pt = POINT {
                x: screen_x as i16 as i32,
                y: screen_y as i16 as i32,
            };
            let _ = ScreenToClient(hwnd, &mut pt);
            let inside = APP_CTX.with(|cell| {
                let Ok(borrow) = cell.try_borrow() else {
                    return false;
                };
                let Some(ctrl) = borrow.as_ref() else {
                    return false;
                };
                if !ctrl.state.visible {
                    return false;
                }
                let lx = pt.x as f32 / ctrl.scale;
                let ly = pt.y as f32 / ctrl.scale;
                let in_main = point_in_rounded_rect(
                    lx,
                    ly,
                    ctrl.last_pill_rect,
                    ctrl.last_pill_radius,
                    ctrl.is_flush_top(),
                );
                let in_side = ctrl
                    .last_side_rect
                    .map(|(sr, srad)| point_in_rounded_rect(lx, ly, sr, srad, false))
                    .unwrap_or(false);
                in_main || in_side
            });
            return LRESULT(if inside { HTCLIENT as isize } else { HTTRANSPARENT as isize });
        }
        WM_SETCURSOR => {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = ScreenToClient(hwnd, &mut pt);
            let interactive = APP_CTX.with(|cell| {
                let Ok(borrow) = cell.try_borrow() else {
                    return false;
                };
                let Some(ctrl) = borrow.as_ref() else {
                    return false;
                };
                let lx = pt.x as f32 / ctrl.scale;
                let ly = pt.y as f32 / ctrl.scale;
                ctrl.last_hits
                    .iter()
                    .any(|h| point_in_rect(lx, ly, h.rect))
            });
            let cursor = LoadCursorW(None, if interactive { IDC_HAND } else { IDC_ARROW });
            if let Ok(c) = cursor {
                SetCursor(c);
            }
            return LRESULT(1);
        }
        WM_MOUSEMOVE => {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            APP_CTX.with(|cell| {
                if let Ok(mut b) = cell.try_borrow_mut() {
                    if let Some(ctrl) = b.as_mut() {
                        let x = px / ctrl.scale;
                        let y = py / ctrl.scale;
                        if let Some((kind, rect)) = ctrl.dragging_slider {
                            ctrl.apply_slider_at(kind, rect, x, false);
                            return;
                        }
                        if ctrl.leave_timer_armed {
                            let _ = KillTimer(hwnd, TIMER_LEAVE_COLLAPSE);
                            ctrl.leave_timer_armed = false;
                        }
                        ctrl.outside_safe_ticks = 0;
                        if !ctrl.hover_tracking {
                            let mut tme = TRACKMOUSEEVENT {
                                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                                dwFlags: TME_LEAVE,
                                hwndTrack: hwnd,
                                dwHoverTime: 0,
                            };
                            let _ = TrackMouseEvent(&mut tme);
                            ctrl.hover_tracking = true;
                        }
                        let on_pill = point_in_rounded_rect(
                            x,
                            y,
                            ctrl.last_pill_rect,
                            ctrl.last_pill_radius,
                            ctrl.is_flush_top(),
                        );
                        if !on_pill {
                            if ctrl.hover_timer_armed {
                                let _ = KillTimer(hwnd, TIMER_HOVER);
                                ctrl.hover_timer_armed = false;
                            }
                            return;
                        }
                        if !ctrl.hover_timer_armed
                            && !ctrl.state.expanded
                            && !ctrl.state.hover_active
                            && ctrl.state.config.island.hover_delay_ms > 0
                            && ctrl.state.collapsed_at.elapsed() > std::time::Duration::from_millis(450)
                        {
                            ctrl.hover_timer_armed = true;
                            let base_delay = ctrl.state.config.island.hover_delay_ms.max(50);
                            let delay = if ctrl.state.current_mode == IslandMode::Slim {
                                base_delay.min(120) as u32
                            } else {
                                base_delay as u32
                            };
                            SetTimer(hwnd, TIMER_HOVER, delay, None);
                        }
                    }
                }
            });
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            APP_CTX.with(|cell| {
                if let Ok(mut b) = cell.try_borrow_mut() {
                    if let Some(ctrl) = b.as_mut() {
                        ctrl.hover_tracking = false;
                        if ctrl.hover_timer_armed {
                            let _ = KillTimer(hwnd, TIMER_HOVER);
                            ctrl.hover_timer_armed = false;
                        }
                        if ctrl.state.expanded && ctrl.dragging_slider.is_none() {
                            if !ctrl.leave_timer_armed {
                                ctrl.leave_timer_armed = true;
                                ctrl.outside_safe_ticks = 0;
                                SetTimer(hwnd, TIMER_LEAVE_COLLAPSE, 100, None);
                            }
                        } else if ctrl.state.hover_active {
                            ctrl.state.hover_active = false;
                            let now_dt = Local::now().naive_local();
                            ctrl.state.sync_targets(now_dt, Instant::now());
                            ctrl.render_now();
                        }
                    }
                }
            });
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let (slider, action) = APP_CTX.with(|cell| {
                let Ok(b) = cell.try_borrow() else {
                    return (None, None);
                };
                let Some(ctrl) = b.as_ref() else {
                    return (None, None);
                };
                let x = px / ctrl.scale;
                let y = py / ctrl.scale;
                let sl = ctrl
                    .last_sliders
                    .iter()
                    .find(|s| point_in_rect(x, y, s.rect))
                    .map(|s| (s.kind, s.rect, x));
                if sl.is_some() {
                    return (sl, None);
                }
                let act = ctrl
                    .last_hits
                    .iter()
                    .find(|h| point_in_rect(x, y, h.rect))
                    .map(|h| h.action.clone());
                (None, act)
            });
            if let Some((kind, rect, x)) = slider {
                SetCapture(hwnd);
                APP_CTX.with(|cell| {
                    if let Ok(mut b) = cell.try_borrow_mut() {
                        if let Some(ctrl) = b.as_mut() {
                            ctrl.dragging_slider = Some((kind, rect));
                            ctrl.apply_slider_at(kind, rect, x, true);
                        }
                    }
                });
                return LRESULT(0);
            }
            if let Some(act) = action {
                APP_CTX.with(|cell| {
                    if let Ok(mut b) = cell.try_borrow_mut() {
                        if let Some(ctrl) = b.as_mut() {
                            if act != UiAction::CalendarFocusTaskInput {
                                ctrl.state.task_input_active = false;
                            }
                            ctrl.state.focused_control_index = None;
                            ctrl.dispatch_action(act);
                        }
                    }
                });
            } else {
                APP_CTX.with(|cell| {
                    if let Ok(mut b) = cell.try_borrow_mut() {
                        if let Some(ctrl) = b.as_mut() {
                            if ctrl.state.task_input_active {
                                ctrl.state.task_input_active = false;
                                ctrl.render_now();
                            }
                        }
                    }
                });
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let released = APP_CTX.with(|cell| {
                let Ok(mut b) = cell.try_borrow_mut() else { return None };
                let ctrl = b.as_mut()?;
                let sl = ctrl.dragging_slider.take()?;
                Some((sl.0, sl.1, px / ctrl.scale))
            });
            if let Some((kind, rect, x)) = released {
                let _ = ReleaseCapture();
                APP_CTX.with(|cell| {
                    if let Ok(mut b) = cell.try_borrow_mut() {
                        if let Some(ctrl) = b.as_mut() {
                            ctrl.apply_slider_at(kind, rect, x, true);
                        }
                    }
                });
            }
            return LRESULT(0);
        }
        WM_CAPTURECHANGED => {
            APP_CTX.with(|cell| {
                if let Ok(mut b) = cell.try_borrow_mut() {
                    if let Some(ctrl) = b.as_mut() {
                        ctrl.dragging_slider = None;
                    }
                }
            });
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            if let Some(cmd) = TrayIcon::show_context_menu(hwnd) {
                APP_CTX.with(|cell| {
                    if let Ok(mut b) = cell.try_borrow_mut() {
                        if let Some(ctrl) = b.as_mut() {
                            handle_menu_cmd(ctrl, cmd);
                        }
                    }
                });
            }
            return LRESULT(0);
        }
        WM_OPEN_DASHBOARD => {
            APP_CTX.with(|cell| {
                if let Ok(b) = cell.try_borrow() {
                    if let Some(ctrl) = b.as_ref() {
                        dashboard::open_dashboard(ctrl.make_dashboard_snapshot(), ctrl.app_tx.clone());
                    }
                }
            });
            return LRESULT(0);
        }
        WM_TRAYICON => {
            let ev = (lparam.0 as u32) & 0xFFFF;
            if ev == WM_RBUTTONUP {
                if let Some(cmd) = TrayIcon::show_context_menu(hwnd) {
                    APP_CTX.with(|cell| {
                        if let Ok(mut b) = cell.try_borrow_mut() {
                            if let Some(ctrl) = b.as_mut() {
                                handle_menu_cmd(ctrl, cmd);
                            }
                        }
                    });
                }
            } else if ev == WM_LBUTTONDBLCLK {
                APP_CTX.with(|cell| {
                    if let Ok(b) = cell.try_borrow() {
                        if let Some(ctrl) = b.as_ref() {
                            dashboard::open_dashboard(ctrl.make_dashboard_snapshot(), ctrl.app_tx.clone());
                        }
                    }
                });
            } else if ev == WM_LBUTTONDOWN {
                APP_CTX.with(|cell| {
                    if let Ok(mut b) = cell.try_borrow_mut() {
                        if let Some(ctrl) = b.as_mut() {
                            ctrl.dispatch_action(UiAction::ToggleExpand);
                        }
                    }
                });
            }
            return LRESULT(0);
        }
        WM_HOTKEY => {
            if wparam.0 as i32 == HOTKEY_TOGGLE_ID {
                APP_CTX.with(|cell| {
                    if let Ok(mut b) = cell.try_borrow_mut() {
                        if let Some(ctrl) = b.as_mut() {
                            ctrl.dispatch_action(UiAction::ToggleExpand);
                        }
                    }
                });
            }
            return LRESULT(0);
        }
        WM_CHAR => {
            let code = wparam.0 as u32;
            APP_CTX.with(|cell| {
                if let Ok(mut b) = cell.try_borrow_mut() {
                    if let Some(ctrl) = b.as_mut() {
                        if !ctrl.state.task_input_active {
                            return;
                        }
                        if let Some(ch) = char::from_u32(code) {
                            match ch {
                                '\r' | '\n' => {
                                    if !ctrl.state.task_draft.trim().is_empty() {
                                        let date = ctrl.state.selected_date;
                                        let text = std::mem::take(&mut ctrl.state.task_draft);
                                        if ctrl.state.tasks.add(date, &text).is_some() {
                                            let _ = ctrl.state.tasks.save(&tasks_path());
                                        }
                                    } else {
                                        ctrl.state.task_input_active = false;
                                    }
                                    ctrl.render_now();
                                }
                                '\x08' => {
                                    ctrl.state.task_draft.pop();
                                    ctrl.render_now();
                                }
                                c if !c.is_control() => {
                                    if ctrl.state.task_draft.chars().count() < 56 {
                                        ctrl.state.task_draft.push(c);
                                        ctrl.render_now();
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
            });
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            let shift = unsafe {
                (windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(VK_SHIFT.0 as i32) as u16)
                    & 0x8000
                    != 0
            };
            APP_CTX.with(|cell| {
                if let Ok(mut b) = cell.try_borrow_mut() {
                    if let Some(ctrl) = b.as_mut() {
                        if ctrl.state.task_input_active {
                            if vk == VK_ESCAPE.0 {
                                ctrl.state.task_input_active = false;
                                ctrl.render_now();
                            }
                            return;
                        }
                        if vk == VK_ESCAPE.0 {
                            ctrl.dispatch_action(UiAction::Collapse);
                        } else if vk == VK_TAB.0 {
                            ctrl.state.move_focus(if shift { -1 } else { 1 });
                            ctrl.render_now();
                        } else if vk == VK_RETURN.0 || vk == VK_SPACE.0 {
                            if let Some(act) = ctrl.state.activate_focused() {
                                ctrl.dispatch_action(act);
                            }
                        }
                    }
                }
            });
            return LRESULT(0);
        }
        WM_TIMER => {
            let id = wparam.0;
            APP_CTX.with(|cell| {
                if let Ok(mut b) = cell.try_borrow_mut() {
                    if let Some(ctrl) = b.as_mut() {
                        if id == TIMER_ANIM {
                            ctrl.render_now();
                        } else if id == TIMER_TICK {
                            ctrl.drain_events();
                        } else if id == TIMER_HOVER {
                            let _ = KillTimer(hwnd, TIMER_HOVER);
                            ctrl.hover_timer_armed = false;
                            if ctrl.hover_tracking && !ctrl.state.expanded {
                                if ctrl.state.config.island.hover_to_expand {
                                    ctrl.state.open_expanded_from_hover();
                                    let now_dt = Local::now().naive_local();
                                    ctrl.state.sync_targets(now_dt, Instant::now());
                                    ctrl.render_now();
                                    ctrl.push_dashboard_snapshot();
                                } else {
                                    ctrl.state.hover_active = true;
                                    let now_dt = Local::now().naive_local();
                                    ctrl.state.sync_targets(now_dt, Instant::now());
                                    ctrl.render_now();
                                }
                            }
                        } else if id == TIMER_LEAVE_COLLAPSE {
                            if !ctrl.state.expanded || ctrl.dragging_slider.is_some() || ctrl.state.task_input_active {
                                let _ = KillTimer(hwnd, TIMER_LEAVE_COLLAPSE);
                                ctrl.leave_timer_armed = false;
                                ctrl.outside_safe_ticks = 0;
                                return;
                            }
                            let mut pt = POINT::default();
                            let _ = GetCursorPos(&mut pt);
                            let _ = ScreenToClient(hwnd, &mut pt);
                            let lx = pt.x as f32 / ctrl.scale;
                            let ly = pt.y as f32 / ctrl.scale;
                            // Generous leave buffer so moving slightly below the nav bar stays open.
                            let safe = D2D_RECT_F {
                                left: ctrl.last_pill_rect.left - 48.0,
                                top: 0.0,
                                right: ctrl.last_pill_rect.right + 48.0,
                                bottom: ctrl.last_pill_rect.bottom + 72.0,
                            };
                            if point_in_rect(lx, ly, safe) {
                                ctrl.outside_safe_ticks = 0;
                            } else {
                                ctrl.outside_safe_ticks = ctrl.outside_safe_ticks.saturating_add(1);
                                if ctrl.outside_safe_ticks >= 2 {
                                    ctrl.outside_safe_ticks = 0;
                                    ctrl.dispatch_action(UiAction::Collapse);
                                }
                            }
                        }
                    }
                }
            });
            return LRESULT(0);
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                APP_CTX.with(|cell| {
                    if let Ok(mut b) = cell.try_borrow_mut() {
                        if let Some(ctrl) = b.as_mut() {
                            ctrl.state.task_input_active = false;
                            if ctrl.state.expanded
                                && ctrl.state.expanded_at.elapsed()
                                    > std::time::Duration::from_millis(250)
                            {
                                ctrl.dispatch_action(UiAction::Collapse);
                            }
                        }
                    }
                });
            }
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as f32;
            if new_dpi >= 48.0 {
                APP_CTX.with(|cell| {
                    if let Ok(mut b) = cell.try_borrow_mut() {
                        if let Some(ctrl) = b.as_mut() {
                            ctrl.scale = new_dpi / 96.0;
                            ctrl.last_rgn_key = None;
                            ctrl.reposition_window(ctrl.is_flush_top());
                            ctrl.recreate_dcomp();
                            ctrl.render_now();
                        }
                    }
                });
            }
            return LRESULT(0);
        }
        WM_DISPLAYCHANGE => {
            APP_CTX.with(|cell| {
                if let Ok(mut b) = cell.try_borrow_mut() {
                    if let Some(ctrl) = b.as_mut() {
                        ctrl.last_rgn_key = None;
                        ctrl.reposition_window(ctrl.is_flush_top());
                        ctrl.render_now();
                    }
                }
            });
            return LRESULT(0);
        }
        WM_SETTINGCHANGE => {
            APP_CTX.with(|cell| {
                if let Ok(mut b) = cell.try_borrow_mut() {
                    if let Some(ctrl) = b.as_mut() {
                        ctrl.os_transparency = os_transparency_enabled();
                        ctrl.os_reduced_motion = os_reduced_motion();
                        dock::update_config(
                            ctrl.state.config.clone(),
                            ctrl.os_transparency,
                            ctrl.os_reduced_motion,
                        );
                        ctrl.render_now();
                    }
                }
            });
            return LRESULT(0);
        }
        WM_QUERYENDSESSION | WM_ENDSESSION => {
            APP_CTX.with(|cell| {
                if let Ok(mut b) = cell.try_borrow_mut() {
                    if let Some(ctrl) = b.as_mut() {
                        ctrl.taskbar_guard.restore();
                    }
                }
            });
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        WM_DESTROY => {
            APP_CTX.with(|cell| {
                if let Ok(mut b) = cell.try_borrow_mut() {
                    if let Some(ctrl) = b.as_mut() {
                        ctrl.taskbar_guard.restore();
                    }
                }
            });
            dock::shutdown_dock();
            PostQuitMessage(0);
            return LRESULT(0);
        }
        other => {
            APP_CTX.with(|cell| {
                if let Ok(mut b) = cell.try_borrow_mut() {
                    if let Some(ctrl) = b.as_mut() {
                        if ctrl.taskbar_created_msg != 0 && other == ctrl.taskbar_created_msg {
                            ctrl.tray.re_add();
                            ctrl.taskbar_guard.reapply_if_hidden();
                        }
                    }
                }
            });
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flush_notch_top_corners_are_clickable() {
        let rect = D2D_RECT_F {
            left: 100.0,
            top: 0.0,
            right: 300.0,
            bottom: 40.0,
        };
        assert!(point_in_rounded_rect(101.0, 1.0, rect, 20.0, true));
        assert!(point_in_rounded_rect(299.0, 1.0, rect, 20.0, true));
        assert!(!point_in_rounded_rect(101.0, 1.0, rect, 20.0, false));
        assert!(!point_in_rounded_rect(101.0, 39.0, rect, 20.0, true));
    }

    #[test]
    fn rect_region_key_scales_with_dpi() {
        let rect = D2D_RECT_F {
            left: 100.0,
            top: 2.0,
            right: 300.0,
            bottom: 42.0,
        };
        assert_eq!(rect_region_key(rect, 16.0, false, 1.5), (149, 2, 452, 65, 24));
        assert_eq!(rect_region_key(rect, 16.0, true, 1.5).1, 0);
    }
}
