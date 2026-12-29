use super::renderer::{color, inset};
use super::wide;
use crate::config::{cache_dir, config_path, sync_windows_autostart, AppConfig, IslandStyle};
use crate::events::{AppEvent, MediaSnapshot, PlaybackStatus};
use crate::services::notifications::NotificationAccessState;
use crate::services::prayer::myquran::{self, CityOption};
use crate::services::prayer::next_prayer_status;
use crate::services::updater::{self, ReleaseInfo};
use crate::services::weather::{self, WeatherState};
use crate::state::PrayerLoadState;
use chrono::Local;
use std::cell::RefCell;
use std::sync::mpsc::Sender;
use std::thread;
use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::{HGLOBAL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_POINT_2F,
    D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1RenderTarget,
    ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES,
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
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE, VK_RETURN, VK_SHIFT,
    VK_SPACE, VK_TAB,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetCursorPos, GetSystemMetrics,
    LoadCursorW, PostMessageW, RegisterClassW, SetCursor, SetForegroundWindow, SetWindowPos,
    ShowWindow, CS_HREDRAW, CS_VREDRAW, HTCLIENT, IDC_ARROW, IDC_HAND, IDC_IBEAM, MINMAXINFO,
    SM_CXSCREEN, SM_CYSCREEN, SWP_NOZORDER, SW_SHOW, WM_APP, WM_CHAR, WM_CLOSE, WM_DESTROY,
    WM_DPICHANGED, WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_PAINT, WM_SETCURSOR, WM_SIZE, WNDCLASSW, WS_CAPTION, WS_MAXIMIZEBOX, WS_MINIMIZEBOX,
    WS_OVERLAPPED, WS_SYSMENU, WS_THICKFRAME, WS_VISIBLE,
};

// Clearday palette from DESIGN.md (WCAG 2.x checked by unit test at bottom of file).
pub const DASH_BG: u32 = 0xFCFCFE;
pub const DASH_SIDEBAR: u32 = 0xEEF2F8;
pub const DASH_CARD: u32 = 0xFFFFFF;
pub const DASH_BORDER: u32 = 0xE3E7EF;
pub const DASH_CONTROL_BORDER: u32 = 0x7C8799;
pub const DASH_INK: u32 = 0x0B1220;
pub const DASH_INK_ON_DARK: u32 = 0xFFFFFF;
pub const DASH_INK_SECONDARY: u32 = 0x5A6475;
pub const DASH_PRIMARY: u32 = 0x1257E3;
pub const DASH_TINT: u32 = 0xDCEBFD;
pub const DASH_SUCCESS: u32 = 0x176B39;
pub const DASH_PILL_EMERALD: u32 = 0x34D399;
pub const DASH_WARN_BG: u32 = 0xFEF3C7;
pub const DASH_WARN_TEXT: u32 = 0x92400E;
pub const DASH_ERROR_TEXT: u32 = 0xC5221F;

const SIDEBAR_W: f32 = 224.0;
const WM_DASH_CITY_RESULTS: u32 = WM_APP + 61;
const WM_DASH_UPDATE_CHECK: u32 = WM_APP + 62;
const WM_DASH_UPDATE_DOWNLOAD: u32 = WM_APP + 63;
const MAX_INPUT_CHARS: usize = 120;
const CF_UNICODETEXT: u32 = 13;

struct QuickCity {
    id: &'static str,
    label: &'static str,
    full_name: &'static str,
    lat: f64,
    lon: f64,
    tz: i32,
}

const QUICK_CITIES: [QuickCity; 8] = [
    QuickCity { id: "1301", label: "Jakarta", full_name: "KOTA JAKARTA", lat: -6.2088, lon: 106.8456, tz: 7 },
    QuickCity { id: "1219", label: "Bandung", full_name: "KOTA BANDUNG", lat: -6.9175, lon: 107.6191, tz: 7 },
    QuickCity { id: "1638", label: "Surabaya", full_name: "KOTA SURABAYA", lat: -7.2575, lon: 112.7521, tz: 7 },
    QuickCity { id: "1505", label: "Yogyakarta", full_name: "KOTA YOGYAKARTA", lat: -7.7956, lon: 110.3695, tz: 7 },
    QuickCity { id: "1433", label: "Semarang", full_name: "KOTA SEMARANG", lat: -6.9667, lon: 110.4167, tz: 7 },
    QuickCity { id: "0228", label: "Medan", full_name: "KOTA MEDAN", lat: 3.5952, lon: 98.6722, tz: 7 },
    QuickCity { id: "2622", label: "Makassar", full_name: "KOTA MAKASSAR", lat: -5.1477, lon: 119.4327, tz: 8 },
    QuickCity { id: "1709", label: "Denpasar", full_name: "KOTA DENPASAR", lat: -8.6705, lon: 115.2126, tz: 8 },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DashPage {
    DynamicIsland,
    Dock,
    MusicLyrics,
    Prayer,
    Notifications,
    Guide,
}

impl DashPage {
    const ALL: [DashPage; 6] = [
        DashPage::DynamicIsland,
        DashPage::Dock,
        DashPage::MusicLyrics,
        DashPage::Prayer,
        DashPage::Notifications,
        DashPage::Guide,
    ];

    fn label(self) -> &'static str {
        match self {
            DashPage::DynamicIsland => "Dynamic Island",
            DashPage::Dock => "Dock",
            DashPage::MusicLyrics => "Musik & Lirik",
            DashPage::Prayer => "Sholat & Cuaca",
            DashPage::Notifications => "Notifikasi",
            DashPage::Guide => "Panduan",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputField {
    CityQuery,
    MediaIgnore,
    NotifIgnore,
}

#[derive(Debug, Clone)]
pub struct DashboardSnapshot {
    pub config: AppConfig,
    pub media: Option<MediaSnapshot>,
    pub prayer: PrayerLoadState,
    pub weather: WeatherState,
    pub notification_access: NotificationAccessState,
    pub island_expanded: bool,
}

#[derive(Debug, Clone)]
enum DashAction {
    SelectPage(DashPage),
    FocusInput(InputField),
    ToggleIslandExpand,
    SetStyle(IslandStyle),
    ToggleIslandEnabled,
    ToggleDockEnabled,
    ToggleDockHideTaskbar,
    ToggleDockAutoHide,
    ToggleDockMagnify,
    RemovePinnedApp(usize),
    RestoreWindowsTaskbar,
    ToggleLyricsEnabled,
    ToggleStandbyDate,
    ToggleHideFullscreen,
    TogglePrayerFullscreen,
    ToggleAutoSlim,
    ToggleHoverToExpand,
    ToggleShowMicToggle,
    ToggleNotificationsEnabled,
    ToggleAutoStart,
    SetHoverDelay(u64),
    SetGlassEffect(bool),
    SetCountdown(u32),
    SetFocusMinutes(u32),
    ToggleMediaEnabled,
    ToggleSkipUntitled,
    SaveMediaIgnore,
    SearchCity,
    SelectCity(usize),
    SelectQuickCity(usize),
    RefreshWeather,
    TogglePrayerChime,
    TogglePrivacyHideBody,
    SetNotifDuration(u64),
    SaveNotifIgnore,
    RunSparseRegister,
    OpenDeveloperSettings,
    OpenPrivacyNotifications,
    RefreshNotificationAccess,
    OpenPackagingFolder,
    OpenConfigFile,
    CheckUpdate,
    InstallUpdate,
}

#[derive(Debug, Clone)]
enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    Available(ReleaseInfo),
    Downloading(String),
    ReadyToInstall { version: String, path: std::path::PathBuf },
    Error(String),
}

#[derive(Debug, Clone)]
struct HitItem {
    rect: D2D_RECT_F,
    action: DashAction,
    is_sidebar: bool,
    is_text: bool,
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

    active_input: Option<InputField>,
    city_query: String,
    media_ignore_text: String,
    notif_ignore_text: String,

    snapshot: DashboardSnapshot,
    app_tx: Sender<AppEvent>,
    status_note: Option<(String, bool)>,
    city_search: CitySearchState,
    update_state: UpdateState,

    d2d_factory: ID2D1Factory,
    dwrite_factory: IDWriteFactory,
    rt: Option<ID2D1HwndRenderTarget>,
    brand_bitmap: Option<ID2D1Bitmap>,
    small_icon: windows::Win32::UI::WindowsAndMessaging::HICON,
    big_icon: windows::Win32::UI::WindowsAndMessaging::HICON,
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

    hits: Vec<HitItem>,
}

thread_local! {
    static DASH_STATE: RefCell<Option<DashboardState>> = const { RefCell::new(None) };
    static DASH_CLASS_READY: RefCell<bool> = const { RefCell::new(false) };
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
    DASH_STATE.with(|c| c.try_borrow().ok().and_then(|b| b.as_ref().map(|s| s.hwnd)))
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

fn find_packaging_dir() -> std::path::PathBuf {
    let base = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let beside_exe = base.join("packaging");
    if beside_exe.exists() {
        return beside_exe;
    }
    #[cfg(debug_assertions)]
    {
        let rel = base.join("..\\..\\packaging");
        if rel.exists() {
            return rel;
        }
    }
    base
}

fn read_clipboard_text(hwnd: HWND) -> Option<String> {
    unsafe {
        if OpenClipboard(hwnd).is_err() {
            return None;
        }
        let result = (|| {
            let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
            let hglobal = HGLOBAL(handle.0);
            let max_units = (GlobalSize(hglobal) / 2).min(MAX_INPUT_CHARS * 2);
            if max_units == 0 {
                return None;
            }
            let ptr = GlobalLock(hglobal) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while len < max_units && *ptr.add(len) != 0 {
                len += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
            let _ = GlobalUnlock(hglobal);
            Some(s)
        })();
        let _ = CloseClipboard();
        result
    }
}

/// Applies a character keystroke to a text buffer; returns `true` when Enter should submit.
pub fn apply_input_char(buf: &mut String, ch: char) -> bool {
    match ch {
        '\r' | '\n' => true,
        '\x08' => {
            buf.pop();
            false
        }
        c if !c.is_control() => {
            if buf.chars().count() < MAX_INPUT_CHARS {
                buf.push(c);
            }
            false
        }
        _ => false,
    }
}

fn append_sanitized_paste(buf: &mut String, raw: &str) {
    for ch in raw.chars() {
        if ch == '\r' || ch == '\n' {
            break;
        }
        if !ch.is_control() && buf.chars().count() < MAX_INPUT_CHARS {
            buf.push(ch);
        }
    }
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
                hIcon: windows::Win32::UI::WindowsAndMessaging::HICON::default(),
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
    let sys_dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForSystem() };
    let init_scale = if sys_dpi == 0 { 1.0 } else { sys_dpi as f32 / 96.0 };
    let w = ((940.0 * init_scale).round() as i32).min((sw - 40).max(640));
    let h = ((830.0 * init_scale).round() as i32).min((sh - 40).max(480));
    let x = ((sw - w) / 2).max(20);
    let y = ((sh - h) / 2).max(20);
    let title = wide("Lily-Land");

    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_THICKFRAME | WS_VISIBLE,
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

    // Blend native Windows 11 titlebar with Clearday surface (#FCFCFE).
    unsafe {
        let dark_mode: i32 = 0;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(20),
            &dark_mode as *const _ as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        let caption_color: u32 = 0x00FEFCFC; // COLORREF BGR for #FCFCFE
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(35),
            &caption_color as *const _ as *const _,
            std::mem::size_of::<u32>() as u32,
        );
        let text_color: u32 = 0x0020120B; // COLORREF BGR for #0B1220
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(36),
            &text_color as *const _ as *const _,
            std::mem::size_of::<u32>() as u32,
        );
    }

    let Ok(d2d_factory): Result<ID2D1Factory, _> =
        (unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) })
    else {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return;
    };
    let Ok(dwrite_factory): Result<IDWriteFactory, _> =
        (unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) })
    else {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return;
    };

    let make_fmt = |size: f32,
                    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
                    align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
                    v_align: windows::Win32::Graphics::DirectWrite::DWRITE_PARAGRAPH_ALIGNMENT,
                    wrap: bool|
     -> Option<IDWriteTextFormat> {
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
                .ok()?;
            let _ = f.SetTextAlignment(align);
            let _ = f.SetParagraphAlignment(v_align);
            let _ = f.SetWordWrapping(if wrap {
                DWRITE_WORD_WRAPPING_WRAP
            } else {
                DWRITE_WORD_WRAPPING_NO_WRAP
            });
            let _ = f.SetReadingDirection(DWRITE_READING_DIRECTION_LEFT_TO_RIGHT);
            Some(f)
        }
    };

    let scale = get_dpi_scale(hwnd);
    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rc);
    }
    let width_dip = (rc.right - rc.left).max(1) as f32 / scale;
    let height_dip = (rc.bottom - rc.top).max(1) as f32 / scale;

    let (
        Some(fmt_title),
        Some(fmt_brand),
        Some(fmt_nav),
        Some(fmt_nav_active),
        Some(fmt_row_title),
        Some(fmt_row_sub),
        Some(fmt_row_sub_wrap),
        Some(fmt_meta),
        Some(fmt_meta_right),
        Some(fmt_btn_center),
        Some(fmt_btn_dark),
        Some(fmt_small_center),
    ) = (
        make_fmt(24.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, false),
        make_fmt(15.5, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, false),
        make_fmt(13.0, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, false),
        make_fmt(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, false),
        make_fmt(13.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, false),
        make_fmt(11.8, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, false),
        make_fmt(12.2, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_NEAR, true),
        make_fmt(11.5, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, false),
        make_fmt(12.0, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, false),
        make_fmt(12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, false),
        make_fmt(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, false),
        make_fmt(11.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, false),
    ) else {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return;
    };

    let big_icon = crate::ui::tray::load_app_icon(32);
    let small_icon = crate::ui::tray::load_app_icon(16);
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, ICON_BIG, ICON_SMALL, WM_SETICON};
        if !big_icon.0.is_null() {
            let _ = SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(big_icon.0 as isize));
        }
        if !small_icon.0.is_null() {
            let _ = SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(small_icon.0 as isize));
        }
    }

    let media_ignore_text = snapshot.config.media.ignored_apps.join(", ");
    let notif_ignore_text = snapshot.config.notifications.ignored_apps.join(", ");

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
        active_input: None,
        city_query: String::new(),
        media_ignore_text,
        notif_ignore_text,
        snapshot,
        app_tx,
        status_note: None,
        city_search: CitySearchState::Idle,
        update_state: UpdateState::Idle,
        d2d_factory,
        dwrite_factory,
        rt: None,
        brand_bitmap: None,
        small_icon,
        big_icon,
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

