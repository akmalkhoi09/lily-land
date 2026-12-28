use crate::config::{config_path, sync_windows_autostart, AppConfig, IslandStyle};
use crate::events::{AppEvent, MediaSnapshot, PlaybackStatus};
use crate::services::notifications::NotificationAccessState;
use crate::services::prayer::myquran::{self, CityOption};
use crate::services::prayer::next_prayer_status;
use crate::state::PrayerLoadState;
use chrono::Local;
use std::cell::RefCell;
use std::sync::mpsc::Sender;
use std::thread;
use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1RenderTarget,
    ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_FEATURE, DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, DWRITE_FONT_STRETCH_NORMAL,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_READING_DIRECTION_LEFT_TO_RIGHT,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_TEXT_RANGE, DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateFontW, CreateSolidBrush, DeleteObject, ScreenToClient, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, FF_DONTCARE, FW_NORMAL, HBRUSH, HFONT,
    OUT_DEFAULT_PRECIS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE, VK_RETURN, VK_SHIFT,
    VK_SPACE, VK_TAB,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetCursorPos, GetSystemMetrics,
    GetWindowTextLengthW, GetWindowTextW, LoadCursorW, MoveWindow, PostMessageW, RegisterClassW,
    SendMessageW, SetCursor, SetForegroundWindow, ShowWindow, CS_HREDRAW,
    CS_VREDRAW, ES_AUTOHSCROLL, IDC_ARROW, IDC_HAND, MINMAXINFO, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_SHOW,
    WM_APP, WM_CLOSE, WM_CTLCOLOREDIT, WM_DESTROY, WM_GETMINMAXINFO, WM_LBUTTONDOWN, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_PAINT, WM_SETCURSOR, WM_SETFONT, WM_SIZE, WNDCLASSW, WS_CAPTION, WS_CHILD,
    WS_CLIPCHILDREN, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU, WS_THICKFRAME,
    WS_VISIBLE, WM_KEYDOWN,
};

// Warm alabaster palette (WCAG 2.x checked by unit test at bottom of file).
pub const DASH_BG: u32 = 0xF7F6F2;
pub const DASH_SIDEBAR: u32 = 0xEFEEE9;
pub const DASH_CARD: u32 = 0xFFFFFF;
pub const DASH_BORDER: u32 = 0xE2E0D8;
pub const DASH_CONTROL_BORDER: u32 = 0x87847B;
pub const DASH_INK: u32 = 0x141413;
pub const DASH_INK_ON_DARK: u32 = 0xFAF9F6;
pub const DASH_INK_SECONDARY: u32 = 0x52504A;
pub const DASH_INK_MUTED: u32 = 0x636059;
pub const DASH_ACCENT_EMERALD: u32 = 0x0F766E;
pub const DASH_PILL_EMERALD: u32 = 0x34D399;
pub const DASH_WARN_BG: u32 = 0xFEF3C7;
pub const DASH_WARN_TEXT: u32 = 0x92400E;
pub const DASH_ERROR_TEXT: u32 = 0xB91C1C;
pub const DASH_HOVER_TINT: u32 = 0xE8E6DF;

const SIDEBAR_W: f32 = 224.0;
const WM_DASH_CITY_RESULTS: u32 = WM_APP + 61;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DashPage {
    DynamicIsland,
    MusicLyrics,
    Prayer,
    Notifications,
    Guide,
}

impl DashPage {
    const ALL: [DashPage; 5] = [
        DashPage::DynamicIsland,
        DashPage::MusicLyrics,
        DashPage::Prayer,
        DashPage::Notifications,
        DashPage::Guide,
    ];

    fn label(self) -> &'static str {
        match self {
            DashPage::DynamicIsland => "Dynamic Island",
            DashPage::MusicLyrics => "Musik & Lirik",
            DashPage::Prayer => "Jadwal Sholat",
            DashPage::Notifications => "Notifikasi",
            DashPage::Guide => "Panduan",
        }
    }
}

#[derive(Debug, Clone)]
pub struct DashboardSnapshot {
    pub config: AppConfig,
    pub media: Option<MediaSnapshot>,
    pub prayer: PrayerLoadState,
    pub notification_access: NotificationAccessState,
    pub island_expanded: bool,
}

#[derive(Debug, Clone)]
enum DashAction {
    SelectPage(DashPage),
    ToggleIslandExpand,
    SetStyle(IslandStyle),
    ToggleIslandEnabled,
    ToggleLyricsEnabled,
    ToggleStandbyDate,
    ToggleHideFullscreen,
    TogglePrayerFullscreen,
    ToggleNotificationsEnabled,
    ToggleAutoStart,
    SetHoverDelay(u64),
    SetCountdown(u32),
    ToggleMediaEnabled,
    ToggleSkipUntitled,
    SaveMediaIgnore,
    SearchCity,
    SelectCity(usize),
    TogglePrayerChime,
    TogglePrivacyHideBody,
    SetNotifDuration(u64),
    SaveNotifIgnore,
    OpenPackagingFolder,
    OpenConfigFile,
}

#[derive(Debug, Clone)]
struct HitItem {
    rect: D2D_RECT_F,
    action: DashAction,
    is_sidebar: bool,
}

#[derive(Debug, Clone)]
enum CitySearchState {
    Idle,
    Loading,
    Results(Vec<CityOption>),
    Error(String),
}

struct DashboardState {
    hwnd: HWND,
    scale: f32,
    width_dip: f32,
    height_dip: f32,
    page: DashPage,
    scroll_y: f32,
    content_height: f32,
    hovered_idx: Option<usize>,
    focused_idx: Option<usize>,
    hover_tracking: bool,

    snapshot: DashboardSnapshot,
    app_tx: Sender<AppEvent>,
    status_note: Option<(String, bool)>, // (message, is_error)
    city_search: CitySearchState,

    d2d_factory: ID2D1Factory,
    dwrite_factory: IDWriteFactory,
    rt: Option<ID2D1HwndRenderTarget>,
    fmt_title: IDWriteTextFormat,
    fmt_brand: IDWriteTextFormat,
    fmt_nav: IDWriteTextFormat,
    fmt_nav_active: IDWriteTextFormat,
    fmt_row_title: IDWriteTextFormat,
    fmt_row_sub: IDWriteTextFormat,
    fmt_row_sub_wrap: IDWriteTextFormat,
    fmt_meta: IDWriteTextFormat,
    fmt_meta_right: IDWriteTextFormat,
    fmt_btn_center: IDWriteTextFormat,
    fmt_btn_dark: IDWriteTextFormat,
    fmt_small_center: IDWriteTextFormat,

    edit_font: HFONT,
    edit_bg_brush: HBRUSH,
    h_media_ignore: HWND,
    h_city_query: HWND,
    h_notif_ignore: HWND,

    hits: Vec<HitItem>,
}

thread_local! {
    static DASH_STATE: RefCell<Option<DashboardState>> = const { RefCell::new(None) };
    static DASH_CLASS_READY: RefCell<bool> = const { RefCell::new(false) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn color(hex: u32, alpha: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((hex >> 16) & 0xFF) as f32 / 255.0,
        g: ((hex >> 8) & 0xFF) as f32 / 255.0,
        b: (hex & 0xFF) as f32 / 255.0,
        a: alpha,
    }
}

fn pt_in_rect(x: f32, y: f32, r: D2D_RECT_F) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

fn get_dpi_scale(hwnd: HWND) -> f32 {
    unsafe {
        let dpi = windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd);
        if dpi == 0 {
            1.0
        } else {
            dpi as f32 / 96.0
        }
    }
}

pub fn active_dashboard_hwnd() -> Option<HWND> {
    DASH_STATE.with(|c| c.borrow().as_ref().map(|s| s.hwnd))
}

pub fn is_dashboard_message(msg: &windows::Win32::UI::WindowsAndMessaging::MSG) -> bool {
    let Some(hwnd) = active_dashboard_hwnd() else {
        return false;
    };
    if msg.hwnd == hwnd {
        return false;
    }
    // Check if target is one of the embedded EDIT controls.
    let is_child = DASH_STATE.with(|c| {
        c.borrow().as_ref().map(|s| {
            msg.hwnd == s.h_media_ignore
                || msg.hwnd == s.h_city_query
                || msg.hwnd == s.h_notif_ignore
        }).unwrap_or(false)
    });
    if !is_child {
        return false;
    }
    if msg.message == WM_KEYDOWN {
        let vk = msg.wParam.0 as u16;
        if vk == VK_ESCAPE.0 {
            unsafe {
                let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            return true;
        }
        if vk == VK_TAB.0 {
            unsafe {
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(hwnd);
            }
            return true;
        }
        if vk == VK_RETURN.0 {
            DASH_STATE.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(s) = b.as_mut() {
                        match s.page {
                            DashPage::Prayer => s.run_action(DashAction::SearchCity),
                            DashPage::MusicLyrics => s.run_action(DashAction::SaveMediaIgnore),
                            DashPage::Notifications => s.run_action(DashAction::SaveNotifIgnore),
                            _ => {}
                        }
                        s.paint();
                    }
                }
            });
            return true;
        }
    }
    false
}

pub fn refresh_snapshot(snapshot: DashboardSnapshot) {
    DASH_STATE.with(|c| {
        if let Ok(mut b) = c.try_borrow_mut() {
            if let Some(s) = b.as_mut() {
                s.snapshot = snapshot;
                s.paint();
            }
        }
    });
}

pub fn open_dashboard(snapshot: DashboardSnapshot, app_tx: Sender<AppEvent>) {
    if let Some(existing) = active_dashboard_hwnd() {
        refresh_snapshot(snapshot);
        unsafe {
            let _ = ShowWindow(existing, SW_SHOW);
            let _ = SetForegroundWindow(existing);
        }
        return;
    }

    let hinstance = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let class_name = wide("LilyLandDashboard");

    DASH_CLASS_READY.with(|ready| {
        if !*ready.borrow() {
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(dash_wnd_proc),
                hInstance: hinstance.into(),
                hIcon: crate::ui::tray::create_simple_tray_icon(),
                lpszClassName: PCWSTR(class_name.as_ptr()),
                hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
                ..Default::default()
            };
            unsafe {
                let _ = RegisterClassW(&wc);
            }
            *ready.borrow_mut() = true;
        }
    });

    let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    let w = 940;
    let h = 710;
    let x = ((sw - w) / 2).max(20);
    let y = ((sh - h) / 2).max(20);
    let title = wide("Lily-Land");

    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_OVERLAPPED
                | WS_CAPTION
                | WS_SYSMENU
                | WS_MINIMIZEBOX
                | WS_MAXIMIZEBOX
                | WS_THICKFRAME
                | WS_CLIPCHILDREN
                | WS_VISIBLE,
            x,
            y,
            w,
            h,
            HWND::default(),
            None,
            hinstance,
            None,
        )
        .unwrap_or_default()
    };
    if hwnd.0.is_null() {
        return;
    }

    // Blend native Windows 11 titlebar with the warm alabaster surface.
    unsafe {
        let dark_mode: i32 = 0;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(20),
            &dark_mode as *const _ as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        let caption_color: u32 = 0x00F2F6F7; // COLORREF BGR for #F7F6F2
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(35),
            &caption_color as *const _ as *const _,
            std::mem::size_of::<u32>() as u32,
        );
        let text_color: u32 = 0x00131414; // COLORREF BGR for #141413
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(36),
            &text_color as *const _ as *const _,
            std::mem::size_of::<u32>() as u32,
        );
    }

    let d2d_factory: ID2D1Factory =
        unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).expect("d2d factory") };
    let dwrite_factory: IDWriteFactory =
        unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).expect("dwrite factory") };

    let make_fmt = |size: f32,
                    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
                    align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
                    v_align: windows::Win32::Graphics::DirectWrite::DWRITE_PARAGRAPH_ALIGNMENT,
                    wrap: bool|
     -> IDWriteTextFormat {
        let fam = wide("Segoe UI Variable");
        let loc = wide("id-ID");
        unsafe {
            let f = dwrite_factory
                .CreateTextFormat(
                    PCWSTR(fam.as_ptr()),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    PCWSTR(loc.as_ptr()),
                )
                .expect("text format");
            let _ = f.SetTextAlignment(align);
            let _ = f.SetParagraphAlignment(v_align);
            let _ = f.SetWordWrapping(if wrap {
                DWRITE_WORD_WRAPPING_WRAP
            } else {
                DWRITE_WORD_WRAPPING_NO_WRAP
            });
            let _ = f.SetReadingDirection(DWRITE_READING_DIRECTION_LEFT_TO_RIGHT);
            f
        }
    };

    let scale = get_dpi_scale(hwnd);
    let edit_font_name = wide("Segoe UI");
    let edit_font = unsafe {
        CreateFontW(
            -(13.0 * scale).round() as i32,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            PCWSTR(edit_font_name.as_ptr()),
        )
    };
    let edit_bg_brush = unsafe { CreateSolidBrush(windows::Win32::Foundation::COLORREF(0x00FFFFFF)) };

    let make_edit = |initial: &str| -> HWND {
        let cls = wide("EDIT");
        let txt = wide(initial);
        unsafe {
            let ctrl = CreateWindowExW(
                Default::default(),
                PCWSTR(cls.as_ptr()),
                PCWSTR(txt.as_ptr()),
                windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                    WS_CHILD.0 | ES_AUTOHSCROLL as u32,
                ),
                0,
                0,
                100,
                24,
                hwnd,
                None,
                hinstance,
                None,
            )
            .unwrap_or_default();
            SendMessageW(ctrl, WM_SETFONT, WPARAM(edit_font.0 as usize), LPARAM(1));
            ctrl
        }
    };

    let h_media_ignore = make_edit(&snapshot.config.media.ignored_apps.join(", "));
    let h_city_query = make_edit("");
    let h_notif_ignore = make_edit(&snapshot.config.notifications.ignored_apps.join(", "));

    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rc);
    }
    let width_dip = (rc.right - rc.left).max(1) as f32 / scale;
    let height_dip = (rc.bottom - rc.top).max(1) as f32 / scale;

    let fmt_title = make_fmt(24.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, false);
    let fmt_brand = make_fmt(15.5, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, false);
    let fmt_nav = make_fmt(13.0, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, false);
    let fmt_nav_active = make_fmt(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, false);
    let fmt_row_title = make_fmt(13.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, false);
    let fmt_row_sub = make_fmt(11.8, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, false);
    let fmt_row_sub_wrap = make_fmt(12.2, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_NEAR, true);
    let fmt_meta = make_fmt(11.5, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, false);
    let fmt_meta_right = make_fmt(12.0, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, false);
    let fmt_btn_center = make_fmt(12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, false);
    let fmt_btn_dark = make_fmt(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, false);
    let fmt_small_center = make_fmt(11.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, false);

    let mut state = DashboardState {
        hwnd,
        scale,
        width_dip,
        height_dip,
        page: DashPage::DynamicIsland,
        scroll_y: 0.0,
        content_height: 0.0,
        hovered_idx: None,
        focused_idx: None,
        hover_tracking: false,
        snapshot,
        app_tx,
        status_note: None,
        city_search: CitySearchState::Idle,
        d2d_factory,
        dwrite_factory,
        rt: None,
        fmt_title,
        fmt_brand,
        fmt_nav,
        fmt_nav_active,
        fmt_row_title,
        fmt_row_sub,
        fmt_row_sub_wrap,
        fmt_meta,
        fmt_meta_right,
        fmt_btn_center,
        fmt_btn_dark,
        fmt_small_center,
        edit_font,
        edit_bg_brush,
        h_media_ignore,
        h_city_query,
        h_notif_ignore,
        hits: Vec::new(),
    };

    state.ensure_render_target();
    state.paint();

    DASH_STATE.with(|c| {
        *c.borrow_mut() = Some(state);
    });
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

fn get_edit_text(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 1];
        let copied = GetWindowTextW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..copied.max(0) as usize])
    }
}