fn parse_csv_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn open_shell_target(hwnd: HWND, target: &str) {
    let op = wide("open");
    let t = wide(target);
    unsafe {
        let _ = ShellExecuteW(
            hwnd,
            PCWSTR(op.as_ptr()),
            PCWSTR(t.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOW,
        );
    }
}

impl DashboardState {
    fn input_buffer_mut(&mut self, field: InputField) -> &mut String {
        match field {
            InputField::CityQuery => &mut self.city_query,
            InputField::MediaIgnore => &mut self.media_ignore_text,
            InputField::NotifIgnore => &mut self.notif_ignore_text,
        }
    }

    fn submit_input(&mut self, field: InputField) -> Option<String> {
        match field {
            InputField::CityQuery => self.run_action(DashAction::SearchCity),
            InputField::MediaIgnore => self.run_action(DashAction::SaveMediaIgnore),
            InputField::NotifIgnore => self.run_action(DashAction::SaveNotifIgnore),
        }
    }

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

    fn run_action(&mut self, action: DashAction) -> Option<String> {
        match action {
            DashAction::SelectPage(page) => {
                self.page = page;
                self.scroll_y = 0.0;
                self.focused_idx = None;
                self.active_input = None;
                self.status_note = None;
            }
            DashAction::FocusInput(field) => {
                self.active_input = Some(field);
                self.focused_idx = None;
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
            DashAction::ToggleDockEnabled => {
                self.snapshot.config.dock.enabled = !self.snapshot.config.dock.enabled;
                self.persist_config(None);
            }
            DashAction::ToggleDockHideTaskbar => {
                self.snapshot.config.dock.hide_windows_taskbar =
                    !self.snapshot.config.dock.hide_windows_taskbar;
                self.persist_config(None);
            }
            DashAction::ToggleDockAutoHide => {
                self.snapshot.config.dock.auto_hide_on_maximized =
                    !self.snapshot.config.dock.auto_hide_on_maximized;
                self.persist_config(None);
            }
            DashAction::ToggleDockMagnify => {
                self.snapshot.config.dock.magnify_on_hover =
                    !self.snapshot.config.dock.magnify_on_hover;
                self.persist_config(None);
            }
            DashAction::RemovePinnedApp(idx) => {
                if idx < self.snapshot.config.dock.pinned_apps.len() {
                    self.snapshot.config.dock.pinned_apps.remove(idx);
                    self.persist_config(Some("Aplikasi dilepas dari Dock."));
                }
            }
            DashAction::RestoreWindowsTaskbar => {
                self.snapshot.config.dock.hide_windows_taskbar = false;
                let _ = self.app_tx.send(AppEvent::RestoreWindowsTaskbar);
                self.persist_config(Some("Taskbar Windows dikembalikan."));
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
            DashAction::ToggleAutoSlim => {
                self.snapshot.config.island.auto_slim_on_maximized =
                    !self.snapshot.config.island.auto_slim_on_maximized;
                self.persist_config(None);
            }
            DashAction::ToggleHoverToExpand => {
                self.snapshot.config.island.hover_to_expand =
                    !self.snapshot.config.island.hover_to_expand;
                self.persist_config(None);
            }
            DashAction::ToggleShowMicToggle => {
                self.snapshot.config.island.show_mic_toggle =
                    !self.snapshot.config.island.show_mic_toggle;
                self.persist_config(None);
            }
            DashAction::ToggleNotificationsEnabled => {
                self.snapshot.config.notifications.enabled =
                    !self.snapshot.config.notifications.enabled;
                self.persist_config(None);
            }
            DashAction::ToggleAutoStart => {
                let next = !self.snapshot.config.general.auto_start;
                let exe = match std::env::current_exe() {
                    Ok(p) => p,
                    Err(err) => {
                        self.status_note = Some((format!("Gagal membaca lokasi executable: {err}"), true));
                        return None;
                    }
                };
                if let Err(err) = sync_windows_autostart(next, &exe) {
                    self.status_note = Some((err, true));
                    return None;
                }
                self.snapshot.config.general.auto_start = next;
                self.persist_config(None);
            }
            DashAction::SetHoverDelay(ms) => {
                self.snapshot.config.island.hover_delay_ms = ms;
                self.persist_config(None);
            }
            DashAction::SetGlassEffect(on) => {
                self.snapshot.config.island.glass_effect = on;
                self.persist_config(None);
            }
            DashAction::SetCountdown(m) => {
                self.snapshot.config.prayer.countdown_minutes = m;
                self.persist_config(None);
            }
            DashAction::SetFocusMinutes(m) => {
                self.snapshot.config.island.focus_minutes = m;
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
                self.snapshot.config.media.ignored_apps = parse_csv_list(&self.media_ignore_text);
                self.persist_config(Some("Filter aplikasi media tersimpan."));
            }
            DashAction::SearchCity => {
                let query = self.city_query.trim().to_string();
                if query.len() < 2 {
                    self.city_search =
                        CitySearchState::Error("Masukkan minimal 2 huruf nama kota.".to_string());
                    self.active_input = Some(InputField::CityQuery);
                    return None;
                }
                self.city_search = CitySearchState::Loading;
                let hwnd_raw = self.hwnd.0 as isize;
                thread::spawn(move || {
                    let res = myquran::search_cities(&query);
                    let ptr = Box::into_raw(Box::new(res)) as isize;
                    unsafe {
                        if PostMessageW(
                            HWND(hwnd_raw as *mut _),
                            WM_DASH_CITY_RESULTS,
                            WPARAM(0),
                            LPARAM(ptr),
                        )
                        .is_err()
                        {
                            drop(Box::from_raw(ptr as *mut Result<Vec<CityOption>, String>));
                        }
                    }
                });
            }
            DashAction::SelectCity(idx) => {
                if let CitySearchState::Results(list) = &self.city_search {
                    if let Some(city) = list.get(idx).cloned() {
                        let city_id = city.id.clone();
                        let city_name = city.lokasi.clone();
                        self.snapshot.config.prayer.city_id = city.id;
                        self.snapshot.config.prayer.city_name = city_name.clone();
                        self.snapshot.prayer = PrayerLoadState::Loading;
                        self.snapshot.weather = WeatherState::Loading;
                        self.city_search = CitySearchState::Idle;
                        self.city_query.clear();
                        self.active_input = None;
                        self.persist_config(Some(&format!("Kota diubah ke {}. Memuat jadwal & cuaca...", city_name)));
                        let tx = self.app_tx.clone();
                        thread::spawn(move || {
                            if let Some((lat, lon)) = weather::geocode_id_city(&city_name) {
                                let tz_hours = if lon < 115.0 {
                                    7
                                } else if lon < 128.0 {
                                    8
                                } else {
                                    9
                                };
                                let _ = tx.send(AppEvent::CityGeocoded {
                                    city_id,
                                    lat,
                                    lon,
                                    tz_hours,
                                });
                            }
                        });
                    }
                }
            }
            DashAction::SelectQuickCity(idx) => {
                if let Some(q) = QUICK_CITIES.get(idx) {
                    self.snapshot.config.prayer.city_id = q.id.to_string();
                    self.snapshot.config.prayer.city_name = q.full_name.to_string();
                    self.snapshot.config.prayer.latitude = q.lat;
                    self.snapshot.config.prayer.longitude = q.lon;
                    self.snapshot.config.prayer.timezone_offset_hours = q.tz;
                    self.snapshot.prayer = PrayerLoadState::Loading;
                    self.snapshot.weather = WeatherState::Loading;
                    self.persist_config(Some(&format!("Kota diubah ke {}. Memuat jadwal & cuaca...", q.full_name)));
                }
            }
            DashAction::RefreshWeather => {
                self.snapshot.weather = WeatherState::Loading;
                let _ = self.app_tx.send(AppEvent::RefreshWeather);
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
                    parse_csv_list(&self.notif_ignore_text);
                self.persist_config(Some("Filter notifikasi tersimpan."));
            }
            DashAction::RunSparseRegister => {
                let cmd = find_packaging_dir().join("Daftar-Notifikasi.cmd");
                if cmd.exists() {
                    self.status_note = Some((
                        "Jendela registrasi dibuka. Ikuti instruksi di terminal tersebut.".to_string(),
                        false,
                    ));
                    return Some(cmd.to_string_lossy().into_owned());
                } else {
                    self.status_note = Some((
                        "File packaging/Daftar-Notifikasi.cmd tidak ditemukan.".to_string(),
                        true,
                    ));
                }
            }
            DashAction::OpenDeveloperSettings => {
                return Some("ms-settings:developers".to_string());
            }
            DashAction::OpenPrivacyNotifications => {
                return Some("ms-settings:privacy-notifications".to_string());
            }
            DashAction::RefreshNotificationAccess => {
                let _ = self.app_tx.send(AppEvent::RefreshNotificationAccess);
                self.status_note = Some(("Memeriksa ulang izin notifikasi Windows...".to_string(), false));
            }
            DashAction::OpenPackagingFolder => {
                return Some(find_packaging_dir().to_string_lossy().into_owned());
            }
            DashAction::OpenConfigFile => {
                return Some(config_path().to_string_lossy().into_owned());
            }
            DashAction::CheckUpdate => {
                if matches!(self.update_state, UpdateState::Checking | UpdateState::Downloading(_)) {
                    return None;
                }
                self.page = DashPage::Guide;
                self.scroll_y = 0.0;
                self.update_state = UpdateState::Checking;
                let hwnd_raw = self.hwnd.0 as isize;
                thread::spawn(move || {
                    let res = updater::check_latest_release();
                    let ptr = Box::into_raw(Box::new(res)) as isize;
                    unsafe {
                        if PostMessageW(
                            HWND(hwnd_raw as *mut _),
                            WM_DASH_UPDATE_CHECK,
                            WPARAM(0),
                            LPARAM(ptr),
                        )
                        .is_err()
                        {
                            drop(Box::from_raw(ptr as *mut Result<Option<ReleaseInfo>, String>));
                        }
                    }
                });
            }
            DashAction::InstallUpdate => {
                match self.update_state.clone() {
                    UpdateState::ReadyToInstall { path, .. } => {
                        return Some(path.to_string_lossy().into_owned());
                    }
                    UpdateState::Available(info) => {
                        let ver = info.version.clone();
                        self.update_state = UpdateState::Downloading(ver.clone());
                        let hwnd_raw = self.hwnd.0 as isize;
                        let cache_root = cache_dir();
                        thread::spawn(move || {
                            let res = updater::download_and_verify_installer(&cache_root, &info);
                            let ptr = Box::into_raw(Box::new((ver, res))) as isize;
                            unsafe {
                                if PostMessageW(
                                    HWND(hwnd_raw as *mut _),
                                    WM_DASH_UPDATE_DOWNLOAD,
                                    WPARAM(0),
                                    LPARAM(ptr),
                                )
                                .is_err()
                                {
                                    drop(Box::from_raw(
                                        ptr as *mut (String, Result<std::path::PathBuf, String>),
                                    ));
                                }
                            }
                        });
                    }
                    _ => {}
                }
            }
        }
        None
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

        let w = self.width_dip;
        let h = self.height_dip;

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
                DashPage::Dock => self.draw_page_dock(&rt, &brush, content_x, start_y, content_w),
                DashPage::MusicLyrics => self.draw_page_music(&rt, &brush, content_x, start_y, content_w),
                DashPage::Prayer => self.draw_page_prayer(&rt, &brush, content_x, start_y, content_w),
                DashPage::Notifications => self.draw_page_notifications(&rt, &brush, content_x, start_y, content_w),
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
                    brush.SetColor(&color(DASH_PRIMARY, 1.0));
                    rt.DrawRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: inset(item.rect, -2.0, -2.0),
                            radiusX: 12.0,
                            radiusY: 12.0,
                        },
                        &brush,
                        2.0,
                        None,
                    );
                }
            }

            let res = rt.EndDraw(None, None);
            if res.is_err() {
                self.brand_bitmap = None;
                self.rt = None;
            }
        }
    }

    fn ensure_brand_bitmap(&mut self, rt: &ID2D1RenderTarget) -> Option<ID2D1Bitmap> {
        if let Some(bmp) = &self.brand_bitmap {
            return Some(bmp.clone());
        }
        const BRAND_LOGO_PNG: &[u8] = include_bytes!("../../packaging/assets/Square150x150Logo.png");
        use windows::Win32::Graphics::Imaging::{
            CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
            WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnLoad,
        };
        use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

        unsafe {
            let wic: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
            let stream = wic.CreateStream().ok()?;
            stream.InitializeFromMemory(BRAND_LOGO_PNG).ok()?;
            let decoder = wic
                .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)
                .ok()?;
            let frame = decoder.GetFrame(0).ok()?;
            let conv = wic.CreateFormatConverter().ok()?;
            conv.Initialize(
                &frame,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;
            let mut w = 0u32;
            let mut h = 0u32;
            conv.GetSize(&mut w, &mut h).ok()?;
            if w == 0 || h == 0 {
                return None;
            }
            let stride = w.checked_mul(4)?;
            let mut buf = vec![0u8; stride.checked_mul(h)? as usize];
            conv.CopyPixels(std::ptr::null(), stride, &mut buf).ok()?;
            let props = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            let bmp = rt
                .CreateBitmap(
                    D2D_SIZE_U { width: w, height: h },
                    Some(buf.as_ptr() as *const _),
                    stride,
                    &props,
                )
                .ok()?;
            self.brand_bitmap = Some(bmp.clone());
            Some(bmp)
        }
    }

    unsafe fn draw_sidebar(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, h: f32) {
        let mark = D2D_RECT_F { left: 18.0, top: 22.0, right: 52.0, bottom: 56.0 };
        if let Some(bmp) = self.ensure_brand_bitmap(rt) {
            rt.DrawBitmap(
                &bmp,
                Some(&mark),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        } else {
            brush.SetColor(&color(DASH_PRIMARY, 1.0));
            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: mark, radiusX: 10.0, radiusY: 10.0 }, brush);
            brush.SetColor(&color(DASH_INK_ON_DARK, 1.0));
            rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: mark.left + 6.0, top: mark.top + 12.0, right: mark.right - 6.0, bottom: mark.bottom - 12.0 },
                    radiusX: 5.0,
                    radiusY: 5.0,
                },
                brush,
            );
            brush.SetColor(&color(DASH_TINT, 1.0));
            rt.FillEllipse(
                &D2D1_ELLIPSE { point: D2D_POINT_2F { x: mark.right - 11.0, y: (mark.top + mark.bottom) * 0.5 }, radiusX: 2.6, radiusY: 2.6 },
                brush,
            );
        }

        let ver_text = format!("v{}", updater::current_version());
        self.draw_text(rt, "Lily-Land", &self.fmt_brand, D2D_RECT_F { left: 64.0, top: 22.0, right: SIDEBAR_W - 12.0, bottom: 42.0 }, brush, DASH_INK);
        let ver_rect = D2D_RECT_F { left: 64.0, top: 40.0, right: SIDEBAR_W - 12.0, bottom: 56.0 };
        self.draw_text(rt, &ver_text, &self.fmt_meta, ver_rect, brush, DASH_INK_SECONDARY);
        self.hits.push(HitItem {
            rect: ver_rect,
            action: DashAction::CheckUpdate,
            is_sidebar: true,
            is_text: false,
        });

        let mut y = 78.0;
        for page in DashPage::ALL {
            let item_rect = D2D_RECT_F { left: 14.0, top: y, right: SIDEBAR_W - 14.0, bottom: y + 38.0 };
            let active = self.page == page;
            let idx = self.hits.len();
            let hovered = self.hovered_idx == Some(idx);

            if active {
                brush.SetColor(&color(DASH_CARD, 1.0));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: item_rect, radiusX: 12.0, radiusY: 12.0 }, brush);
                brush.SetColor(&color(DASH_BORDER, 1.0));
                rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: item_rect, radiusX: 12.0, radiusY: 12.0 }, brush, 1.0, None);
            } else if hovered {
                brush.SetColor(&color(DASH_TINT, 1.0));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: item_rect, radiusX: 12.0, radiusY: 12.0 }, brush);
            }

            let icon_color = if active { DASH_PRIMARY } else { DASH_INK_SECONDARY };
            draw_nav_icon(rt, page, item_rect.left + 12.0, (item_rect.top + item_rect.bottom) * 0.5, brush, icon_color);
            self.draw_text(
                rt,
                page.label(),
                if active { &self.fmt_nav_active } else { &self.fmt_nav },
                D2D_RECT_F { left: item_rect.left + 36.0, top: item_rect.top, right: item_rect.right - 8.0, bottom: item_rect.bottom },
                brush,
                if active { DASH_INK } else { DASH_INK_SECONDARY },
            );
            self.hits.push(HitItem { rect: item_rect, action: DashAction::SelectPage(page), is_sidebar: true, is_text: false });
            y += 44.0;
        }

        let status_y = h - 76.0;
        let island_on = self.snapshot.config.island.enabled;
        brush.SetColor(&color(if island_on { DASH_SUCCESS } else { DASH_CONTROL_BORDER }, 1.0));
        rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: 22.0, y: status_y + 9.0 }, radiusX: 3.5, radiusY: 3.5 }, brush);
        self.draw_text(
            rt,
            if island_on { "Island aktif" } else { "Island nonaktif" },
            &self.fmt_meta,
            D2D_RECT_F { left: 32.0, top: status_y, right: SIDEBAR_W - 14.0, bottom: status_y + 18.0 },
            brush,
            DASH_INK_SECONDARY,
        );

        let btn_rect = D2D_RECT_F { left: 14.0, top: h - 52.0, right: SIDEBAR_W - 14.0, bottom: h - 14.0 };
        brush.SetColor(&color(DASH_PRIMARY, 1.0));
        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: btn_rect, radiusX: 19.0, radiusY: 19.0 }, brush);
        let (btn_lbl, btn_act) = if !island_on {
            ("Aktifkan Island", DashAction::ToggleIslandEnabled)
        } else if self.snapshot.island_expanded {
            ("Tutup Island", DashAction::ToggleIslandExpand)
        } else {
            ("Buka Island", DashAction::ToggleIslandExpand)
        };
        self.draw_text(rt, btn_lbl, &self.fmt_btn_dark, btn_rect, brush, DASH_INK_ON_DARK);
        self.hits.push(HitItem { rect: btn_rect, action: btn_act, is_sidebar: true, is_text: false });
    }

    unsafe fn draw_page_island(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, x: f32, mut y: f32, w: f32) -> f32 {
        self.draw_heading(rt, brush, "Dynamic Island", x, y, w);
        y += 42.0;

        let gap = 12.0;
        let card_w = (w - gap) * 0.5;
        let card_h = 104.0;
        let styles = [
            (IslandStyle::DynamicPill, "Dynamic Pill", "Kapsul melayang di tengah atas"),
            (IslandStyle::FlushNotch, "Flush Notch", "Menempel rata di tepi atas layar"),
        ];
        for (i, (st, title, sub)) in styles.iter().enumerate() {
            let cx = x + i as f32 * (card_w + gap);
            let card_rect = D2D_RECT_F { left: cx, top: y, right: cx + card_w, bottom: y + card_h };
            let selected = self.snapshot.config.island.style == *st;
            brush.SetColor(&color(DASH_CARD, 1.0));
            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: card_rect, radiusX: 14.0, radiusY: 14.0 }, brush);
            brush.SetColor(&color(if selected { DASH_PRIMARY } else { DASH_BORDER }, 1.0));
            rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: card_rect, radiusX: 14.0, radiusY: 14.0 }, brush, if selected { 2.0 } else { 1.0 }, None);

            let prev = D2D_RECT_F { left: cx + 10.0, top: y + 10.0, right: cx + card_w - 10.0, bottom: y + 54.0 };
            brush.SetColor(&color(DASH_SIDEBAR, 1.0));
            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: prev, radiusX: 7.0, radiusY: 7.0 }, brush);
            brush.SetColor(&color(DASH_CONTROL_BORDER, 0.45));
            rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: prev.left + 10.0, y: prev.top + 10.0 }, radiusX: 2.0, radiusY: 2.0 }, brush);
            rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: prev.left + 17.0, y: prev.top + 10.0 }, radiusX: 2.0, radiusY: 2.0 }, brush);
            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: prev.right - 26.0, top: prev.top + 8.5, right: prev.right - 9.0, bottom: prev.top + 11.5 }, radiusX: 1.5, radiusY: 1.5 }, brush);

            let island_w = 88.0;
            let island_x = (prev.left + prev.right - island_w) * 0.5;
            if *st == IslandStyle::DynamicPill {
                let p = D2D_RECT_F { left: island_x, top: prev.top + 5.0, right: island_x + island_w, bottom: prev.top + 25.0 };
                brush.SetColor(&color(DASH_INK, 1.0));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: p, radiusX: 10.0, radiusY: 10.0 }, brush);
                brush.SetColor(&color(DASH_PILL_EMERALD, 1.0));
                rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: p.right - 10.0, y: (p.top + p.bottom) * 0.5 }, radiusX: 2.2, radiusY: 2.2 }, brush);
            } else {
                let p = D2D_RECT_F { left: island_x, top: prev.top, right: island_x + island_w, bottom: prev.top + 22.0 };
                brush.SetColor(&color(DASH_INK, 1.0));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: p, radiusX: 7.0, radiusY: 7.0 }, brush);
                rt.FillRectangle(&D2D_RECT_F { bottom: prev.top + 9.0, ..p }, brush);
                brush.SetColor(&color(DASH_PILL_EMERALD, 1.0));
                rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: p.right - 10.0, y: prev.top + 11.0 }, radiusX: 2.2, radiusY: 2.2 }, brush);
            }

            self.draw_text(rt, title, &self.fmt_row_title, D2D_RECT_F { left: cx + 14.0, top: y + 60.0, right: cx + card_w - 40.0, bottom: y + 80.0 }, brush, DASH_INK);
            self.draw_text(rt, sub, &self.fmt_row_sub, D2D_RECT_F { left: cx + 14.0, top: y + 78.0, right: cx + card_w - 40.0, bottom: y + 96.0 }, brush, DASH_INK_SECONDARY);
            if selected {
                let c_pt = D2D_POINT_2F { x: cx + card_w - 22.0, y: y + 78.0 };
                brush.SetColor(&color(DASH_PRIMARY, 1.0));
                rt.FillEllipse(&D2D1_ELLIPSE { point: c_pt, radiusX: 9.0, radiusY: 9.0 }, brush);
                brush.SetColor(&color(DASH_INK_ON_DARK, 1.0));
                rt.DrawLine(D2D_POINT_2F { x: c_pt.x - 3.5, y: c_pt.y + 0.3 }, D2D_POINT_2F { x: c_pt.x - 1.0, y: c_pt.y + 3.0 }, brush, 1.6, None);
                rt.DrawLine(D2D_POINT_2F { x: c_pt.x - 1.0, y: c_pt.y + 3.0 }, D2D_POINT_2F { x: c_pt.x + 3.8, y: c_pt.y - 2.6 }, brush, 1.6, None);
            }
            self.hits.push(HitItem { rect: card_rect, action: DashAction::SetStyle(*st), is_sidebar: false, is_text: false });
        }
        y += card_h + 12.0;

        let cfg = &self.snapshot.config;
        let rows = [
            ("Tampilkan Dynamic Island", "Aktifkan overlay kapsul di tepi atas layar utama", cfg.island.enabled, DashAction::ToggleIslandEnabled),
            ("Lirik Sinkron", "Baris lirik otomatis dari LRCLIB dengan cache lokal", cfg.media.lyrics_enabled, DashAction::ToggleLyricsEnabled),
            ("Tanggal di Jam Standby", "Tampilkan hari dan tanggal singkat di samping jam saat idle", cfg.island.show_date_in_standby, DashAction::ToggleStandbyDate),
            ("Sembunyi saat Fullscreen", "Otomatis hilang saat game atau video layar penuh", cfg.island.hide_in_fullscreen, DashAction::ToggleHideFullscreen),
            ("Pengingat Sholat saat Fullscreen", "Tetap tampil singkat ketika masuk waktu sholat", cfg.island.prayer_override_fullscreen, DashAction::TogglePrayerFullscreen),
            ("Mengecil Otomatis", "Jadi strip jam kecil di tepi atas saat browser dalam mode maximize", cfg.island.auto_slim_on_maximized, DashAction::ToggleAutoSlim),
            ("Buka Otomatis saat Hover", "Arahkan kursor ke Island untuk langsung membuka Kalender atau Musik", cfg.island.hover_to_expand, DashAction::ToggleHoverToExpand),
            ("Tombol Mic saat Call", "Tampilkan tombol bisukan mikrofon di sebelah Island saat panggilan aktif", cfg.island.show_mic_toggle, DashAction::ToggleShowMicToggle),
            ("Notifikasi Windows di Island", "Tangkap banner dari WhatsApp, Discord, dan aplikasi lain", cfg.notifications.enabled, DashAction::ToggleNotificationsEnabled),
            ("Jalankan saat Windows Nyala", "Aktif otomatis di tray saat masuk Windows", cfg.general.auto_start, DashAction::ToggleAutoStart),
        ];
        let row_h = 43.0;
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

        let bot_h = 200.0;
        self.draw_card_box(rt, brush, x, y, w, bot_h);
        let glass_actions = [
            ("Kaca", DashAction::SetGlassEffect(true)),
            ("Solid", DashAction::SetGlassEffect(false)),
        ];
        let active_glass = if self.snapshot.config.island.glass_effect { 0 } else { 1 };
        self.draw_segmented_row(rt, brush, x, y, w, 50.0, "Tampilan Island", "Efek kaca gelap berkabut ala macOS atau hitam solid", &glass_actions, active_glass);
        brush.SetColor(&color(DASH_BORDER, 1.0));
        rt.DrawLine(D2D_POINT_2F { x: x + 16.0, y: y + 50.0 }, D2D_POINT_2F { x: x + w - 16.0, y: y + 50.0 }, brush, 1.0, None);

        let hover_opts = [(100u64, "100ms"), (150, "150ms"), (200, "200ms"), (350, "350ms")];
        let active_hover = hover_opts.iter().position(|(v, _)| *v == self.snapshot.config.island.hover_delay_ms).unwrap_or(2);
        let hover_actions: Vec<(&str, DashAction)> = hover_opts.iter().map(|(v, lbl)| (*lbl, DashAction::SetHoverDelay(*v))).collect();
        self.draw_segmented_row(rt, brush, x, y + 50.0, w, 50.0, "Jeda Hover Anti-Salah Klik", "Tunda pembukaan otomatis saat kursor lewat cepat", &hover_actions, active_hover);
        brush.SetColor(&color(DASH_BORDER, 1.0));
        rt.DrawLine(D2D_POINT_2F { x: x + 16.0, y: y + 100.0 }, D2D_POINT_2F { x: x + w - 16.0, y: y + 100.0 }, brush, 1.0, None);

        let cd_opts = [(5u32, "5m"), (10, "10m"), (15, "15m"), (30, "30m")];
        let active_cd = cd_opts.iter().position(|(v, _)| *v == self.snapshot.config.prayer.countdown_minutes).unwrap_or(2);
        let cd_actions: Vec<(&str, DashAction)> = cd_opts.iter().map(|(v, lbl)| (*lbl, DashAction::SetCountdown(*v))).collect();
        self.draw_segmented_row(rt, brush, x, y + 100.0, w, 50.0, "Countdown Sholat", "Hitung mundur di samping pill sebelum waktu sholat", &cd_actions, active_cd);
        brush.SetColor(&color(DASH_BORDER, 1.0));
        rt.DrawLine(D2D_POINT_2F { x: x + 16.0, y: y + 150.0 }, D2D_POINT_2F { x: x + w - 16.0, y: y + 150.0 }, brush, 1.0, None);

        let fm_opts = [(15u32, "15m"), (25, "25m"), (45, "45m"), (50, "50m")];
        let active_fm = fm_opts.iter().position(|(v, _)| *v == self.snapshot.config.island.focus_minutes).unwrap_or(1);
        let fm_actions: Vec<(&str, DashAction)> = fm_opts.iter().map(|(v, lbl)| (*lbl, DashAction::SetFocusMinutes(*v))).collect();
        self.draw_segmented_row(rt, brush, x, y + 150.0, w, 50.0, "Durasi Fokus", "Timer Pomodoro default di tab Fokus Dynamic Island", &fm_actions, active_fm);
        y += bot_h + 12.0;

        self.draw_status_note(rt, brush, x, y, w)
    }

    unsafe fn draw_page_dock(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, x: f32, mut y: f32, w: f32) -> f32 {
        self.draw_heading(rt, brush, "Dock macOS", x, y, w);
        y += 42.0;

        let cfg = &self.snapshot.config.dock;
        let rows = [
            ("Aktifkan Dock macOS", "Tampilkan dock melayang di tepi bawah layar utama", cfg.enabled, DashAction::ToggleDockEnabled),
            ("Sembunyikan Taskbar Windows", "Sembunyikan taskbar bawaan selama Dock aktif dan pulihkan saat keluar", cfg.hide_windows_taskbar, DashAction::ToggleDockHideTaskbar),
            ("Sembunyi Otomatis saat Maximized", "Turunkan Dock saat jendela penuh; sentuh tepi bawah layar untuk memunculkan", cfg.auto_hide_on_maximized, DashAction::ToggleDockAutoHide),
            ("Efek Membesar saat Hover", "Perbesar ikon secara halus saat kursor diarahkan ke Dock", cfg.magnify_on_hover, DashAction::ToggleDockMagnify),
        ];
        let row_h = 52.0;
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

        // Pinned apps list.
        let pinned = self.snapshot.config.dock.pinned_apps.clone();
        let pin_row_h = 42.0;
        let pin_card_h = 44.0 + (pinned.len().max(1) as f32 * pin_row_h) + 28.0;
        self.draw_card_box(rt, brush, x, y, w, pin_card_h);
        self.draw_text(rt, "Aplikasi Ter-pin di Dock", &self.fmt_row_title, D2D_RECT_F { left: x + 16.0, top: y + 12.0, right: x + w - 16.0, bottom: y + 34.0 }, brush, DASH_INK);
        let mut py = y + 40.0;
        if pinned.is_empty() {
            self.draw_text(rt, "Belum ada aplikasi ter-pin.", &self.fmt_row_sub, D2D_RECT_F { left: x + 16.0, top: py, right: x + w - 16.0, bottom: py + pin_row_h }, brush, DASH_INK_SECONDARY);
            py += pin_row_h;
        } else {
            for (i, path) in pinned.iter().enumerate() {
                if i > 0 {
                    brush.SetColor(&color(DASH_BORDER, 1.0));
                    rt.DrawLine(D2D_POINT_2F { x: x + 16.0, y: py }, D2D_POINT_2F { x: x + w - 16.0, y: py }, brush, 1.0, None);
                }
                let lbl = crate::services::dock::app_label_from_path(path);
                let base = path.rsplit(['\\', '/']).next().unwrap_or(path);
                self.draw_text(rt, &lbl, &self.fmt_row_title, D2D_RECT_F { left: x + 16.0, top: py + 4.0, right: x + w - 110.0, bottom: py + 23.0 }, brush, DASH_INK);
                self.draw_text(rt, base, &self.fmt_meta, D2D_RECT_F { left: x + 16.0, top: py + 22.0, right: x + w - 110.0, bottom: py + 38.0 }, brush, DASH_INK_SECONDARY);
                self.draw_button_pill(rt, brush, D2D_RECT_F { left: x + w - 92.0, top: py + 8.0, right: x + w - 16.0, bottom: py + 34.0 }, "Lepas", false, DashAction::RemovePinnedApp(i));
                py += pin_row_h;
            }
        }
        self.draw_text(rt, "Klik kanan ikon di Dock untuk menambah atau melepas pin.", &self.fmt_meta, D2D_RECT_F { left: x + 16.0, top: py + 2.0, right: x + w - 16.0, bottom: py + 22.0 }, brush, DASH_INK_SECONDARY);
        y += pin_card_h + 14.0;

        // Taskbar safety recovery card.
        let rec_h = 84.0;
        self.draw_card_box(rt, brush, x, y, w, rec_h);
        self.draw_text(rt, "Pemulihan Taskbar Windows", &self.fmt_row_title, D2D_RECT_F { left: x + 16.0, top: y + 14.0, right: x + w - 220.0, bottom: y + 36.0 }, brush, DASH_INK);
        self.draw_text(rt, "Watchdog otomatis memulihkan taskbar jika aplikasi crash. Cadangan CLI: lily-land.exe --restore-taskbar.", &self.fmt_row_sub_wrap, D2D_RECT_F { left: x + 16.0, top: y + 38.0, right: x + w - 220.0, bottom: y + 74.0 }, brush, DASH_INK_SECONDARY);
        self.draw_button_pill(rt, brush, D2D_RECT_F { left: x + w - 208.0, top: y + 25.0, right: x + w - 16.0, bottom: y + 59.0 }, "Kembalikan Taskbar", true, DashAction::RestoreWindowsTaskbar);
        y += rec_h + 12.0;

        self.draw_status_note(rt, brush, x, y, w)
    }

    unsafe fn draw_page_music(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, x: f32, mut y: f32, w: f32) -> f32 {
        self.draw_heading(rt, brush, "Musik & Lirik", x, y, w);
        y += 42.0;

        self.draw_card_box(rt, brush, x, y, w, 74.0);
        if let Some(m) = &self.snapshot.media {
            let status_txt = match m.status {
                PlaybackStatus::Playing => "Sedang diputar",
                PlaybackStatus::Paused => "Dijeda",
                PlaybackStatus::Stopped => "Berhenti",
            };
            self.draw_text(rt, &format!("{} ({status_txt})", m.title), &self.fmt_row_title, D2D_RECT_F { left: x + 16.0, top: y + 14.0, right: x + w - 16.0, bottom: y + 36.0 }, brush, DASH_INK);
            let sub = if m.artist.trim().is_empty() { m.app_id.clone() } else { format!("{}  ·  {}", m.artist, m.app_id) };
            self.draw_text(rt, &sub, &self.fmt_row_sub, D2D_RECT_F { left: x + 16.0, top: y + 38.0, right: x + w - 16.0, bottom: y + 58.0 }, brush, DASH_INK_SECONDARY);
        } else {
            self.draw_text(rt, "Tidak ada media yang diputar", &self.fmt_row_title, D2D_RECT_F { left: x + 16.0, top: y + 14.0, right: x + w - 16.0, bottom: y + 36.0 }, brush, DASH_INK);
            self.draw_text(rt, "Putar lagu di Spotify, Apple Music, atau browser agar terdeteksi otomatis via SMTC.", &self.fmt_row_sub, D2D_RECT_F { left: x + 16.0, top: y + 38.0, right: x + w - 16.0, bottom: y + 58.0 }, brush, DASH_INK_SECONDARY);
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

        let card_h = 98.0;
        self.draw_card_box(rt, brush, x, y, w, card_h);
        self.draw_text(rt, "Filter Aplikasi Media yang Diabaikan", &self.fmt_row_title, D2D_RECT_F { left: x + 16.0, top: y + 12.0, right: x + w - 16.0, bottom: y + 32.0 }, brush, DASH_INK);
        self.draw_text(rt, "Pisahkan dengan koma, contoh: chrome.exe, msedge.exe", &self.fmt_row_sub, D2D_RECT_F { left: x + 16.0, top: y + 32.0, right: x + w - 16.0, bottom: y + 50.0 }, brush, DASH_INK_SECONDARY);

        let edit_box = D2D_RECT_F { left: x + 16.0, top: y + 56.0, right: x + w - 134.0, bottom: y + 86.0 };
        let val = self.media_ignore_text.clone();
        self.draw_text_input(rt, brush, edit_box, InputField::MediaIgnore, &val, "Contoh: chrome.exe, vlc.exe");

        let save_btn = D2D_RECT_F { left: x + w - 122.0, top: y + 56.0, right: x + w - 16.0, bottom: y + 86.0 };
        self.draw_button_pill(rt, brush, save_btn, "Simpan Filter", true, DashAction::SaveMediaIgnore);
        y += card_h + 12.0;

        self.draw_status_note(rt, brush, x, y, w)
    }

    unsafe fn draw_page_prayer(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, x: f32, mut y: f32, w: f32) -> f32 {
        self.draw_heading(rt, brush, "Sholat & Cuaca", x, y, w);
        y += 42.0;

        let now_dt = Local::now().naive_local();
        let table_h = 192.0;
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
                self.draw_text(rt, "Memuat...", &self.fmt_meta_right, D2D_RECT_F { left: x + w - 120.0, top: y + 12.0, right: x + w - 16.0, bottom: y + 34.0 }, brush, DASH_INK_SECONDARY);
                self.draw_text(rt, "Sedang mengambil jadwal sholat bulanan...", &self.fmt_row_sub, D2D_RECT_F { left: x + 16.0, top: y + 60.0, right: x + w - 16.0, bottom: y + 84.0 }, brush, DASH_INK_SECONDARY);
            }
            PrayerLoadState::Ready { today, tomorrow, source } => {
                let status = next_prayer_status(today, tomorrow, now_dt, self.snapshot.config.prayer.countdown_minutes);
                self.draw_text(rt, source.label(), &self.fmt_meta_right, D2D_RECT_F { left: x + w - 130.0, top: y + 12.0, right: x + w - 16.0, bottom: y + 34.0 }, brush, DASH_INK_SECONDARY);
                let mut ry = y + 38.0;
                for (name, time) in today.times {
                    let is_next = status.next_name == name;
                    if is_next {
                        brush.SetColor(&color(DASH_TINT, 1.0));
                        rt.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: x + 12.0, top: ry, right: x + w - 12.0, bottom: ry + 26.0 }, radiusX: 8.0, radiusY: 8.0 },
                            brush,
                        );
                    }
                    let label = if is_next { format!("{}  (berikutnya)", name.label()) } else { name.label().to_string() };
                    self.draw_text(rt, &label, if is_next { &self.fmt_nav_active } else { &self.fmt_row_sub }, D2D_RECT_F { left: x + 20.0, top: ry, right: x + w - 90.0, bottom: ry + 26.0 }, brush, if is_next { DASH_PRIMARY } else { DASH_INK });
                    self.draw_tabular_text(rt, &time.format("%H:%M").to_string(), &self.fmt_meta_right, D2D_RECT_F { left: x + w - 90.0, top: ry, right: x + w - 20.0, bottom: ry + 26.0 }, brush, if is_next { DASH_PRIMARY } else { DASH_INK_SECONDARY });
                    ry += 28.0;
                }
            }
        }
        y += table_h + 12.0;

        // Current weather summary card.
        let wx_h = 68.0;
        self.draw_card_box(rt, brush, x, y, w, wx_h);
        match &self.snapshot.weather {
            WeatherState::Loading => {
                self.draw_text(rt, "Cuaca Saat Ini", &self.fmt_row_title, D2D_RECT_F { left: x + 16.0, top: y + 12.0, right: x + w - 170.0, bottom: y + 34.0 }, brush, DASH_INK);
                self.draw_text(rt, "Mengambil data cuaca dari Open-Meteo...", &self.fmt_row_sub, D2D_RECT_F { left: x + 16.0, top: y + 34.0, right: x + w - 170.0, bottom: y + 54.0 }, brush, DASH_INK_SECONDARY);
            }
            WeatherState::Error(err) => {
                self.draw_text(rt, "Cuaca Saat Ini", &self.fmt_row_title, D2D_RECT_F { left: x + 16.0, top: y + 12.0, right: x + w - 170.0, bottom: y + 34.0 }, brush, DASH_INK);
                self.draw_text(rt, err, &self.fmt_row_sub, D2D_RECT_F { left: x + 16.0, top: y + 34.0, right: x + w - 170.0, bottom: y + 54.0 }, brush, DASH_ERROR_TEXT);
            }
            WeatherState::Ready(wx) => {
                let title = format!("Cuaca Saat Ini: {:.0}°  ·  {}", wx.temp_c, wx.condition_label);
                let sub = format!(
                    "Terasa {:.0}°  ·  Lembap {}%  ·  Angin {:.0} km/j  ·  {}",
                    wx.feels_like_c, wx.humidity_pct, wx.wind_kmh, self.snapshot.config.prayer.city_name
                );
                self.draw_tabular_text(rt, &title, &self.fmt_row_title, D2D_RECT_F { left: x + 16.0, top: y + 12.0, right: x + w - 170.0, bottom: y + 34.0 }, brush, DASH_INK);
                self.draw_tabular_text(rt, &sub, &self.fmt_row_sub, D2D_RECT_F { left: x + 16.0, top: y + 34.0, right: x + w - 170.0, bottom: y + 54.0 }, brush, DASH_INK_SECONDARY);
            }
        }
        let ref_btn = D2D_RECT_F { left: x + w - 156.0, top: y + 19.0, right: x + w - 16.0, bottom: y + 49.0 };
        self.draw_button_pill(rt, brush, ref_btn, "Muat Ulang Cuaca", false, DashAction::RefreshWeather);
        y += wx_h + 12.0;

        // City search card + 1-click quick-pick grid when idle.
        let extra_h = match &self.city_search {
            CitySearchState::Idle => 88.0, // "Kota Populer" label + 2 rows of 4 chips
            CitySearchState::Loading | CitySearchState::Error(_) => 34.0,
            CitySearchState::Results(items) => (items.len().min(6).max(1) as f32) * 32.0 + 6.0,
        };
        let search_h = 84.0 + extra_h;
        self.draw_card_box(rt, brush, x, y, w, search_h);
        self.draw_text(rt, "Cari Kota (MyQuran API)", &self.fmt_row_title, D2D_RECT_F { left: x + 16.0, top: y + 12.0, right: x + w - 16.0, bottom: y + 32.0 }, brush, DASH_INK);

        let q_box = D2D_RECT_F { left: x + 16.0, top: y + 40.0, right: x + w - 122.0, bottom: y + 70.0 };
        let q_val = self.city_query.clone();
        self.draw_text_input(rt, brush, q_box, InputField::CityQuery, &q_val, "Ketik nama kota (mis. Bandung, Surabaya)...");

        let search_btn = D2D_RECT_F { left: x + w - 110.0, top: y + 40.0, right: x + w - 16.0, bottom: y + 70.0 };
        self.draw_button_pill(rt, brush, search_btn, "Cari Kota", true, DashAction::SearchCity);

        let ry_base = y + 80.0;
        match self.city_search.clone() {
            CitySearchState::Idle => {
                self.draw_text(rt, "Kota Populer (1 klik)", &self.fmt_meta, D2D_RECT_F { left: x + 16.0, top: ry_base, right: x + w - 16.0, bottom: ry_base + 18.0 }, brush, DASH_INK_SECONDARY);
                let chip_gap = 8.0;
                let cols = 4usize;
                let chip_w = (w - 32.0 - chip_gap * (cols as f32 - 1.0)) / cols as f32;
                let chip_h = 28.0;
                for (i, qc) in QUICK_CITIES.iter().enumerate() {
                    let col = i % cols;
                    let row = i / cols;
                    let cx = x + 16.0 + col as f32 * (chip_w + chip_gap);
                    let cy = ry_base + 22.0 + row as f32 * (chip_h + 6.0);
                    let cr = D2D_RECT_F { left: cx, top: cy, right: cx + chip_w, bottom: cy + chip_h };
                    let active = self.snapshot.config.prayer.city_id == qc.id;
                    let rr = D2D1_ROUNDED_RECT { rect: cr, radiusX: 14.0, radiusY: 14.0 };
                    brush.SetColor(&color(if active { DASH_TINT } else { DASH_SIDEBAR }, 1.0));
                    rt.FillRoundedRectangle(&rr, brush);
                    brush.SetColor(&color(if active { DASH_PRIMARY } else { DASH_BORDER }, 1.0));
                    rt.DrawRoundedRectangle(&rr, brush, 1.0, None);
                    self.draw_text(rt, qc.label, &self.fmt_small_center, cr, brush, if active { DASH_PRIMARY } else { DASH_INK });
                    self.hits.push(HitItem { rect: cr, action: DashAction::SelectQuickCity(i), is_sidebar: false, is_text: false });
                }
            }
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
                    for (i, city) in items.iter().take(6).enumerate() {
                        let rr = D2D_RECT_F { left: x + 16.0, top: ry_base + i as f32 * 32.0, right: x + w - 16.0, bottom: ry_base + i as f32 * 32.0 + 28.0 };
                        let active = city.id == self.snapshot.config.prayer.city_id;
                        brush.SetColor(&color(if active { DASH_SIDEBAR } else { DASH_BG }, 1.0));
                        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rr, radiusX: 7.0, radiusY: 7.0 }, brush);
                        brush.SetColor(&color(DASH_BORDER, 1.0));
                        rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rr, radiusX: 7.0, radiusY: 7.0 }, brush, 1.0, None);
                        self.draw_text(rt, &format!("{} ({})", city.lokasi, city.id), &self.fmt_row_sub, inset(rr, 10.0, 0.0), brush, DASH_INK);
                        self.hits.push(HitItem { rect: rr, action: DashAction::SelectCity(i), is_sidebar: false, is_text: false });
                    }
                }
            }
        }
        y += search_h + 12.0;

        let opts_h = 152.0;
        self.draw_card_box(rt, brush, x, y, w, opts_h);
        let cd_opts = [(5u32, "5m"), (10, "10m"), (15, "15m"), (30, "30m")];
        let active_cd = cd_opts.iter().position(|(v, _)| *v == self.snapshot.config.prayer.countdown_minutes).unwrap_or(2);
        let cd_actions: Vec<(&str, DashAction)> = cd_opts.iter().map(|(v, lbl)| (*lbl, DashAction::SetCountdown(*v))).collect();
        self.draw_segmented_row(rt, brush, x, y, w, 52.0, "Countdown Sebelum Sholat", "Durasi hitung mundur di pill", &cd_actions, active_cd);
        brush.SetColor(&color(DASH_BORDER, 1.0));
        rt.DrawLine(D2D_POINT_2F { x: x + 16.0, y: y + 52.0 }, D2D_POINT_2F { x: x + w - 16.0, y: y + 52.0 }, brush, 1.0, None);
        self.draw_toggle_row(rt, brush, x, y + 52.0, w, 50.0, "Bunyi Notif Lembut", "Chime bawaan Windows saat masuk waktu sholat", self.snapshot.config.prayer.chime_enabled, DashAction::TogglePrayerChime);
        brush.SetColor(&color(DASH_BORDER, 1.0));
        rt.DrawLine(D2D_POINT_2F { x: x + 16.0, y: y + 102.0 }, D2D_POINT_2F { x: x + w - 16.0, y: y + 102.0 }, brush, 1.0, None);
        self.draw_toggle_row(rt, brush, x, y + 102.0, w, 50.0, "Tampil saat Fullscreen", "Override sembunyi fullscreen khusus pengingat sholat", self.snapshot.config.island.prayer_override_fullscreen, DashAction::TogglePrayerFullscreen);
        y += opts_h + 12.0;

        self.draw_status_note(rt, brush, x, y, w)
    }

    unsafe fn draw_page_notifications(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, x: f32, mut y: f32, w: f32) -> f32 {
        self.draw_heading(rt, brush, "Notifikasi", x, y, w);
        y += 42.0;

        let allowed = self.snapshot.notification_access == NotificationAccessState::Allowed;
        let status_h = if allowed { 66.0 } else { 116.0 };
        brush.SetColor(&color(if allowed { DASH_CARD } else { DASH_WARN_BG }, 1.0));
        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + status_h }, radiusX: 12.0, radiusY: 12.0 }, brush);
        brush.SetColor(&color(if allowed { DASH_BORDER } else { DASH_WARN_TEXT }, 0.6));
        rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + status_h }, radiusX: 12.0, radiusY: 12.0 }, brush, 1.0, None);

        match &self.snapshot.notification_access {
            NotificationAccessState::Allowed => {
                self.draw_text(rt, "Izin Notifikasi Windows Aktif", &self.fmt_row_title, D2D_RECT_F { left: x + 16.0, top: y + 12.0, right: x + w - 16.0, bottom: y + 34.0 }, brush, DASH_SUCCESS);
                self.draw_text(rt, "UserNotificationListener terhubung dan siap menangkap notifikasi aplikasi.", &self.fmt_row_sub, D2D_RECT_F { left: x + 16.0, top: y + 34.0, right: x + w - 16.0, bottom: y + 54.0 }, brush, DASH_INK_SECONDARY);
            }
            NotificationAccessState::DeniedNeedsSparsePackage => {
                self.draw_text(rt, "Sparse Package Belum Terdaftar", &self.fmt_row_title, D2D_RECT_F { left: x + 16.0, top: y + 12.0, right: x + w - 16.0, bottom: y + 34.0 }, brush, DASH_WARN_TEXT);
                self.draw_text(
                    rt,
                    "Aktifkan Developer Mode di Windows Settings, lalu klik Daftar Sekarang untuk menjalankan registrasi otomatis (Daftar-Notifikasi.cmd).",
                    &self.fmt_row_sub_wrap,
                    D2D_RECT_F { left: x + 16.0, top: y + 36.0, right: x + w - 16.0, bottom: y + 72.0 },
                    brush,
                    DASH_WARN_TEXT,
                );
                let btn_y = y + 74.0;
                self.draw_button_pill(rt, brush, D2D_RECT_F { left: x + 16.0, top: btn_y, right: x + 156.0, bottom: btn_y + 28.0 }, "Daftar Sekarang", true, DashAction::RunSparseRegister);
                self.draw_button_pill(rt, brush, D2D_RECT_F { left: x + 166.0, top: btn_y, right: x + 296.0, bottom: btn_y + 28.0 }, "Developer Mode", false, DashAction::OpenDeveloperSettings);
                self.draw_button_pill(rt, brush, D2D_RECT_F { left: x + 306.0, top: btn_y, right: x + 420.0, bottom: btn_y + 28.0 }, "Folder Paket", false, DashAction::OpenPackagingFolder);
            }
            NotificationAccessState::DeniedInWindowsPrivacy => {
                self.draw_text(rt, "Izin Notifikasi Belum Diizinkan di Windows", &self.fmt_row_title, D2D_RECT_F { left: x + 16.0, top: y + 12.0, right: x + w - 16.0, bottom: y + 34.0 }, brush, DASH_WARN_TEXT);
                self.draw_text(
                    rt,
                    "Sparse Package sudah aktif, tetapi akses notifikasi Windows belum diizinkan untuk Lily-Land.",
                    &self.fmt_row_sub_wrap,
                    D2D_RECT_F { left: x + 16.0, top: y + 36.0, right: x + w - 16.0, bottom: y + 72.0 },
                    brush,
                    DASH_WARN_TEXT,
                );
                let btn_y = y + 74.0;
                self.draw_button_pill(rt, brush, D2D_RECT_F { left: x + 16.0, top: btn_y, right: x + 186.0, bottom: btn_y + 28.0 }, "Buka Izin Notifikasi", true, DashAction::OpenPrivacyNotifications);
                self.draw_button_pill(rt, brush, D2D_RECT_F { left: x + 196.0, top: btn_y, right: x + 324.0, bottom: btn_y + 28.0 }, "Cek Ulang Izin", false, DashAction::RefreshNotificationAccess);
            }
            NotificationAccessState::Unavailable(err) => {
                self.draw_text(rt, "Listener Notifikasi Tidak Tersedia", &self.fmt_row_title, D2D_RECT_F { left: x + 16.0, top: y + 12.0, right: x + w - 16.0, bottom: y + 34.0 }, brush, DASH_WARN_TEXT);
                self.draw_text(
                    rt,
                    err,
                    &self.fmt_row_sub_wrap,
                    D2D_RECT_F { left: x + 16.0, top: y + 36.0, right: x + w - 16.0, bottom: y + 72.0 },
                    brush,
                    DASH_WARN_TEXT,
                );
                let btn_y = y + 74.0;
                self.draw_button_pill(rt, brush, D2D_RECT_F { left: x + 16.0, top: btn_y, right: x + 144.0, bottom: btn_y + 28.0 }, "Cek Ulang Izin", true, DashAction::RefreshNotificationAccess);
            }
        }
        y += status_h + 14.0;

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

        let ign_h = 98.0;
        self.draw_card_box(rt, brush, x, y, w, ign_h);
        self.draw_text(rt, "Filter Aplikasi Notifikasi yang Diabaikan", &self.fmt_row_title, D2D_RECT_F { left: x + 16.0, top: y + 12.0, right: x + w - 16.0, bottom: y + 32.0 }, brush, DASH_INK);
        self.draw_text(rt, "Pisahkan dengan koma, contoh: Microsoft.Windows.Photos", &self.fmt_row_sub, D2D_RECT_F { left: x + 16.0, top: y + 32.0, right: x + w - 16.0, bottom: y + 50.0 }, brush, DASH_INK_SECONDARY);

        let edit_box = D2D_RECT_F { left: x + 16.0, top: y + 56.0, right: x + w - 134.0, bottom: y + 86.0 };
        let val = self.notif_ignore_text.clone();
        self.draw_text_input(rt, brush, edit_box, InputField::NotifIgnore, &val, "Contoh: Photos, Snipping Tool");

        let save_btn = D2D_RECT_F { left: x + w - 122.0, top: y + 56.0, right: x + w - 16.0, bottom: y + 86.0 };
        self.draw_button_pill(rt, brush, save_btn, "Simpan Filter", true, DashAction::SaveNotifIgnore);
        y += ign_h + 12.0;

        self.draw_status_note(rt, brush, x, y, w)
    }

    unsafe fn draw_page_guide(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, x: f32, mut y: f32, w: f32) -> f32 {
        self.draw_heading(rt, brush, "Panduan", x, y, w);
        y += 42.0;

        let upd_h = 72.0;
        self.draw_card_box(rt, brush, x, y, w, upd_h);
        let cur_ver = updater::current_version();
        let (upd_sub, upd_color, btn_label, btn_primary, btn_action) = match &self.update_state {
            UpdateState::Idle => (
                format!("Versi terpasang: v{cur_ver}. Cek rilis terbaru di GitHub."),
                DASH_INK_SECONDARY,
                "Cek Update",
                false,
                DashAction::CheckUpdate,
            ),
            UpdateState::Checking => (
                format!("Memeriksa pembaruan untuk v{cur_ver}..."),
                DASH_INK_SECONDARY,
                "Memeriksa...",
                false,
                DashAction::CheckUpdate,
            ),
            UpdateState::UpToDate => (
                format!("Lily-Land sudah versi terbaru (v{cur_ver})."),
                DASH_SUCCESS,
                "Cek Lagi",
                false,
                DashAction::CheckUpdate,
            ),
            UpdateState::Available(info) => (
                format!("Tersedia v{} (terpasang: v{cur_ver}). Siap diunduh & dipasang.", info.version),
                DASH_PRIMARY,
                "Unduh & Install",
                true,
                DashAction::InstallUpdate,
            ),
            UpdateState::Downloading(ver) => (
                format!("Mengunduh & memverifikasi SHA-256 v{ver}..."),
                DASH_INK_SECONDARY,
                "Mengunduh...",
                false,
                DashAction::InstallUpdate,
            ),
            UpdateState::ReadyToInstall { version, .. } => (
                format!("Installer v{version} terverifikasi dan siap dijalankan."),
                DASH_SUCCESS,
                "Jalankan Setup",
                true,
                DashAction::InstallUpdate,
            ),
            UpdateState::Error(err) => (
                err.clone(),
                DASH_ERROR_TEXT,
                "Coba Lagi",
                false,
                DashAction::CheckUpdate,
            ),
        };
        self.draw_text(rt, "Pembaruan Aplikasi", &self.fmt_row_title, D2D_RECT_F { left: x + 16.0, top: y + 12.0, right: x + w - 166.0, bottom: y + 34.0 }, brush, DASH_INK);
        self.draw_text(rt, &upd_sub, &self.fmt_row_sub, D2D_RECT_F { left: x + 16.0, top: y + 35.0, right: x + w - 166.0, bottom: y + 58.0 }, brush, upd_color);
        let upd_btn = D2D_RECT_F { left: x + w - 154.0, top: y + 20.0, right: x + w - 16.0, bottom: y + 52.0 };
        self.draw_button_pill(rt, brush, upd_btn, btn_label, btn_primary, btn_action);
        y += upd_h + 12.0;

        let items = [
            ("Buka Otomatis & Pintasan", "Arahkan kursor ke Island untuk langsung membuka Kalender (atau Musik saat lagu diputar). Tekan Win+Alt+I untuk toggle manual, Tab untuk berpindah tombol, Enter atau Space untuk memilih, dan Esc untuk menutup."),
            ("Navigasi Ikon & Tab Musik Dinamis", "Gunakan bar ikon di bawah Island untuk berpindah Kalender, Sholat, Fokus, Cuaca, Notifikasi, dan Kontrol. Tab Musik muncul otomatis di paling kiri hanya saat ada media yang sedang diputar."),
            ("Tugas Kalender & Timer Fokus", "Di tab Kalender, klik tanggal lalu ketik di kotak Tambah tugas dan tekan Enter (tersimpan lokal di tasks.json). Di tab Fokus, pilih durasi 15m/25m/45m/50m lalu Mulai; sisa waktu tampil di pill."),
            ("Tombol Mic Otomatis saat Call", "Saat Zoom, WhatsApp, Discord, Teams, atau browser memakai mikrofon, tombol bulat Mic muncul di sebelah kanan Island untuk bisukan/nyalakan mikrofon tanpa mengganggu tab."),
            ("Anti-Salah Klik & Area Aman Bawah", "Area di luar bentuk pill selalu tembus klik langsung ke aplikasi di bawahnya. Saat Island terbuka, ada jarak aman ekstra di sekitar tepi bawah agar tidak langsung tertutup ketika kursor turun sedikit."),
            ("Meredam Banner Ganda Windows", "Setelah Sparse Package aktif, buka Windows Settings > System > Notifications, lalu matikan Show notification banners hanya untuk aplikasi yang ingin tampil di Lily-Land."),
        ];
        for (title, body) in items {
            let ch = 82.0;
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
        y + cfg_card_h + 12.0
    }

    unsafe fn draw_text_input(
        &mut self,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        rect: D2D_RECT_F,
        field: InputField,
        value: &str,
        placeholder: &str,
    ) {
        let focused = self.active_input == Some(field);
        let rr = D2D1_ROUNDED_RECT { rect, radiusX: 12.0, radiusY: 12.0 };
        brush.SetColor(&color(DASH_CARD, 1.0));
        rt.FillRoundedRectangle(&rr, brush);
        brush.SetColor(&color(if focused { DASH_PRIMARY } else { DASH_CONTROL_BORDER }, 1.0));
        rt.DrawRoundedRectangle(&rr, brush, if focused { 2.0 } else { 1.0 }, None);

        let text_rect = inset(rect, 10.0, 0.0);
        if value.is_empty() && !focused {
            self.draw_text(rt, placeholder, &self.fmt_row_sub, text_rect, brush, DASH_INK_SECONDARY);
        } else {
            let shown = if focused { format!("{value}|") } else { value.to_string() };
            self.draw_text(rt, &shown, &self.fmt_row_sub, text_rect, brush, DASH_INK);
        }

        self.hits.push(HitItem {
            rect,
            action: DashAction::FocusInput(field),
            is_sidebar: false,
            is_text: true,
        });
    }

    unsafe fn draw_heading(&self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, text: &str, x: f32, y: f32, w: f32) {
        self.draw_text(rt, text, &self.fmt_title, D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + 34.0 }, brush, DASH_INK);
    }

    unsafe fn draw_card_box(&self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, x: f32, y: f32, w: f32, h: f32) {
        let rr = D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }, radiusX: 14.0, radiusY: 14.0 };
        brush.SetColor(&color(DASH_CARD, 1.0));
        rt.FillRoundedRectangle(&rr, brush);
        brush.SetColor(&color(DASH_BORDER, 1.0));
        rt.DrawRoundedRectangle(&rr, brush, 1.0, None);
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_toggle_row(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, x: f32, y: f32, w: f32, h: f32, title: &str, sub: &str, on: bool, action: DashAction) {
        let mid = y + h * 0.5;
        self.draw_text(rt, title, &self.fmt_row_title, D2D_RECT_F { left: x + 16.0, top: y + 5.0, right: x + w - 72.0, bottom: mid + 2.0 }, brush, DASH_INK);
        self.draw_text(rt, sub, &self.fmt_row_sub, D2D_RECT_F { left: x + 16.0, top: mid - 1.0, right: x + w - 72.0, bottom: y + h - 5.0 }, brush, DASH_INK_SECONDARY);

        let tw = 40.0;
        let th = 22.0;
        let tx = x + w - 16.0 - tw;
        let ty = y + (h - th) * 0.5;
        let track = D2D_RECT_F { left: tx, top: ty, right: tx + tw, bottom: ty + th };
        let rr = D2D1_ROUNDED_RECT { rect: track, radiusX: 11.0, radiusY: 11.0 };

        if on {
            brush.SetColor(&color(DASH_PRIMARY, 1.0));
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
        self.hits.push(HitItem { rect: D2D_RECT_F { left: tx - 8.0, top: y + 4.0, right: x + w - 8.0, bottom: y + h - 4.0 }, action, is_sidebar: false, is_text: false });
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_segmented_row(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, x: f32, y: f32, w: f32, h: f32, title: &str, sub: &str, options: &[(&str, DashAction)], active_idx: usize) {
        let seg_w = 220.0;
        let seg_h = 30.0;
        let sx = x + w - 16.0 - seg_w;
        let sy = y + (h - seg_h) * 0.5;
        self.draw_text(rt, title, &self.fmt_row_title, D2D_RECT_F { left: x + 16.0, top: y + 8.0, right: sx - 12.0, bottom: y + 29.0 }, brush, DASH_INK);
        self.draw_text(rt, sub, &self.fmt_row_sub, D2D_RECT_F { left: x + 16.0, top: y + 28.0, right: sx - 12.0, bottom: y + h - 8.0 }, brush, DASH_INK_SECONDARY);

        let track = D2D_RECT_F { left: sx, top: sy, right: sx + seg_w, bottom: sy + seg_h };
        brush.SetColor(&color(DASH_SIDEBAR, 1.0));
        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: track, radiusX: 15.0, radiusY: 15.0 }, brush);

        let n = options.len().max(1) as f32;
        let cell_w = (seg_w - 6.0) / n;
        for (i, (lbl, act)) in options.iter().enumerate() {
            let r = D2D_RECT_F { left: sx + 3.0 + i as f32 * cell_w, top: sy + 3.0, right: sx + 3.0 + (i + 1) as f32 * cell_w, bottom: sy + seg_h - 3.0 };
            let is_act = i == active_idx;
            if is_act {
                brush.SetColor(&color(DASH_CARD, 1.0));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: 12.0, radiusY: 12.0 }, brush);
                brush.SetColor(&color(DASH_BORDER, 1.0));
                rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: 12.0, radiusY: 12.0 }, brush, 1.0, None);
            }
            self.draw_text(rt, lbl, &self.fmt_small_center, r, brush, if is_act { DASH_PRIMARY } else { DASH_INK_SECONDARY });
            self.hits.push(HitItem { rect: r, action: act.clone(), is_sidebar: false, is_text: false });
        }
    }

    unsafe fn draw_button_pill(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, rect: D2D_RECT_F, label: &str, primary: bool, action: DashAction) {
        let rad = (rect.bottom - rect.top) * 0.5;
        let rr = D2D1_ROUNDED_RECT { rect, radiusX: rad, radiusY: rad };
        brush.SetColor(&color(if primary { DASH_PRIMARY } else { DASH_CARD }, 1.0));
        rt.FillRoundedRectangle(&rr, brush);
        if !primary {
            brush.SetColor(&color(DASH_CONTROL_BORDER, 1.0));
            rt.DrawRoundedRectangle(&rr, brush, 1.0, None);
        }
        self.draw_text(rt, label, &self.fmt_btn_center, rect, brush, if primary { DASH_INK_ON_DARK } else { DASH_INK });
        self.hits.push(HitItem { rect, action, is_sidebar: false, is_text: false });
    }

    unsafe fn draw_status_note(&self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, x: f32, y: f32, w: f32) -> f32 {
        if let Some((msg, is_err)) = &self.status_note {
            self.draw_text(rt, msg, &self.fmt_meta, D2D_RECT_F { left: x + 4.0, top: y, right: x + w, bottom: y + 22.0 }, brush, if *is_err { DASH_ERROR_TEXT } else { DASH_SUCCESS });
            return y + 24.0;
        }
        y
    }

    unsafe fn draw_text(&self, rt: &ID2D1RenderTarget, text: &str, fmt: &IDWriteTextFormat, rect: D2D_RECT_F, brush: &ID2D1SolidColorBrush, hex: u32) {
        let w: Vec<u16> = text.encode_utf16().collect();
        brush.SetColor(&color(hex, 1.0));
        rt.DrawText(&w, fmt, &rect, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, Default::default());
    }

    unsafe fn draw_tabular_text(&self, rt: &ID2D1RenderTarget, text: &str, fmt: &IDWriteTextFormat, rect: D2D_RECT_F, brush: &ID2D1SolidColorBrush, hex: u32) {
        let w: Vec<u16> = text.encode_utf16().collect();
        if let Ok(layout) = self.dwrite_factory.CreateTextLayout(&w, fmt, (rect.right - rect.left).max(1.0), (rect.bottom - rect.top).max(1.0)) {
            if let Ok(typo) = self.dwrite_factory.CreateTypography() {
                let _ = typo.AddFontFeature(DWRITE_FONT_FEATURE { nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, parameter: 1 });
                let _ = layout.SetTypography(&typo, DWRITE_TEXT_RANGE { startPosition: 0, length: w.len() as u32 });
            }
            brush.SetColor(&color(hex, 1.0));
            rt.DrawTextLayout(D2D_POINT_2F { x: rect.left, y: rect.top }, &layout, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        } else {
            self.draw_text(rt, text, fmt, rect, brush, hex);
        }
    }
}