fn parse_csv_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn open_path(hwnd: HWND, path: &std::path::Path) {
    let op = wide("open");
    let target = wide(&path.to_string_lossy());
    unsafe {
        let _ = ShellExecuteW(
            hwnd,
            PCWSTR(op.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOW,
        );
    }
}

impl DashboardState {
    fn ensure_render_target(&mut self) {
        if self.rt.is_some() {
            return;
        }
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        let px_w = (rc.right - rc.left).max(1) as u32;
        let px_h = (rc.bottom - rc.top).max(1) as u32;
        let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: self.scale * 96.0,
            dpiY: self.scale * 96.0,
            ..Default::default()
        };
        let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd: self.hwnd,
            pixelSize: D2D_SIZE_U {
                width: px_w,
                height: px_h,
            },
            presentOptions: D2D1_PRESENT_OPTIONS_NONE,
        };
        if let Ok(rt) = unsafe { self.d2d_factory.CreateHwndRenderTarget(&rt_props, &hwnd_props) } {
            unsafe {
                rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }
            self.rt = Some(rt);
        }
    }

    fn resize(&mut self, px_w: u32, px_h: u32) {
        self.scale = get_dpi_scale(self.hwnd);
        self.width_dip = px_w.max(1) as f32 / self.scale;
        self.height_dip = px_h.max(1) as f32 / self.scale;
        if let Some(rt) = &self.rt {
            unsafe {
                rt.SetDpi(self.scale * 96.0, self.scale * 96.0);
                let _ = rt.Resize(&D2D_SIZE_U {
                    width: px_w.max(1),
                    height: px_h.max(1),
                });
            }
        }
        self.paint();
    }

    fn hide_all_edits(&self) {
        unsafe {
            let _ = ShowWindow(self.h_media_ignore, SW_HIDE);
            let _ = ShowWindow(self.h_city_query, SW_HIDE);
            let _ = ShowWindow(self.h_notif_ignore, SW_HIDE);
        }
    }

    fn position_edit(&self, edit: HWND, r: D2D_RECT_F) {
        let x = (r.left * self.scale).round() as i32;
        let y = (r.top * self.scale).round() as i32;
        let w = ((r.right - r.left) * self.scale).round().max(10.0) as i32;
        let h = ((r.bottom - r.top) * self.scale).round().max(10.0) as i32;
        let visible = r.bottom > 10.0 && r.top < self.height_dip - 10.0;
        unsafe {
            if visible {
                let _ = MoveWindow(edit, x, y, w, h, true);
                let _ = ShowWindow(edit, SW_SHOW);
            } else {
                let _ = ShowWindow(edit, SW_HIDE);
            }
        }
    }

    fn persist_config(&mut self, note: Option<&str>) {
        let path = config_path();
        match self.snapshot.config.save(&path) {
            Ok(()) => {
                let _ = self
                    .app_tx
                    .send(AppEvent::ConfigReloaded(self.snapshot.config.clone(), None));
                if let Some(n) = note {
                    self.status_note = Some((n.to_string(), false));
                } else {
                    self.status_note = None;
                }
            }
            Err(err) => {
                self.status_note = Some((err, true));
            }
        }
    }

    fn run_action(&mut self, action: DashAction) {
        match action {
            DashAction::SelectPage(page) => {
                self.page = page;
                self.scroll_y = 0.0;
                self.focused_idx = None;
                self.status_note = None;
            }
            DashAction::ToggleIslandExpand => {
                let _ = self.app_tx.send(AppEvent::ToggleIslandExpand);
            }
            DashAction::SetStyle(style) => {
                self.snapshot.config.island.style = style;
                self.persist_config(None);
            }
            DashAction::ToggleIslandEnabled => {
                self.snapshot.config.island.enabled = !self.snapshot.config.island.enabled;
                self.persist_config(None);
            }
            DashAction::ToggleLyricsEnabled => {
                self.snapshot.config.media.lyrics_enabled =
                    !self.snapshot.config.media.lyrics_enabled;
                self.persist_config(None);
            }
            DashAction::ToggleStandbyDate => {
                self.snapshot.config.island.show_date_in_standby =
                    !self.snapshot.config.island.show_date_in_standby;
                self.persist_config(None);
            }
            DashAction::ToggleHideFullscreen => {
                self.snapshot.config.island.hide_in_fullscreen =
                    !self.snapshot.config.island.hide_in_fullscreen;
                self.persist_config(None);
            }
            DashAction::TogglePrayerFullscreen => {
                self.snapshot.config.island.prayer_override_fullscreen =
                    !self.snapshot.config.island.prayer_override_fullscreen;
                self.persist_config(None);
            }
            DashAction::ToggleNotificationsEnabled => {
                self.snapshot.config.notifications.enabled =
                    !self.snapshot.config.notifications.enabled;
                self.persist_config(None);
            }
            DashAction::ToggleAutoStart => {
                let next = !self.snapshot.config.general.auto_start;
                self.snapshot.config.general.auto_start = next;
                if let Ok(exe) = std::env::current_exe() {
                    if let Err(err) = sync_windows_autostart(next, &exe) {
                        self.status_note = Some((err, true));
                        return;
                    }
                }
                self.persist_config(None);
            }
            DashAction::SetHoverDelay(ms) => {
                self.snapshot.config.island.hover_delay_ms = ms;
                self.persist_config(None);
            }
            DashAction::SetCountdown(m) => {
                self.snapshot.config.prayer.countdown_minutes = m;
                self.persist_config(None);
            }
            DashAction::ToggleMediaEnabled => {
                self.snapshot.config.media.enabled = !self.snapshot.config.media.enabled;
                self.persist_config(None);
            }
            DashAction::ToggleSkipUntitled => {
                self.snapshot.config.media.skip_short_or_untitled =
                    !self.snapshot.config.media.skip_short_or_untitled;
                self.persist_config(None);
            }
            DashAction::SaveMediaIgnore => {
                self.snapshot.config.media.ignored_apps =
                    parse_csv_list(&get_edit_text(self.h_media_ignore));
                self.persist_config(Some("Filter aplikasi media tersimpan."));
            }
            DashAction::SearchCity => {
                let query = get_edit_text(self.h_city_query);
                if query.trim().len() < 2 {
                    self.city_search =
                        CitySearchState::Error("Masukkan minimal 2 huruf nama kota.".to_string());
                    return;
                }
                self.city_search = CitySearchState::Loading;
                let hwnd_raw = self.hwnd.0 as isize;
                thread::spawn(move || {
                    let res = myquran::search_cities(&query);
                    let ptr = Box::into_raw(Box::new(res)) as isize;
                    unsafe {
                        let _ = PostMessageW(
                            HWND(hwnd_raw as *mut _),
                            WM_DASH_CITY_RESULTS,
                            WPARAM(0),
                            LPARAM(ptr),
                        );
                    }
                });
            }
            DashAction::SelectCity(idx) => {
                if let CitySearchState::Results(list) = &self.city_search {
                    if let Some(city) = list.get(idx).cloned() {
                        self.snapshot.config.prayer.city_id = city.id;
                        self.snapshot.config.prayer.city_name = city.lokasi.clone();
                        self.persist_config(Some(&format!("Kota diubah ke {}.", city.lokasi)));
                    }
                }
            }
            DashAction::TogglePrayerChime => {
                self.snapshot.config.prayer.chime_enabled =
                    !self.snapshot.config.prayer.chime_enabled;
                self.persist_config(None);
            }
            DashAction::TogglePrivacyHideBody => {
                self.snapshot.config.notifications.privacy_hide_body =
                    !self.snapshot.config.notifications.privacy_hide_body;
                self.persist_config(None);
            }
            DashAction::SetNotifDuration(secs) => {
                self.snapshot.config.notifications.display_seconds = secs;
                self.persist_config(None);
            }
            DashAction::SaveNotifIgnore => {
                self.snapshot.config.notifications.ignored_apps =
                    parse_csv_list(&get_edit_text(self.h_notif_ignore));
                self.persist_config(Some("Filter notifikasi tersimpan."));
            }
            DashAction::OpenPackagingFolder => {
                let mut dir = std::env::current_exe()
                    .ok()
                    .and_then(|p| p.parent().map(|d| d.to_path_buf()))
                    .unwrap_or_else(|| std::path::PathBuf::from("."));
                let cand = dir.join("..\\..\\packaging");
                if cand.exists() {
                    dir = cand;
                }
                open_path(self.hwnd, &dir);
            }
            DashAction::OpenConfigFile => {
                open_path(self.hwnd, &config_path());
            }
        }
    }

    fn paint(&mut self) {
        self.ensure_render_target();
        let Some(rt_raw) = self.rt.clone() else {
            return;
        };
        let rt: ID2D1RenderTarget = match rt_raw.cast() {
            Ok(r) => r,
            Err(_) => return,
        };

        self.hits.clear();
        self.hide_all_edits();

        let w = self.width_dip;
        let h = self.height_dip;
        let mut active_edits: Vec<(HWND, D2D_RECT_F)> = Vec::new();

        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&color(DASH_BG, 1.0)));
            let brush = match rt.CreateSolidColorBrush(&color(DASH_SIDEBAR, 1.0), None) {
                Ok(b) => b,
                Err(_) => {
                    let _ = rt.EndDraw(None, None);
                    return;
                }
            };

            // Sidebar background + right hairline divider.
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: SIDEBAR_W,
                    bottom: h,
                },
                &brush,
            );
            brush.SetColor(&color(DASH_BORDER, 1.0));
            rt.DrawLine(
                D2D_POINT_2F { x: SIDEBAR_W, y: 0.0 },
                D2D_POINT_2F { x: SIDEBAR_W, y: h },
                &brush,
                1.0,
                None,
            );

            self.draw_sidebar(&rt, &brush, h);

            // Content clip region.
            let content_rect = D2D_RECT_F {
                left: SIDEBAR_W + 1.0,
                top: 0.0,
                right: w,
                bottom: h,
            };
            rt.PushAxisAlignedClip(&content_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

            let content_x = SIDEBAR_W + 32.0;
            let content_w = (w - SIDEBAR_W - 64.0).max(360.0);
            let max_scroll = (self.content_height - h + 40.0).max(0.0);
            if self.scroll_y > max_scroll {
                self.scroll_y = max_scroll;
            }
            if self.scroll_y < 0.0 {
                self.scroll_y = 0.0;
            }
            let start_y = 26.0 - self.scroll_y;

            let end_y = match self.page {
                DashPage::DynamicIsland => self.draw_page_island(&rt, &brush, content_x, start_y, content_w),
                DashPage::MusicLyrics => {
                    self.draw_page_music(&rt, &brush, content_x, start_y, content_w, &mut active_edits)
                }
                DashPage::Prayer => {
                    self.draw_page_prayer(&rt, &brush, content_x, start_y, content_w, &mut active_edits)
                }
                DashPage::Notifications => {
                    self.draw_page_notifications(&rt, &brush, content_x, start_y, content_w, &mut active_edits)
                }
                DashPage::Guide => self.draw_page_guide(&rt, &brush, content_x, start_y, content_w),
            };
            self.content_height = (end_y - start_y) + 28.0;

            rt.PopAxisAlignedClip();

            // Subtle scroll indicator bar when content overflows.
            if self.content_height > h {
                let track_h = h - 24.0;
                let thumb_h = (track_h * (h / self.content_height)).max(36.0);
                let ratio = (self.scroll_y / (self.content_height - h).max(1.0)).clamp(0.0, 1.0);
                let thumb_y = 12.0 + (track_h - thumb_h) * ratio;
                brush.SetColor(&color(DASH_BORDER, 1.0));
                rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: w - 8.0,
                            top: thumb_y,
                            right: w - 4.0,
                            bottom: thumb_y + thumb_h,
                        },
                        radiusX: 2.0,
                        radiusY: 2.0,
                    },
                    &brush,
                );
            }

            // Keyboard focus ring on focused hit item.
            if let Some(fi) = self.focused_idx {
                if let Some(item) = self.hits.get(fi) {
                    brush.SetColor(&color(DASH_ACCENT_EMERALD, 1.0));
                    rt.DrawRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: inset(item.rect, -2.0, -2.0),
                            radiusX: 10.0,
                            radiusY: 10.0,
                        },
                        &brush,
                        2.0,
                        None,
                    );
                }
            }

            let res = rt.EndDraw(None, None);
            if res.is_err() {
                self.rt = None;
            }
        }

        for (edit, rect) in active_edits {
            self.position_edit(edit, rect);
        }
    }

    unsafe fn draw_sidebar(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, h: f32) {
        // Brand mark: obsidian rounded square with capsule cutout + emerald dot.
        let mark = D2D_RECT_F {
            left: 18.0,
            top: 22.0,
            right: 52.0,
            bottom: 56.0,
        };
        brush.SetColor(&color(DASH_INK, 1.0));
        rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: mark,
                radiusX: 9.0,
                radiusY: 9.0,
            },
            brush,
        );
        brush.SetColor(&color(DASH_INK_ON_DARK, 1.0));
        rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: mark.left + 6.0,
                    top: mark.top + 12.0,
                    right: mark.right - 6.0,
                    bottom: mark.bottom - 12.0,
                },
                radiusX: 5.0,
                radiusY: 5.0,
            },
            brush,
        );
        brush.SetColor(&color(DASH_PILL_EMERALD, 1.0));
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F {
                    x: mark.right - 11.0,
                    y: (mark.top + mark.bottom) * 0.5,
                },
                radiusX: 2.6,
                radiusY: 2.6,
            },
            brush,
        );

        self.draw_text(
            rt,
            "Lily-Land",
            &self.fmt_brand,
            D2D_RECT_F {
                left: 64.0,
                top: 22.0,
                right: SIDEBAR_W - 12.0,
                bottom: 42.0,
            },
            brush,
            DASH_INK,
        );
        self.draw_text(
            rt,
            "v0.1.0",
            &self.fmt_meta,
            D2D_RECT_F {
                left: 64.0,
                top: 40.0,
                right: SIDEBAR_W - 12.0,
                bottom: 56.0,
            },
            brush,
            DASH_INK_MUTED,
        );

        let mut y = 78.0;
        for page in DashPage::ALL {
            let item_rect = D2D_RECT_F {
                left: 14.0,
                top: y,
                right: SIDEBAR_W - 14.0,
                bottom: y + 38.0,
            };
            let active = self.page == page;
            let idx = self.hits.len();
            let hovered = self.hovered_idx == Some(idx);

            if active {
                brush.SetColor(&color(DASH_CARD, 1.0));
                rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: item_rect,
                        radiusX: 10.0,
                        radiusY: 10.0,
                    },
                    brush,
                );
                brush.SetColor(&color(DASH_BORDER, 1.0));
                rt.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: item_rect,
                        radiusX: 10.0,
                        radiusY: 10.0,
                    },
                    brush,
                    1.0,
                    None,
                );
            } else if hovered {
                brush.SetColor(&color(DASH_HOVER_TINT, 1.0));
                rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: item_rect,
                        radiusX: 10.0,
                        radiusY: 10.0,
                    },
                    brush,
                );
            }

            let icon_color = if active { DASH_INK } else { DASH_INK_SECONDARY };
            draw_nav_icon(rt, page, item_rect.left + 12.0, (item_rect.top + item_rect.bottom) * 0.5, brush, icon_color);

            self.draw_text(
                rt,
                page.label(),
                if active { &self.fmt_nav_active } else { &self.fmt_nav },
                D2D_RECT_F {
                    left: item_rect.left + 36.0,
                    top: item_rect.top,
                    right: item_rect.right - 8.0,
                    bottom: item_rect.bottom,
                },
                brush,
                if active { DASH_INK } else { DASH_INK_SECONDARY },
            );

            self.hits.push(HitItem {
                rect: item_rect,
                action: DashAction::SelectPage(page),
                is_sidebar: true,
            });
            y += 44.0;
        }

        // Bottom real status line + primary action button.
        let status_y = h - 76.0;
        let island_on = self.snapshot.config.island.enabled;
        brush.SetColor(&color(
            if island_on { DASH_ACCENT_EMERALD } else { DASH_CONTROL_BORDER },
            1.0,
        ));
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: 22.0, y: status_y + 9.0 },
                radiusX: 3.5,
                radiusY: 3.5,
            },
            brush,
        );
        self.draw_text(
            rt,
            if island_on { "Island aktif" } else { "Island nonaktif" },
            &self.fmt_meta,
            D2D_RECT_F {
                left: 32.0,
                top: status_y,
                right: SIDEBAR_W - 14.0,
                bottom: status_y + 18.0,
            },
            brush,
            DASH_INK_SECONDARY,
        );

        let btn_rect = D2D_RECT_F {
            left: 14.0,
            top: h - 52.0,
            right: SIDEBAR_W - 14.0,
            bottom: h - 14.0,
        };
        brush.SetColor(&color(DASH_INK, 1.0));
        rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: btn_rect,
                radiusX: 10.0,
                radiusY: 10.0,
            },
            brush,
        );
        self.draw_text(
            rt,
            if self.snapshot.island_expanded { "Tutup Island" } else { "Buka Island" },
            &self.fmt_btn_dark,
            btn_rect,
            brush,
            DASH_INK_ON_DARK,
        );
        self.hits.push(HitItem {
            rect: btn_rect,
            action: DashAction::ToggleIslandExpand,
            is_sidebar: true,
        });
    }

    unsafe fn draw_page_island(
        &mut self,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        x: f32,
        mut y: f32,
        w: f32,
    ) -> f32 {
        self.draw_heading(rt, brush, "Dynamic Island", x, y, w);
        y += 42.0;

        // 2-card Style Picker (Dynamic Pill vs Flush Notch).
        let gap = 12.0;
        let card_w = (w - gap) * 0.5;
        let card_h = 104.0;
        let styles = [
            (
                IslandStyle::DynamicPill,
                "Dynamic Pill",
                "Kapsul melayang di tengah atas",
            ),
            (
                IslandStyle::FlushNotch,
                "Flush Notch",
                "Menempel rata di tepi atas layar",
            ),
        ];
        for (i, (st, title, sub)) in styles.iter().enumerate() {
            let cx = x + i as f32 * (card_w + gap);
            let card_rect = D2D_RECT_F {
                left: cx,
                top: y,
                right: cx + card_w,
                bottom: y + card_h,
            };
            let selected = self.snapshot.config.island.style == *st;
            brush.SetColor(&color(DASH_CARD, 1.0));
            rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: card_rect,
                    radiusX: 12.0,
                    radiusY: 12.0,
                },
                brush,
            );
            brush.SetColor(&color(
                if selected { DASH_INK } else { DASH_BORDER },
                1.0,
            ));
            rt.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: card_rect,
                    radiusX: 12.0,
                    radiusY: 12.0,
                },
                brush,
                if selected { 1.6 } else { 1.0 },
                None,
            );

            // Schematic mini desktop preview inside card.
            let prev = D2D_RECT_F {
                left: cx + 10.0,
                top: y + 10.0,
                right: cx + card_w - 10.0,
                bottom: y + 54.0,
            };
            brush.SetColor(&color(DASH_SIDEBAR, 1.0));
            rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: prev,
                    radiusX: 7.0,
                    radiusY: 7.0,
                },
                brush,
            );
            // Tiny decorative window bar hints.
            brush.SetColor(&color(DASH_CONTROL_BORDER, 0.45));
            rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: prev.left + 10.0, y: prev.top + 10.0 }, radiusX: 2.0, radiusY: 2.0 }, brush);
            rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: prev.left + 17.0, y: prev.top + 10.0 }, radiusX: 2.0, radiusY: 2.0 }, brush);
            rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: prev.right - 26.0, top: prev.top + 8.5, right: prev.right - 9.0, bottom: prev.top + 11.5 },
                    radiusX: 1.5,
                    radiusY: 1.5,
                },
                brush,
            );

            let island_w = 88.0;
            let island_x = (prev.left + prev.right - island_w) * 0.5;
            if *st == IslandStyle::DynamicPill {
                let p = D2D_RECT_F {
                    left: island_x,
                    top: prev.top + 5.0,
                    right: island_x + island_w,
                    bottom: prev.top + 25.0,
                };
                brush.SetColor(&color(DASH_INK, 1.0));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: p, radiusX: 10.0, radiusY: 10.0 }, brush);
                brush.SetColor(&color(DASH_PILL_EMERALD, 1.0));
                rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: p.right - 10.0, y: (p.top + p.bottom) * 0.5 }, radiusX: 2.2, radiusY: 2.2 }, brush);
            } else {
                let p = D2D_RECT_F {
                    left: island_x,
                    top: prev.top,
                    right: island_x + island_w,
                    bottom: prev.top + 22.0,
                };
                brush.SetColor(&color(DASH_INK, 1.0));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: p, radiusX: 7.0, radiusY: 7.0 }, brush);
                // Flatten top corners so preview clearly reads as flush notch.
                rt.FillRectangle(&D2D_RECT_F { bottom: prev.top + 9.0, ..p }, brush);
                brush.SetColor(&color(DASH_PILL_EMERALD, 1.0));
                rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: p.right - 10.0, y: prev.top + 11.0 }, radiusX: 2.2, radiusY: 2.2 }, brush);
            }

            self.draw_text(
                rt,
                title,
                &self.fmt_row_title,
                D2D_RECT_F { left: cx + 14.0, top: y + 60.0, right: cx + card_w - 40.0, bottom: y + 80.0 },
                brush,
                DASH_INK,
            );
            self.draw_text(
                rt,
                sub,
                &self.fmt_row_sub,
                D2D_RECT_F { left: cx + 14.0, top: y + 78.0, right: cx + card_w - 40.0, bottom: y + 96.0 },
                brush,
                DASH_INK_SECONDARY,
            );
            if selected {
                let c_pt = D2D_POINT_2F { x: cx + card_w - 22.0, y: y + 78.0 };
                brush.SetColor(&color(DASH_INK, 1.0));
                rt.FillEllipse(&D2D1_ELLIPSE { point: c_pt, radiusX: 9.0, radiusY: 9.0 }, brush);
                brush.SetColor(&color(DASH_INK_ON_DARK, 1.0));
                rt.DrawLine(
                    D2D_POINT_2F { x: c_pt.x - 3.5, y: c_pt.y + 0.3 },
                    D2D_POINT_2F { x: c_pt.x - 1.0, y: c_pt.y + 3.0 },
                    brush,
                    1.6,
                    None,
                );
                rt.DrawLine(
                    D2D_POINT_2F { x: c_pt.x - 1.0, y: c_pt.y + 3.0 },
                    D2D_POINT_2F { x: c_pt.x + 3.8, y: c_pt.y - 2.6 },
                    brush,
                    1.6,
                    None,
                );
            }

            self.hits.push(HitItem {
                rect: card_rect,
                action: DashAction::SetStyle(*st),
                is_sidebar: false,
            });
        }
        y += card_h + 14.0;

        // Grouped toggle card (7 real instant-apply controls).
        let cfg = &self.snapshot.config;
        let rows = [
            ("Tampilkan Dynamic Island", "Aktifkan overlay kapsul di tepi atas layar utama", cfg.island.enabled, DashAction::ToggleIslandEnabled),
            ("Lirik Sinkron", "Baris lirik otomatis dari LRCLIB dengan cache lokal", cfg.media.lyrics_enabled, DashAction::ToggleLyricsEnabled),
            ("Tanggal di Jam Standby", "Tampilkan hari dan tanggal singkat di samping jam saat idle", cfg.island.show_date_in_standby, DashAction::ToggleStandbyDate),
            ("Sembunyi saat Fullscreen", "Otomatis hilang saat game atau video layar penuh", cfg.island.hide_in_fullscreen, DashAction::ToggleHideFullscreen),
            ("Pengingat Sholat saat Fullscreen", "Tetap tampil singkat ketika masuk waktu sholat", cfg.island.prayer_override_fullscreen, DashAction::TogglePrayerFullscreen),
            ("Notifikasi Windows di Island", "Tangkap banner dari WhatsApp, Discord, dan aplikasi lain", cfg.notifications.enabled, DashAction::ToggleNotificationsEnabled),
            ("Jalankan saat Windows Nyala", "Aktif otomatis di tray saat masuk Windows", cfg.general.auto_start, DashAction::ToggleAutoStart),
        ];
        let row_h = 48.0;
        let group_h = row_h * rows.len() as f32;
        self.draw_card_box(rt, brush, x, y, w, group_h);
        for (i, (title, sub, on, action)) in rows.into_iter().enumerate() {
            let ry = y + i as f32 * row_h;
            if i > 0 {
                brush.SetColor(&color(DASH_BORDER, 1.0));
                rt.DrawLine(D2D_POINT_2F { x: x + 16.0, y: ry }, D2D_POINT_2F { x: x + w - 16.0, y: ry }, brush, 1.0, None);
            }
            self.draw_toggle_row(rt, brush, x, ry, w, row_h, title, sub, on, action);
        }
        y += group_h + 12.0;

        // Bottom grouped segmented card.
        let bot_h = 100.0;
        self.draw_card_box(rt, brush, x, y, w, bot_h);
        let hover_opts = [(150u64, "150ms"), (200, "200ms"), (350, "350ms"), (0, "Off")];
        let active_hover = hover_opts
            .iter()
            .position(|(v, _)| *v == self.snapshot.config.island.hover_delay_ms)
            .unwrap_or(1);
        let hover_actions: Vec<(&str, DashAction)> = hover_opts
            .iter()
            .map(|(v, lbl)| (*lbl, DashAction::SetHoverDelay(*v)))
            .collect();
        self.draw_segmented_row(
            rt,
            brush,
            x,
            y,
            w,
            50.0,
            "Jeda Hover Anti-Salah Klik",
            "Tunda preview agar tidak menutupi tab browser",
            &hover_actions,
            active_hover,
        );
        brush.SetColor(&color(DASH_BORDER, 1.0));
        rt.DrawLine(D2D_POINT_2F { x: x + 16.0, y: y + 50.0 }, D2D_POINT_2F { x: x + w - 16.0, y: y + 50.0 }, brush, 1.0, None);

        let cd_opts = [(5u32, "5m"), (10, "10m"), (15, "15m"), (30, "30m")];
        let active_cd = cd_opts
            .iter()
            .position(|(v, _)| *v == self.snapshot.config.prayer.countdown_minutes)
            .unwrap_or(2);
        let cd_actions: Vec<(&str, DashAction)> = cd_opts
            .iter()
            .map(|(v, lbl)| (*lbl, DashAction::SetCountdown(*v)))
            .collect();
        self.draw_segmented_row(
            rt,
            brush,
            x,
            y + 50.0,
            w,
            50.0,
            "Countdown Sholat",
            "Hitung mundur di samping pill sebelum waktu sholat",
            &cd_actions,
            active_cd,
        );
        y += bot_h + 12.0;

        y = self.draw_status_note(rt, brush, x, y, w);
        y
    }

    unsafe fn draw_page_music(
        &mut self,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        x: f32,
        mut y: f32,
        w: f32,
        edits: &mut Vec<(HWND, D2D_RECT_F)>,
    ) -> f32 {
        self.draw_heading(rt, brush, "Musik & Lirik", x, y, w);
        y += 42.0;

        // Live SMTC status card.
        self.draw_card_box(rt, brush, x, y, w, 74.0);
        if let Some(m) = &self.snapshot.media {
            let status_txt = match m.status {
                PlaybackStatus::Playing => "Sedang diputar",
                PlaybackStatus::Paused => "Dijeda",
                PlaybackStatus::Stopped => "Berhenti",
            };
            self.draw_text(
                rt,
                &format!("{} ({status_txt})", m.title),
                &self.fmt_row_title,
                D2D_RECT_F { left: x + 16.0, top: y + 14.0, right: x + w - 16.0, bottom: y + 36.0 },
                brush,
                DASH_INK,
            );
            let sub = if m.artist.trim().is_empty() {
                m.app_id.clone()
            } else {
                format!("{}  ·  {}", m.artist, m.app_id)
            };
            self.draw_text(
                rt,
                &sub,
                &self.fmt_row_sub,
                D2D_RECT_F { left: x + 16.0, top: y + 38.0, right: x + w - 16.0, bottom: y + 58.0 },
                brush,
                DASH_INK_SECONDARY,
            );
        } else {
            self.draw_text(
                rt,
                "Tidak ada media yang diputar",
                &self.fmt_row_title,
                D2D_RECT_F { left: x + 16.0, top: y + 14.0, right: x + w - 16.0, bottom: y + 36.0 },
                brush,
                DASH_INK,
            );
            self.draw_text(
                rt,
                "Putar lagu di Spotify, Apple Music, atau browser agar terdeteksi otomatis via SMTC.",
                &self.fmt_row_sub,
                D2D_RECT_F { left: x + 16.0, top: y + 38.0, right: x + w - 16.0, bottom: y + 58.0 },
                brush,
                DASH_INK_SECONDARY,
            );
        }
        y += 88.0;

        let cfg = &self.snapshot.config.media;
        let rows = [
            ("Aktifkan Modul Musik", "Tampilkan kontrol dan status media di Dynamic Island", cfg.enabled, DashAction::ToggleMediaEnabled),
            ("Lirik Sinkron (LRCLIB)", "Ambil lirik LRC otomatis tanpa API key, disimpan di cache lokal", cfg.lyrics_enabled, DashAction::ToggleLyricsEnabled),
            ("Lewati Media Tanpa Judul", "Abaikan sesi audio browser tanpa metadata lagu yang jelas", cfg.skip_short_or_untitled, DashAction::ToggleSkipUntitled),
        ];
        let row_h = 54.0;
        let group_h = row_h * rows.len() as f32;
        self.draw_card_box(rt, brush, x, y, w, group_h);
        for (i, (title, sub, on, action)) in rows.into_iter().enumerate() {
            let ry = y + i as f32 * row_h;
            if i > 0 {
                brush.SetColor(&color(DASH_BORDER, 1.0));
                rt.DrawLine(D2D_POINT_2F { x: x + 16.0, y: ry }, D2D_POINT_2F { x: x + w - 16.0, y: ry }, brush, 1.0, None);
            }
            self.draw_toggle_row(rt, brush, x, ry, w, row_h, title, sub, on, action);
        }
        y += group_h + 14.0;

        // Ignored media apps card with native EDIT control.
        let card_h = 98.0;
        self.draw_card_box(rt, brush, x, y, w, card_h);
        self.draw_text(
            rt,
            "Filter Aplikasi Media yang Diabaikan",
            &self.fmt_row_title,
            D2D_RECT_F { left: x + 16.0, top: y + 12.0, right: x + w - 16.0, bottom: y + 32.0 },
            brush,
            DASH_INK,
        );
        self.draw_text(
            rt,
            "Pisahkan dengan koma, contoh: chrome.exe, msedge.exe",
            &self.fmt_row_sub,
            D2D_RECT_F { left: x + 16.0, top: y + 32.0, right: x + w - 16.0, bottom: y + 50.0 },
            brush,
            DASH_INK_SECONDARY,
        );
        let edit_box = D2D_RECT_F { left: x + 16.0, top: y + 56.0, right: x + w - 134.0, bottom: y + 84.0 };
        self.draw_input_frame(rt, brush, edit_box);
        edits.push((self.h_media_ignore, inset(edit_box, 8.0, 5.0)));

        let save_btn = D2D_RECT_F { left: x + w - 122.0, top: y + 56.0, right: x + w - 16.0, bottom: y + 84.0 };
        self.draw_button_pill(rt, brush, save_btn, "Simpan Filter", true, DashAction::SaveMediaIgnore);
        y += card_h + 12.0;

        y = self.draw_status_note(rt, brush, x, y, w);
        y
    }

    unsafe fn draw_page_prayer(
        &mut self,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        x: f32,
        mut y: f32,
        w: f32,
        edits: &mut Vec<(HWND, D2D_RECT_F)>,
    ) -> f32 {
        self.draw_heading(rt, brush, "Jadwal Sholat", x, y, w);
        y += 42.0;

        // Active city + 5-prayer table card.
        let now_dt = Local::now().naive_local();
        let table_h = 204.0;
        self.draw_card_box(rt, brush, x, y, w, table_h);
        self.draw_text(
            rt,
            &format!("{} (ID {})", self.snapshot.config.prayer.city_name, self.snapshot.config.prayer.city_id),
            &self.fmt_row_title,
            D2D_RECT_F { left: x + 16.0, top: y + 12.0, right: x + w - 130.0, bottom: y + 34.0 },
            brush,
            DASH_INK,
        );
        match &self.snapshot.prayer {
            PrayerLoadState::Loading => {
                self.draw_text(rt, "Memuat...", &self.fmt_meta_right, D2D_RECT_F { left: x + w - 120.0, top: y + 12.0, right: x + w - 16.0, bottom: y + 34.0 }, brush, DASH_INK_MUTED);
                self.draw_text(rt, "Sedang mengambil jadwal sholat bulanan.", &self.fmt_row_sub, D2D_RECT_F { left: x + 16.0, top: y + 60.0, right: x + w - 16.0, bottom: y + 84.0 }, brush, DASH_INK_SECONDARY);
            }
            PrayerLoadState::Error(err) => {
                self.draw_text(rt, "Gagal", &self.fmt_meta_right, D2D_RECT_F { left: x + w - 120.0, top: y + 12.0, right: x + w - 16.0, bottom: y + 34.0 }, brush, DASH_ERROR_TEXT);
                self.draw_text(rt, err, &self.fmt_row_sub_wrap, D2D_RECT_F { left: x + 16.0, top: y + 60.0, right: x + w - 16.0, bottom: y + 120.0 }, brush, DASH_ERROR_TEXT);
            }
            PrayerLoadState::Ready { today, tomorrow, source, .. } => {
                let status = next_prayer_status(today, tomorrow, now_dt, self.snapshot.config.prayer.countdown_minutes);
                self.draw_text(
                    rt,
                    source.label(),
                    &self.fmt_meta_right,
                    D2D_RECT_F { left: x + w - 130.0, top: y + 12.0, right: x + w - 16.0, bottom: y + 34.0 },
                    brush,
                    DASH_INK_MUTED,
                );
                let mut ry = y + 40.0;
                for (name, time) in today.times {
                    let is_next = status.next_name == name;
                    if is_next {
                        brush.SetColor(&color(DASH_SIDEBAR, 1.0));
                        rt.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F { left: x + 12.0, top: ry, right: x + w - 12.0, bottom: ry + 28.0 },
                                radiusX: 7.0,
                                radiusY: 7.0,
                            },
                            brush,
                        );
                    }
                    let label = if is_next {
                        format!("{}  (berikutnya)", name.label())
                    } else {
                        name.label().to_string()
                    };
                    self.draw_text(
                        rt,
                        &label,
                        if is_next { &self.fmt_nav_active } else { &self.fmt_row_sub },
                        D2D_RECT_F { left: x + 20.0, top: ry, right: x + w - 90.0, bottom: ry + 28.0 },
                        brush,
                        if is_next { DASH_ACCENT_EMERALD } else { DASH_INK },
                    );
                    self.draw_tabular_text(
                        rt,
                        &time.format("%H:%M").to_string(),
                        &self.fmt_meta_right,
                        D2D_RECT_F { left: x + w - 90.0, top: ry, right: x + w - 20.0, bottom: ry + 28.0 },
                        brush,
                        if is_next { DASH_ACCENT_EMERALD } else { DASH_INK_SECONDARY },
                    );
                    ry += 31.0;
                }
            }
        }
        y += table_h + 14.0;

        // City search card.
        let extra_h = match &self.city_search {
            CitySearchState::Idle => 0.0,
            CitySearchState::Loading | CitySearchState::Error(_) => 34.0,
            CitySearchState::Results(items) => (items.len().min(4).max(1) as f32) * 32.0 + 6.0,
        };
        let search_h = 88.0 + extra_h;
        self.draw_card_box(rt, brush, x, y, w, search_h);
        self.draw_text(
            rt,
            "Cari Kota (MyQuran API)",
            &self.fmt_row_title,
            D2D_RECT_F { left: x + 16.0, top: y + 12.0, right: x + w - 16.0, bottom: y + 32.0 },
            brush,
            DASH_INK,
        );
        let q_box = D2D_RECT_F { left: x + 16.0, top: y + 40.0, right: x + w - 122.0, bottom: y + 68.0 };
        self.draw_input_frame(rt, brush, q_box);
        edits.push((self.h_city_query, inset(q_box, 8.0, 5.0)));

        let search_btn = D2D_RECT_F { left: x + w - 110.0, top: y + 40.0, right: x + w - 16.0, bottom: y + 68.0 };
        self.draw_button_pill(rt, brush, search_btn, "Cari Kota", true, DashAction::SearchCity);

        let ry_base = y + 78.0;
        match self.city_search.clone() {
            CitySearchState::Idle => {}
            CitySearchState::Loading => {
                self.draw_text(rt, "Mencari daftar kota di MyQuran...", &self.fmt_row_sub, D2D_RECT_F { left: x + 16.0, top: ry_base, right: x + w - 16.0, bottom: ry_base + 24.0 }, brush, DASH_INK_SECONDARY);
            }
            CitySearchState::Error(err) => {
                self.draw_text(rt, &err, &self.fmt_row_sub, D2D_RECT_F { left: x + 16.0, top: ry_base, right: x + w - 16.0, bottom: ry_base + 24.0 }, brush, DASH_ERROR_TEXT);
            }
            CitySearchState::Results(items) => {
                if items.is_empty() {
                    self.draw_text(rt, "Tidak ada kota yang cocok.", &self.fmt_row_sub, D2D_RECT_F { left: x + 16.0, top: ry_base, right: x + w - 16.0, bottom: ry_base + 24.0 }, brush, DASH_INK_SECONDARY);
                } else {
                    for (i, city) in items.iter().take(4).enumerate() {
                        let rr = D2D_RECT_F { left: x + 16.0, top: ry_base + i as f32 * 32.0, right: x + w - 16.0, bottom: ry_base + i as f32 * 32.0 + 28.0 };
                        let active = city.id == self.snapshot.config.prayer.city_id;
                        brush.SetColor(&color(if active { DASH_SIDEBAR } else { DASH_BG }, 1.0));
                        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rr, radiusX: 7.0, radiusY: 7.0 }, brush);
                        self.draw_text(rt, &format!("{} ({})", city.lokasi, city.id), &self.fmt_row_sub, inset(rr, 10.0, 0.0), brush, DASH_INK);
                        self.hits.push(HitItem { rect: rr, action: DashAction::SelectCity(i), is_sidebar: false });
                    }
                }
            }
        }
        y += search_h + 14.0;

        // Prayer options card.
        let opts_h = 160.0;
        self.draw_card_box(rt, brush, x, y, w, opts_h);
        let cd_opts = [(5u32, "5m"), (10, "10m"), (15, "15m"), (30, "30m")];
        let active_cd = cd_opts.iter().position(|(v, _)| *v == self.snapshot.config.prayer.countdown_minutes).unwrap_or(2);
        let cd_actions: Vec<(&str, DashAction)> = cd_opts.iter().map(|(v, lbl)| (*lbl, DashAction::SetCountdown(*v))).collect();
        self.draw_segmented_row(rt, brush, x, y, w, 54.0, "Countdown Sebelum Sholat", "Durasi hitung mundur di pill", &cd_actions, active_cd);
        brush.SetColor(&color(DASH_BORDER, 1.0));
        rt.DrawLine(D2D_POINT_2F { x: x + 16.0, y: y + 54.0 }, D2D_POINT_2F { x: x + w - 16.0, y: y + 54.0 }, brush, 1.0, None);
        self.draw_toggle_row(rt, brush, x, y + 54.0, w, 53.0, "Bunyi Notif Lembut", "Chime bawaan Windows saat masuk waktu sholat", self.snapshot.config.prayer.chime_enabled, DashAction::TogglePrayerChime);
        brush.SetColor(&color(DASH_BORDER, 1.0));
        rt.DrawLine(D2D_POINT_2F { x: x + 16.0, y: y + 107.0 }, D2D_POINT_2F { x: x + w - 16.0, y: y + 107.0 }, brush, 1.0, None);
        self.draw_toggle_row(rt, brush, x, y + 107.0, w, 53.0, "Tampil saat Fullscreen", "Override sembunyi fullscreen khusus pengingat sholat", self.snapshot.config.island.prayer_override_fullscreen, DashAction::TogglePrayerFullscreen);
        y += opts_h + 12.0;

        y = self.draw_status_note(rt, brush, x, y, w);
        y
    }

    unsafe fn draw_page_notifications(
        &mut self,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        x: f32,
        mut y: f32,
        w: f32,
        edits: &mut Vec<(HWND, D2D_RECT_F)>,
    ) -> f32 {
        self.draw_heading(rt, brush, "Notifikasi", x, y, w);
        y += 42.0;

        // Access status card.
        let allowed = self.snapshot.notification_access == NotificationAccessState::Allowed;
        let status_h = if allowed { 66.0 } else { 88.0 };
        brush.SetColor(&color(if allowed { DASH_CARD } else { DASH_WARN_BG }, 1.0));
        rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + status_h },
                radiusX: 12.0,
                radiusY: 12.0,
            },
            brush,
        );
        brush.SetColor(&color(if allowed { DASH_BORDER } else { DASH_WARN_TEXT }, 0.6));
        rt.DrawRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + status_h },
                radiusX: 12.0,
                radiusY: 12.0,
            },
            brush,
            1.0,
            None,
        );
        if allowed {
            self.draw_text(rt, "Izin Notifikasi Windows Aktif", &self.fmt_row_title, D2D_RECT_F { left: x + 16.0, top: y + 12.0, right: x + w - 16.0, bottom: y + 34.0 }, brush, DASH_ACCENT_EMERALD);
            self.draw_text(rt, "UserNotificationListener terhubung dan siap menangkap notifikasi aplikasi.", &self.fmt_row_sub, D2D_RECT_F { left: x + 16.0, top: y + 34.0, right: x + w - 16.0, bottom: y + 54.0 }, brush, DASH_INK_SECONDARY);
        } else {
            self.draw_text(rt, "Sparse Package Belum Terdaftar", &self.fmt_row_title, D2D_RECT_F { left: x + 16.0, top: y + 12.0, right: x + w - 160.0, bottom: y + 34.0 }, brush, DASH_WARN_TEXT);
            self.draw_text(
                rt,
                "Jalankan packaging/register-sparse-package.ps1 lalu buka ulang Lily-Land agar notifikasi aplikasi bisa tampil.",
                &self.fmt_row_sub_wrap,
                D2D_RECT_F { left: x + 16.0, top: y + 36.0, right: x + w - 156.0, bottom: y + 78.0 },
                brush,
                DASH_WARN_TEXT,
            );
            let pkg_btn = D2D_RECT_F { left: x + w - 144.0, top: y + 28.0, right: x + w - 16.0, bottom: y + 58.0 };
            self.draw_button_pill(rt, brush, pkg_btn, "Buka Folder Paket", false, DashAction::OpenPackagingFolder);
        }
        y += status_h + 14.0;

        // Toggles + duration.
        let card_h = 160.0;
        self.draw_card_box(rt, brush, x, y, w, card_h);
        self.draw_toggle_row(rt, brush, x, y, w, 53.0, "Aktifkan Notifikasi Windows", "Tampilkan banner singkat di Dynamic Island saat ada pesan baru", self.snapshot.config.notifications.enabled, DashAction::ToggleNotificationsEnabled);
        brush.SetColor(&color(DASH_BORDER, 1.0));
        rt.DrawLine(D2D_POINT_2F { x: x + 16.0, y: y + 53.0 }, D2D_POINT_2F { x: x + w - 16.0, y: y + 53.0 }, brush, 1.0, None);
        self.draw_toggle_row(rt, brush, x, y + 53.0, w, 53.0, "Mode Privasi", "Sembunyikan isi pesan sampai notifikasi dibuka", self.snapshot.config.notifications.privacy_hide_body, DashAction::TogglePrivacyHideBody);
        brush.SetColor(&color(DASH_BORDER, 1.0));
        rt.DrawLine(D2D_POINT_2F { x: x + 16.0, y: y + 106.0 }, D2D_POINT_2F { x: x + w - 16.0, y: y + 106.0 }, brush, 1.0, None);

        let dur_opts = [(3u64, "3d"), (5, "5d"), (8, "8d"), (10, "10d")];
        let active_dur = dur_opts.iter().position(|(v, _)| *v == self.snapshot.config.notifications.display_seconds).unwrap_or(1);
        let dur_actions: Vec<(&str, DashAction)> = dur_opts.iter().map(|(v, lbl)| (*lbl, DashAction::SetNotifDuration(*v))).collect();
        self.draw_segmented_row(rt, brush, x, y + 106.0, w, 54.0, "Durasi Banner", "Lama tampilan sebelum kembali ke musik atau standby", &dur_actions, active_dur);
        y += card_h + 14.0;

        // Ignored notification apps card.
        let ign_h = 98.0;
        self.draw_card_box(rt, brush, x, y, w, ign_h);
        self.draw_text(rt, "Filter Aplikasi Notifikasi yang Diabaikan", &self.fmt_row_title, D2D_RECT_F { left: x + 16.0, top: y + 12.0, right: x + w - 16.0, bottom: y + 32.0 }, brush, DASH_INK);
        self.draw_text(rt, "Pisahkan dengan koma, contoh: Microsoft.Windows.Photos", &self.fmt_row_sub, D2D_RECT_F { left: x + 16.0, top: y + 32.0, right: x + w - 16.0, bottom: y + 50.0 }, brush, DASH_INK_SECONDARY);
        let edit_box = D2D_RECT_F { left: x + 16.0, top: y + 56.0, right: x + w - 134.0, bottom: y + 84.0 };
        self.draw_input_frame(rt, brush, edit_box);
        edits.push((self.h_notif_ignore, inset(edit_box, 8.0, 5.0)));

        let save_btn = D2D_RECT_F { left: x + w - 122.0, top: y + 56.0, right: x + w - 16.0, bottom: y + 84.0 };
        self.draw_button_pill(rt, brush, save_btn, "Simpan Filter", true, DashAction::SaveNotifIgnore);
        y += ign_h + 12.0;

        y = self.draw_status_note(rt, brush, x, y, w);
        y
    }

    unsafe fn draw_page_guide(
        &mut self,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        x: f32,
        mut y: f32,
        w: f32,
    ) -> f32 {
        self.draw_heading(rt, brush, "Panduan", x, y, w);
        y += 42.0;

        let items = [
            ("Pintasan Keyboard", "Tekan Win+Alt+I untuk memperluas atau menutup Dynamic Island. Saat terbuka, gunakan Tab untuk berpindah tombol, Enter atau Space untuk memilih, dan Esc untuk menutup."),
            ("Anti-Salah Klik Tab Browser", "Area di luar bentuk pill selalu tembus klik langsung ke tab browser di bawahnya. Hover singkat menampilkan preview setelah jeda yang kamu pilih (atau nonaktifkan dengan Off)."),
            ("Meredam Banner Ganda Windows", "Setelah Sparse Package aktif, buka Windows Settings > System > Notifications, lalu matikan Show notification banners hanya untuk aplikasi yang ingin tampil di Lily-Land."),
        ];
        for (title, body) in items {
            let ch = 88.0;
            self.draw_card_box(rt, brush, x, y, w, ch);
            self.draw_text(rt, title, &self.fmt_row_title, D2D_RECT_F { left: x + 16.0, top: y + 12.0, right: x + w - 16.0, bottom: y + 34.0 }, brush, DASH_INK);
            self.draw_text(rt, body, &self.fmt_row_sub_wrap, D2D_RECT_F { left: x + 16.0, top: y + 36.0, right: x + w - 16.0, bottom: y + ch - 10.0 }, brush, DASH_INK_SECONDARY);
            y += ch + 12.0;
        }

        let cfg_card_h = 66.0;
        self.draw_card_box(rt, brush, x, y, w, cfg_card_h);
        self.draw_text(rt, "Konfigurasi Lanjutan (TOML)", &self.fmt_row_title, D2D_RECT_F { left: x + 16.0, top: y + 12.0, right: x + w - 160.0, bottom: y + 34.0 }, brush, DASH_INK);
        self.draw_text(rt, "Perubahan pada config.toml akan dimuat ulang otomatis.", &self.fmt_row_sub, D2D_RECT_F { left: x + 16.0, top: y + 34.0, right: x + w - 160.0, bottom: y + 54.0 }, brush, DASH_INK_SECONDARY);
        let open_btn = D2D_RECT_F { left: x + w - 148.0, top: y + 19.0, right: x + w - 16.0, bottom: y + 47.0 };
        self.draw_button_pill(rt, brush, open_btn, "Buka config.toml", false, DashAction::OpenConfigFile);
        y += cfg_card_h + 12.0;
        y
    }

    unsafe fn draw_heading(&self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, text: &str, x: f32, y: f32, w: f32) {
        self.draw_text(
            rt,
            text,
            &self.fmt_title,
            D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + 34.0 },
            brush,
            DASH_INK,
        );
    }

    unsafe fn draw_card_box(&self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, x: f32, y: f32, w: f32, h: f32) {
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h },
            radiusX: 12.0,
            radiusY: 12.0,
        };
        brush.SetColor(&color(DASH_CARD, 1.0));
        rt.FillRoundedRectangle(&rr, brush);
        brush.SetColor(&color(DASH_BORDER, 1.0));
        rt.DrawRoundedRectangle(&rr, brush, 1.0, None);
    }

    unsafe fn draw_input_frame(&self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, r: D2D_RECT_F) {
        let rr = D2D1_ROUNDED_RECT { rect: r, radiusX: 8.0, radiusY: 8.0 };
        brush.SetColor(&color(DASH_CARD, 1.0));
        rt.FillRoundedRectangle(&rr, brush);
        brush.SetColor(&color(DASH_CONTROL_BORDER, 1.0));
        rt.DrawRoundedRectangle(&rr, brush, 1.0, None);
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_toggle_row(
        &mut self,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        title: &str,
        sub: &str,
        on: bool,
        action: DashAction,
    ) {
        self.draw_text(
            rt,
            title,
            &self.fmt_row_title,
            D2D_RECT_F { left: x + 16.0, top: y + 8.0, right: x + w - 72.0, bottom: y + 29.0 },
            brush,
            DASH_INK,
        );
        self.draw_text(
            rt,
            sub,
            &self.fmt_row_sub,
            D2D_RECT_F { left: x + 16.0, top: y + 27.0, right: x + w - 72.0, bottom: y + h - 8.0 },
            brush,
            DASH_INK_SECONDARY,
        );

        let tw = 40.0;
        let th = 22.0;
        let tx = x + w - 16.0 - tw;
        let ty = y + (h - th) * 0.5;
        let track = D2D_RECT_F { left: tx, top: ty, right: tx + tw, bottom: ty + th };
        let rr = D2D1_ROUNDED_RECT { rect: track, radiusX: 11.0, radiusY: 11.0 };

        if on {
            brush.SetColor(&color(DASH_INK, 1.0));
            rt.FillRoundedRectangle(&rr, brush);
            brush.SetColor(&color(DASH_CARD, 1.0));
            rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: tx + tw - 11.0, y: ty + 11.0 }, radiusX: 8.0, radiusY: 8.0 }, brush);
        } else {
            brush.SetColor(&color(DASH_CARD, 1.0));
            rt.FillRoundedRectangle(&rr, brush);
            brush.SetColor(&color(DASH_CONTROL_BORDER, 1.0));
            rt.DrawRoundedRectangle(&rr, brush, 1.5, None);
            brush.SetColor(&color(DASH_INK_SECONDARY, 1.0));
            rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: tx + 11.0, y: ty + 11.0 }, radiusX: 6.5, radiusY: 6.5 }, brush);
        }

        self.hits.push(HitItem {
            rect: D2D_RECT_F { left: tx - 8.0, top: y + 4.0, right: x + w - 8.0, bottom: y + h - 4.0 },
            action,
            is_sidebar: false,
        });
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_segmented_row(
        &mut self,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        title: &str,
        sub: &str,
        options: &[(&str, DashAction)],
        active_idx: usize,
    ) {
        let seg_w = 220.0;
        let seg_h = 30.0;
        let sx = x + w - 16.0 - seg_w;
        let sy = y + (h - seg_h) * 0.5;
        self.draw_text(
            rt,
            title,
            &self.fmt_row_title,
            D2D_RECT_F { left: x + 16.0, top: y + 8.0, right: sx - 12.0, bottom: y + 29.0 },
            brush,
            DASH_INK,
        );
        self.draw_text(
            rt,
            sub,
            &self.fmt_row_sub,
            D2D_RECT_F { left: x + 16.0, top: y + 28.0, right: sx - 12.0, bottom: y + h - 8.0 },
            brush,
            DASH_INK_SECONDARY,
        );

        let track = D2D_RECT_F { left: sx, top: sy, right: sx + seg_w, bottom: sy + seg_h };
        brush.SetColor(&color(DASH_SIDEBAR, 1.0));
        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: track, radiusX: 8.0, radiusY: 8.0 }, brush);

        let n = options.len().max(1) as f32;
        let cell_w = (seg_w - 6.0) / n;
        for (i, (lbl, act)) in options.iter().enumerate() {
            let r = D2D_RECT_F {
                left: sx + 3.0 + i as f32 * cell_w,
                top: sy + 3.0,
                right: sx + 3.0 + (i + 1) as f32 * cell_w,
                bottom: sy + seg_h - 3.0,
            };
            let is_act = i == active_idx;
            if is_act {
                brush.SetColor(&color(DASH_CARD, 1.0));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: 6.0, radiusY: 6.0 }, brush);
                brush.SetColor(&color(DASH_BORDER, 1.0));
                rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: 6.0, radiusY: 6.0 }, brush, 1.0, None);
            }
            self.draw_text(
                rt,
                lbl,
                &self.fmt_small_center,
                r,
                brush,
                if is_act { DASH_INK } else { DASH_INK_SECONDARY },
            );
            self.hits.push(HitItem { rect: r, action: act.clone(), is_sidebar: false });
        }
    }

    unsafe fn draw_button_pill(
        &mut self,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        rect: D2D_RECT_F,
        label: &str,
        primary: bool,
        action: DashAction,
    ) {
        let rr = D2D1_ROUNDED_RECT { rect, radiusX: 8.0, radiusY: 8.0 };
        brush.SetColor(&color(if primary { DASH_INK } else { DASH_CARD }, 1.0));
        rt.FillRoundedRectangle(&rr, brush);
        if !primary {
            brush.SetColor(&color(DASH_CONTROL_BORDER, 1.0));
            rt.DrawRoundedRectangle(&rr, brush, 1.0, None);
        }
        self.draw_text(
            rt,
            label,
            &self.fmt_btn_center,
            rect,
            brush,
            if primary { DASH_INK_ON_DARK } else { DASH_INK },
        );
        self.hits.push(HitItem { rect, action, is_sidebar: false });
    }

    unsafe fn draw_status_note(&self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, x: f32, y: f32, w: f32) -> f32 {
        if let Some((msg, is_err)) = &self.status_note {
            self.draw_text(
                rt,
                msg,
                &self.fmt_meta,
                D2D_RECT_F { left: x + 4.0, top: y, right: x + w, bottom: y + 22.0 },
                brush,
                if *is_err { DASH_ERROR_TEXT } else { DASH_ACCENT_EMERALD },
            );
            return y + 24.0;
        }
        y
    }

    unsafe fn draw_text(
        &self,
        rt: &ID2D1RenderTarget,
        text: &str,
        fmt: &IDWriteTextFormat,
        rect: D2D_RECT_F,
        brush: &ID2D1SolidColorBrush,
        hex: u32,
    ) {
        let w: Vec<u16> = text.encode_utf16().collect();
        brush.SetColor(&color(hex, 1.0));
        rt.DrawText(&w, fmt, &rect, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, Default::default());
    }

    unsafe fn draw_tabular_text(
        &self,
        rt: &ID2D1RenderTarget,
        text: &str,
        fmt: &IDWriteTextFormat,
        rect: D2D_RECT_F,
        brush: &ID2D1SolidColorBrush,
        hex: u32,
    ) {
        let w: Vec<u16> = text.encode_utf16().collect();
        if let Ok(layout) = self.dwrite_factory.CreateTextLayout(&w, fmt, (rect.right - rect.left).max(1.0), (rect.bottom - rect.top).max(1.0)) {
            if let Ok(typo) = self.dwrite_factory.CreateTypography() {
                let _ = typo.AddFontFeature(DWRITE_FONT_FEATURE {
                    nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
                    parameter: 1,
                });
                let _ = layout.SetTypography(&typo, DWRITE_TEXT_RANGE { startPosition: 0, length: w.len() as u32 });
            }
            brush.SetColor(&color(hex, 1.0));
            rt.DrawTextLayout(D2D_POINT_2F { x: rect.left, y: rect.top }, &layout, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        } else {
            self.draw_text(rt, text, fmt, rect, brush, hex);
        }
    }
}