unsafe fn draw_nav_icon(rt: &ID2D1RenderTarget, page: DashPage, x: f32, cy: f32, brush: &ID2D1SolidColorBrush, hex: u32) {
    brush.SetColor(&color(hex, 1.0));
    match page {
        DashPage::DynamicIsland => {
            rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: x, top: cy - 4.5, right: x + 15.0, bottom: cy + 4.5 }, radiusX: 4.5, radiusY: 4.5 }, brush, 1.5, None);
            rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: x + 4.5, y: cy }, radiusX: 1.4, radiusY: 1.4 }, brush);
        }
        DashPage::Dock => {
            rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: x, top: cy - 1.0, right: x + 15.0, bottom: cy + 5.5 }, radiusX: 3.0, radiusY: 3.0 }, brush, 1.4, None);
            rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: x + 4.0, y: cy + 2.2 }, radiusX: 1.3, radiusY: 1.3 }, brush);
            rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: x + 7.5, y: cy + 2.2 }, radiusX: 1.3, radiusY: 1.3 }, brush);
            rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: x + 11.0, y: cy + 2.2 }, radiusX: 1.3, radiusY: 1.3 }, brush);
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
            rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: x + 2.5, top: cy - 5.5, right: x + 12.5, bottom: cy + 3.5 }, radiusX: 4.5, radiusY: 4.5 }, brush, 1.4, None);
            rt.DrawLine(D2D_POINT_2F { x: x + 1.0, y: cy + 3.5 }, D2D_POINT_2F { x: x + 14.0, y: cy + 3.5 }, brush, 1.4, None);
            rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: x + 7.5, y: cy + 5.8 }, radiusX: 1.5, radiusY: 1.5 }, brush);
        }
        DashPage::Guide => {
            rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: x + 2.0, top: cy - 6.5, right: x + 13.0, bottom: cy + 6.5 }, radiusX: 2.0, radiusY: 2.0 }, brush, 1.4, None);
            rt.DrawLine(D2D_POINT_2F { x: x + 4.8, y: cy - 2.5 }, D2D_POINT_2F { x: x + 10.2, y: cy - 2.5 }, brush, 1.2, None);
            rt.DrawLine(D2D_POINT_2F { x: x + 4.8, y: cy + 0.8 }, D2D_POINT_2F { x: x + 10.2, y: cy + 0.8 }, brush, 1.2, None);
            rt.DrawLine(D2D_POINT_2F { x: x + 4.8, y: cy + 4.0 }, D2D_POINT_2F { x: x + 8.5, y: cy + 4.0 }, brush, 1.2, None);
        }
    }
}