unsafe fn draw_nav_icon(
    rt: &ID2D1RenderTarget,
    page: DashPage,
    x: f32,
    cy: f32,
    brush: &ID2D1SolidColorBrush,
    hex: u32,
) {
    brush.SetColor(&color(hex, 1.0));
    match page {
        DashPage::DynamicIsland => {
            rt.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: x, top: cy - 4.5, right: x + 15.0, bottom: cy + 4.5 },
                    radiusX: 4.5,
                    radiusY: 4.5,
                },
                brush,
                1.5,
                None,
            );
            rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: x + 4.5, y: cy }, radiusX: 1.4, radiusY: 1.4 }, brush);
        }
        DashPage::MusicLyrics => {
            rt.DrawLine(D2D_POINT_2F { x: x + 5.0, y: cy + 3.0 }, D2D_POINT_2F { x: x + 5.0, y: cy - 5.5 }, brush, 1.5, None);
            rt.DrawLine(D2D_POINT_2F { x: x + 5.0, y: cy - 5.5 }, D2D_POINT_2F { x: x + 13.0, y: cy - 3.5 }, brush, 1.5, None);
            rt.DrawLine(D2D_POINT_2F { x: x + 13.0, y: cy - 3.5 }, D2D_POINT_2F { x: x + 13.0, y: cy + 4.0 }, brush, 1.5, None);
            rt.DrawEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: x + 3.2, y: cy + 3.8 }, radiusX: 2.0, radiusY: 1.8 }, brush, 1.4, None);
            rt.DrawEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: x + 11.2, y: cy + 4.8 }, radiusX: 2.0, radiusY: 1.8 }, brush, 1.4, None);
        }
        DashPage::Prayer => {
            rt.DrawEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: x + 7.5, y: cy }, radiusX: 6.5, radiusY: 6.5 }, brush, 1.4, None);
            rt.DrawLine(D2D_POINT_2F { x: x + 7.5, y: cy }, D2D_POINT_2F { x: x + 7.5, y: cy - 3.8 }, brush, 1.4, None);
            rt.DrawLine(D2D_POINT_2F { x: x + 7.5, y: cy }, D2D_POINT_2F { x: x + 10.6, y: cy + 1.5 }, brush, 1.4, None);
        }
        DashPage::Notifications => {
            rt.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: x + 2.5, top: cy - 5.5, right: x + 12.5, bottom: cy + 3.5 },
                    radiusX: 4.5,
                    radiusY: 4.5,
                },
                brush,
                1.4,
                None,
            );
            rt.DrawLine(D2D_POINT_2F { x: x + 1.0, y: cy + 3.5 }, D2D_POINT_2F { x: x + 14.0, y: cy + 3.5 }, brush, 1.4, None);
            rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: x + 7.5, y: cy + 5.8 }, radiusX: 1.5, radiusY: 1.5 }, brush);
        }
        DashPage::Guide => {
            rt.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: x + 2.0, top: cy - 6.5, right: x + 13.0, bottom: cy + 6.5 },
                    radiusX: 2.0,
                    radiusY: 2.0,
                },
                brush,
                1.4,
                None,
            );
            rt.DrawLine(D2D_POINT_2F { x: x + 4.8, y: cy - 2.5 }, D2D_POINT_2F { x: x + 10.2, y: cy - 2.5 }, brush, 1.2, None);
            rt.DrawLine(D2D_POINT_2F { x: x + 4.8, y: cy + 0.8 }, D2D_POINT_2F { x: x + 10.2, y: cy + 0.8 }, brush, 1.2, None);
            rt.DrawLine(D2D_POINT_2F { x: x + 4.8, y: cy + 4.0 }, D2D_POINT_2F { x: x + 8.5, y: cy + 4.0 }, brush, 1.2, None);
        }
    }
}

fn inset(r: D2D_RECT_F, dx: f32, dy: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.left + dx,
        top: r.top + dy,
        right: r.right - dx,
        bottom: r.bottom - dy,
    }
}

unsafe extern "system" fn dash_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_GETMINMAXINFO => {
            let info = &mut *(lparam.0 as *mut MINMAXINFO);
            let scale = get_dpi_scale(hwnd);
            info.ptMinTrackSize.x = (820.0 * scale).round() as i32;
            info.ptMinTrackSize.y = (560.0 * scale).round() as i32;
            return LRESULT(0);
        }
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as u32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
            DASH_STATE.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(s) = b.as_mut() {
                        s.resize(w, h);
                    }
                }
            });
            return LRESULT(0);
        }
        WM_PAINT => {
            let _ = windows::Win32::Graphics::Gdi::ValidateRect(hwnd, None);
            DASH_STATE.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(s) = b.as_mut() {
                        s.paint();
                    }
                }
            });
            return LRESULT(0);
        }
        WM_CTLCOLOREDIT => {
            let hdc = windows::Win32::Graphics::Gdi::HDC(wparam.0 as *mut _);
            windows::Win32::Graphics::Gdi::SetTextColor(
                hdc,
                windows::Win32::Foundation::COLORREF(0x00131414),
            );
            windows::Win32::Graphics::Gdi::SetBkColor(
                hdc,
                windows::Win32::Foundation::COLORREF(0x00FFFFFF),
            );
            let brush = DASH_STATE.with(|c| {
                c.try_borrow()
                    .ok()
                    .and_then(|b| b.as_ref().map(|s| s.edit_bg_brush.0 as isize))
                    .unwrap_or(0)
            });
            return LRESULT(brush);
        }
        WM_SETCURSOR => {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = ScreenToClient(hwnd, &mut pt);
            let over = DASH_STATE.with(|c| {
                let Ok(b) = c.try_borrow() else { return false };
                let Some(s) = b.as_ref() else { return false };
                let lx = pt.x as f32 / s.scale;
                let ly = pt.y as f32 / s.scale;
                s.hits.iter().any(|h| {
                    if !h.is_sidebar && lx <= SIDEBAR_W {
                        return false;
                    }
                    pt_in_rect(lx, ly, h.rect)
                })
            });
            if let Ok(cur) = LoadCursorW(None, if over { IDC_HAND } else { IDC_ARROW }) {
                SetCursor(cur);
            }
            return LRESULT(1);
        }
        WM_MOUSEMOVE => {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            DASH_STATE.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(s) = b.as_mut() {
                        if !s.hover_tracking {
                            let mut tme = TRACKMOUSEEVENT {
                                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                                dwFlags: TME_LEAVE,
                                hwndTrack: hwnd,
                                dwHoverTime: 0,
                            };
                            let _ = TrackMouseEvent(&mut tme);
                            s.hover_tracking = true;
                        }
                        let lx = px / s.scale;
                        let ly = py / s.scale;
                        let next_hover = s.hits.iter().position(|h| pt_in_rect(lx, ly, h.rect));
                        if next_hover != s.hovered_idx {
                            s.hovered_idx = next_hover;
                            s.paint();
                        }
                    }
                }
            });
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            DASH_STATE.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(s) = b.as_mut() {
                        s.hover_tracking = false;
                        if s.hovered_idx.take().is_some() {
                            s.paint();
                        }
                    }
                }
            });
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            DASH_STATE.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(s) = b.as_mut() {
                        let lx = px / s.scale;
                        let ly = py / s.scale;
                        let act = s
                            .hits
                            .iter()
                            .rev()
                            .find(|h| pt_in_rect(lx, ly, h.rect))
                            .map(|h| h.action.clone());
                        s.focused_idx = None;
                        if let Some(a) = act {
                            s.run_action(a);
                            s.paint();
                        }
                    }
                }
            });
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as f32;
            DASH_STATE.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(s) = b.as_mut() {
                        s.scroll_y -= delta * 0.4;
                        s.paint();
                    }
                }
            });
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            let shift = (GetKeyState(VK_SHIFT.0 as i32) as u16) & 0x8000 != 0;
            if vk == VK_ESCAPE.0 {
                let _ = DestroyWindow(hwnd);
                return LRESULT(0);
            }
            DASH_STATE.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(s) = b.as_mut() {
                        if vk == VK_TAB.0 && !s.hits.is_empty() {
                            let n = s.hits.len() as isize;
                            let cur = s.focused_idx.map(|i| i as isize).unwrap_or(-1);
                            let next = (cur + if shift { -1 } else { 1 }).rem_euclid(n) as usize;
                            s.focused_idx = Some(next);
                            s.paint();
                        } else if vk == VK_RETURN.0 || vk == VK_SPACE.0 {
                            if let Some(fi) = s.focused_idx {
                                if let Some(act) = s.hits.get(fi).map(|h| h.action.clone()) {
                                    s.run_action(act);
                                    s.paint();
                                }
                            }
                        }
                    }
                }
            });
            return LRESULT(0);
        }
        WM_DASH_CITY_RESULTS => {
            let ptr = lparam.0 as *mut Result<Vec<CityOption>, String>;
            if !ptr.is_null() {
                let res = *Box::from_raw(ptr);
                DASH_STATE.with(|c| {
                    if let Ok(mut b) = c.try_borrow_mut() {
                        if let Some(s) = b.as_mut() {
                            s.city_search = match res {
                                Ok(list) => CitySearchState::Results(list),
                                Err(err) => CitySearchState::Error(err),
                            };
                            s.paint();
                        }
                    }
                });
            }
            return LRESULT(0);
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            return LRESULT(0);
        }
        WM_DESTROY => {
            DASH_STATE.with(|c| {
                if let Some(mut s) = c.borrow_mut().take() {
                    s.rt = None;
                    if !s.edit_font.0.is_null() {
                        let _ = DeleteObject(s.edit_font);
                    }
                    if !s.edit_bg_brush.0.is_null() {
                        let _ = DeleteObject(s.edit_bg_brush);
                    }
                }
            });
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel_lum(hex: u32) -> f64 {
        let ch = |shift: u32| {
            let c = ((hex >> shift) & 0xFF) as f64 / 255.0;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0)
    }

    fn ratio(a: u32, b: u32) -> f64 {
        let la = rel_lum(a);
        let lb = rel_lum(b);
        let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn wcag_aa_contrast_verified_for_dashboard_palette() {
        assert!(ratio(DASH_INK, DASH_BG) >= 4.5);
        assert!(ratio(DASH_INK, DASH_SIDEBAR) >= 4.5);
        assert!(ratio(DASH_INK, DASH_CARD) >= 4.5);
        assert!(ratio(DASH_INK_ON_DARK, DASH_INK) >= 4.5);
        assert!(ratio(DASH_INK_SECONDARY, DASH_BG) >= 4.5);
        assert!(ratio(DASH_INK_SECONDARY, DASH_SIDEBAR) >= 4.5);
        assert!(ratio(DASH_INK_SECONDARY, DASH_CARD) >= 4.5);
        assert!(ratio(DASH_INK_MUTED, DASH_SIDEBAR) >= 4.5);
        assert!(ratio(DASH_INK_MUTED, DASH_CARD) >= 4.5);
        assert!(ratio(DASH_ACCENT_EMERALD, DASH_CARD) >= 4.5);
        assert!(ratio(DASH_WARN_TEXT, DASH_WARN_BG) >= 4.5);
        assert!(ratio(DASH_ERROR_TEXT, DASH_CARD) >= 4.5);
        assert!(ratio(DASH_CONTROL_BORDER, DASH_CARD) >= 3.0);
        assert!(ratio(DASH_CONTROL_BORDER, DASH_BG) >= 3.0);
        assert!(ratio(DASH_CONTROL_BORDER, DASH_SIDEBAR) >= 3.0);
    }
}