fn hit_test(hits: &[HitItem], lx: f32, ly: f32) -> Option<usize> {
    hits.iter().enumerate().rev().find_map(|(i, h)| {
        if !h.is_sidebar && lx <= SIDEBAR_W {
            return None;
        }
        pt_in_rect(lx, ly, h.rect).then_some(i)
    })
}

unsafe extern "system" fn dash_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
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
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as f32;
            let suggested = lparam.0 as *const RECT;
            let rect = if !suggested.is_null() {
                Some(*suggested)
            } else {
                None
            };
            DASH_STATE.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(s) = b.as_mut() {
                        if new_dpi >= 48.0 {
                            s.scale = new_dpi / 96.0;
                            s.brand_bitmap = None;
                            s.rt = None;
                        }
                    }
                }
            });
            // Run SetWindowPos after dropping DASH_STATE so synchronous WM_SIZE resizes and repaints.
            if let Some(r) = rect {
                let _ = SetWindowPos(
                    hwnd,
                    HWND::default(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | windows::Win32::UI::WindowsAndMessaging::SWP_NOACTIVATE,
                );
            }
            return LRESULT(0);
        }
        WM_SETCURSOR => {
            // Preserve native resize cursors on window borders and titlebar.
            if (lparam.0 & 0xFFFF) as u32 != HTCLIENT {
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = ScreenToClient(hwnd, &mut pt);
            let hit_kind = DASH_STATE.with(|c| {
                let Ok(b) = c.try_borrow() else { return None };
                let Some(s) = b.as_ref() else { return None };
                let lx = pt.x as f32 / s.scale;
                let ly = pt.y as f32 / s.scale;
                hit_test(&s.hits, lx, ly).map(|i| s.hits[i].is_text)
            });
            let cur_id = match hit_kind {
                Some(true) => IDC_IBEAM,
                Some(false) => IDC_HAND,
                None => IDC_ARROW,
            };
            if let Ok(cur) = LoadCursorW(None, cur_id) {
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
                        let next_hover = hit_test(&s.hits, lx, ly).filter(|&i| s.hits[i].is_sidebar);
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
            let pending_shell = DASH_STATE.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(s) = b.as_mut() {
                        let lx = px / s.scale;
                        let ly = py / s.scale;
                        let act = hit_test(&s.hits, lx, ly).map(|i| s.hits[i].action.clone());
                        s.focused_idx = None;
                        let out = match act {
                            Some(a) => {
                                let keep_input = matches!(
                                    a,
                                    DashAction::FocusInput(_)
                                        | DashAction::SearchCity
                                        | DashAction::SaveMediaIgnore
                                        | DashAction::SaveNotifIgnore
                                );
                                if !keep_input {
                                    s.active_input = None;
                                }
                                s.run_action(a)
                            }
                            None => {
                                s.active_input = None;
                                None
                            }
                        };
                        s.paint();
                        return out;
                    }
                }
                None
            });
            if let Some(target) = pending_shell {
                open_shell_target(hwnd, &target);
            }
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
        WM_CHAR => {
            let code = wparam.0 as u32;
            let pending_shell = DASH_STATE.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(s) = b.as_mut() {
                        let Some(field) = s.active_input else {
                            return None;
                        };
                        if code == 0x16 {
                            // Ctrl+V paste
                            if let Some(clip) = read_clipboard_text(hwnd) {
                                append_sanitized_paste(s.input_buffer_mut(field), &clip);
                                s.paint();
                            }
                            return None;
                        }
                        if let Some(ch) = char::from_u32(code) {
                            let submit = apply_input_char(s.input_buffer_mut(field), ch);
                            let out = if submit {
                                s.submit_input(field)
                            } else {
                                None
                            };
                            s.paint();
                            return out;
                        }
                    }
                }
                None
            });
            if let Some(target) = pending_shell {
                open_shell_target(hwnd, &target);
            }
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            let shift = (GetKeyState(VK_SHIFT.0 as i32) as u16) & 0x8000 != 0;
            if vk == VK_ESCAPE.0 {
                let consumed = DASH_STATE.with(|c| {
                    if let Ok(mut b) = c.try_borrow_mut() {
                        if let Some(s) = b.as_mut() {
                            if s.active_input.take().is_some() {
                                s.paint();
                                return true;
                            }
                        }
                    }
                    false
                });
                if !consumed {
                    let _ = DestroyWindow(hwnd);
                }
                return LRESULT(0);
            }
            let pending_shell = DASH_STATE.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(s) = b.as_mut() {
                        if s.active_input.is_some() {
                            if vk == VK_TAB.0 {
                                s.active_input = None;
                                s.paint();
                            }
                            return None;
                        }
                        if vk == VK_TAB.0 && !s.hits.is_empty() {
                            let n = s.hits.len() as isize;
                            let cur = s.focused_idx.map(|i| i as isize).unwrap_or(-1);
                            let next = (cur + if shift { -1 } else { 1 }).rem_euclid(n) as usize;
                            s.focused_idx = Some(next);
                            s.paint();
                        } else if vk == VK_RETURN.0 || vk == VK_SPACE.0 {
                            if let Some(fi) = s.focused_idx {
                                if let Some(act) = s.hits.get(fi).map(|h| h.action.clone()) {
                                    let out = s.run_action(act);
                                    s.paint();
                                    return out;
                                }
                            }
                        }
                    }
                }
                None
            });
            if let Some(target) = pending_shell {
                open_shell_target(hwnd, &target);
            }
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
        WM_DASH_UPDATE_CHECK => {
            let ptr = lparam.0 as *mut Result<Option<ReleaseInfo>, String>;
            if !ptr.is_null() {
                let res = *Box::from_raw(ptr);
                DASH_STATE.with(|c| {
                    if let Ok(mut b) = c.try_borrow_mut() {
                        if let Some(s) = b.as_mut() {
                            s.update_state = match res {
                                Ok(Some(info)) => UpdateState::Available(info),
                                Ok(None) => UpdateState::UpToDate,
                                Err(err) => UpdateState::Error(err),
                            };
                            s.paint();
                        }
                    }
                });
            }
            return LRESULT(0);
        }
        WM_DASH_UPDATE_DOWNLOAD => {
            let ptr = lparam.0 as *mut (String, Result<std::path::PathBuf, String>);
            if !ptr.is_null() {
                let (version, res) = *Box::from_raw(ptr);
                let pending_shell = DASH_STATE.with(|c| {
                    if let Ok(mut b) = c.try_borrow_mut() {
                        if let Some(s) = b.as_mut() {
                            let launch = match res {
                                Ok(path) => {
                                    let p = path.to_string_lossy().into_owned();
                                    s.update_state = UpdateState::ReadyToInstall { version, path };
                                    Some(p)
                                }
                                Err(err) => {
                                    s.update_state = UpdateState::Error(err);
                                    None
                                }
                            };
                            s.paint();
                            return launch;
                        }
                    }
                    None
                });
                if let Some(target) = pending_shell {
                    open_shell_target(hwnd, &target);
                }
            }
            return LRESULT(0);
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            return LRESULT(0);
        }
        WM_DESTROY => {
            DASH_STATE.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(mut s) = b.take() {
                        s.brand_bitmap = None;
                        s.rt = None;
                        if !s.small_icon.0.is_null() {
                            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyIcon(s.small_icon);
                        }
                        if !s.big_icon.0.is_null() {
                            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyIcon(s.big_icon);
                        }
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
            if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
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
        assert!(ratio(DASH_PRIMARY, DASH_CARD) >= 4.5);
        assert!(ratio(DASH_PRIMARY, DASH_TINT) >= 4.5);
        assert!(ratio(DASH_INK_ON_DARK, DASH_PRIMARY) >= 4.5);
        assert!(ratio(DASH_SUCCESS, DASH_CARD) >= 4.5);
        assert!(ratio(DASH_WARN_TEXT, DASH_WARN_BG) >= 4.5);
        assert!(ratio(DASH_ERROR_TEXT, DASH_CARD) >= 4.5);
        assert!(ratio(DASH_CONTROL_BORDER, DASH_CARD) >= 3.0);
        assert!(ratio(DASH_CONTROL_BORDER, DASH_BG) >= 3.0);
        assert!(ratio(DASH_CONTROL_BORDER, DASH_SIDEBAR) >= 3.0);
    }

    #[test]
    fn text_input_handles_typing_backspace_paste_cap_and_enter() {
        let mut buf = String::new();
        assert!(!apply_input_char(&mut buf, 'B'));
        assert!(!apply_input_char(&mut buf, 'a'));
        assert!(!apply_input_char(&mut buf, 'n'));
        assert!(!apply_input_char(&mut buf, '\x08'));
        assert_eq!(buf, "Ba");
        append_sanitized_paste(&mut buf, "ndung\r\nextra");
        assert_eq!(buf, "Bandung");
        assert!(apply_input_char(&mut buf, '\r'));

        let long = "a".repeat(MAX_INPUT_CHARS + 20);
        buf.clear();
        append_sanitized_paste(&mut buf, &long);
        assert_eq!(buf.chars().count(), MAX_INPUT_CHARS);
        assert!(!apply_input_char(&mut buf, 'z'));
        assert_eq!(buf.chars().count(), MAX_INPUT_CHARS);
    }
}
