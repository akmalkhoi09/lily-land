use super::dcomp::DCompContext;
use super::renderer::{
    color, inset, ACCENT_AMBER, BORDER_GLASS_RIM, BORDER_GLASS_RIM_ALPHA,
    BORDER_GLASS_TOP_SHEEN_ALPHA, BORDER_HAIRLINE, SURFACE_BASE, SURFACE_ELEVATED,
    SURFACE_GLASS_TINT, TEXT_ERROR, TEXT_MUTED, TEXT_PRIMARY,
};
use super::tray::{CMD_OPEN_SETTINGS, CMD_QUIT, CMD_RESTORE_TASKBAR};
use super::wide;
use crate::config::{config_path, AppConfig};
use crate::events::{AppEvent, ExpandedTab};
use crate::services::calendar::{id_month_short, id_weekday_short};
use crate::services::controls::{ControlCommand, ControlsSnapshot};
use crate::services::dock::{
    activate_or_minimize_app, close_app_windows, exe_key, extract_app_icon, focus_window,
    launch_app, restore_windows_taskbar, AppWindow, RunningApp,
};
use crate::state::dock::{
    status_pill_width, DockItem, DockItemLayout, DockState, DOCK_WIN_HEIGHT, START_MENU_KEY,
};
use chrono::{Datelike, Local};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
    D2D_SIZE_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1DeviceContext, ID2D1Factory1, ID2D1RenderTarget, ID2D1SolidColorBrush,
    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
    D2D1_SWEEP_DIRECTION_CLOCKWISE,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout, IDWriteTypography, DWRITE_FONT_FEATURE,
    DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, DWRITE_FONT_STRETCH_NORMAL,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_READING_DIRECTION_LEFT_TO_RIGHT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, CombineRgn, CreateRoundRectRgn, DeleteObject, ScreenToClient, SetWindowRgn,
    RGN_OR,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    GetCursorPos, GetSystemMetrics, IsWindowVisible, KillTimer, LoadCursorW, PostMessageW,
    PostQuitMessage, RegisterClassW, SetCursor, SetForegroundWindow, SetTimer, SetWindowPos,
    ShowWindow, TrackPopupMenu, CS_HREDRAW, CS_VREDRAW, HTCLIENT, HTTRANSPARENT, HWND_TOPMOST,
    IDC_ARROW, IDC_HAND, MF_SEPARATOR, MF_STRING, SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE,
    SW_HIDE, SW_SHOWNA, TPM_BOTTOMALIGN, TPM_CENTERALIGN, TPM_LEFTALIGN, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, WM_DESTROY, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST,
    WM_NULL, WM_RBUTTONUP, WM_SETCURSOR, WM_TIMER, WNDCLASSW, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const TIMER_DOCK_ANIM: usize = 20;
const CMD_DOCK_OPEN: usize = 2001;
const CMD_DOCK_PIN: usize = 2002;
const CMD_DOCK_CLOSE: usize = 2003;
const CMD_DOCK_WIN_BASE: usize = 2100;
const MAX_PICKER_WINDOWS: usize = 32;
const ACCENT_EMERALD: u32 = 0x34D399;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatusPart {
    TrayOverflow,
    Wifi,
    Bluetooth,
    Volume,
    Battery,
    Clock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NativePopupKind {
    QuickSettings,
    TrayOverflow,
}

type RgnBox = (i32, i32, i32, i32);

pub struct DockWindow {
    hwnd: HWND,
    scale: f32,
    win_w_dip: f32,
    dcomp: Option<DCompContext>,
    cached_brush: Option<ID2D1SolidColorBrush>,
    tabular_typo: Option<IDWriteTypography>,
    fmt_tooltip: IDWriteTextFormat,
    fmt_monogram: IDWriteTextFormat,
    fmt_clock: IDWriteTextFormat,
    fmt_date: IDWriteTextFormat,
    fmt_bat_pct: IDWriteTextFormat,
    // (cached bitmap, already tried with a live HWND)
    icon_cache: HashMap<String, (Option<ID2D1Bitmap>, bool)>,
    state: DockState,
    config: AppConfig,
    controls: ControlsSnapshot,
    running_apps: Vec<RunningApp>,
    foreground_exe: Option<String>,
    foreground_hwnd: Option<isize>,
    slim_context: bool,
    os_transparency: bool,
    os_reduced_motion: bool,
    app_tx: Sender<AppEvent>,

    last_bar_rect: D2D_RECT_F,
    last_status_rect: D2D_RECT_F,
    last_layouts: Vec<DockItemLayout>,
    status_hits: Vec<(D2D_RECT_F, StatusPart)>,
    hovered_status: Option<StatusPart>,
    last_rgn_key: Option<(RgnBox, RgnBox, Option<RgnBox>)>,
    last_backdrop_key: Option<(bool, RgnBox, RgnBox)>,
    last_frame_at: Instant,
    last_popup_seen: Option<(NativePopupKind, Instant)>,
    anim_timer_running: bool,
    hover_tracking: bool,
    window_shown: bool,
    leave_hide_ticks: u8,
}

thread_local! {
    static DOCK_CTX: RefCell<Option<DockWindow>> = const { RefCell::new(None) };
    static DOCK_CLASS_READY: RefCell<bool> = const { RefCell::new(false) };
}

fn make_text_fmt(
    dw: &IDWriteFactory,
    size: f32,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
) -> windows::core::Result<IDWriteTextFormat> {
    let fam = wide("Segoe UI Variable");
    let loc = wide("id-ID");
    unsafe {
        let fmt = dw.CreateTextFormat(
            PCWSTR(fam.as_ptr()),
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            PCWSTR(loc.as_ptr()),
        )?;
        let _ = fmt.SetTextAlignment(align);
        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        let _ = fmt.SetReadingDirection(DWRITE_READING_DIRECTION_LEFT_TO_RIGHT);
        Ok(fmt)
    }
}

fn truncate_title(title: &str, max_chars: usize) -> String {
    let trimmed = title.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let head: String = trimmed.chars().take(max_chars.saturating_sub(3)).collect();
    format!("{head}...")
}

fn rect_to_rgn_box(rect: D2D_RECT_F, scale: f32) -> RgnBox {
    (
        ((rect.left * scale).floor() as i32 - 2).max(0),
        ((rect.top * scale).floor() as i32 - 2).max(0),
        (rect.right * scale).ceil() as i32 + 2,
        (rect.bottom * scale).ceil() as i32 + 2,
    )
}

fn point_in_rect(x: f32, y: f32, r: D2D_RECT_F) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

pub fn init_dock(
    config: AppConfig,
    os_transparency: bool,
    os_reduced_motion: bool,
    app_tx: Sender<AppEvent>,
) -> Option<HWND> {
    let hinstance = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let class_name = wide("LilyLandDock");

    DOCK_CLASS_READY.with(|ready| {
        if !*ready.borrow() {
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(dock_wnd_proc),
                hInstance: hinstance.into(),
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
    let title = wide("Lily-Land Dock");
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            0,
            sh - DOCK_WIN_HEIGHT,
            sw.min(1440),
            DOCK_WIN_HEIGHT,
            None,
            None,
            hinstance,
            None,
        )
        .ok()?
    };

    let dpi = unsafe {
        let d = GetDpiForWindow(hwnd);
        if d == 0 { 96.0 } else { d as f32 }
    };
    let scale = dpi / 96.0;
    let win_w_dip = (sw as f32 / scale).min(1440.0).max(400.0);
    let phys_w = (win_w_dip * scale).round().max(1.0) as u32;
    let phys_h = (DOCK_WIN_HEIGHT as f32 * scale).round().max(1.0) as u32;
    let x = (sw - phys_w as i32) / 2;
    let y = sh - phys_h as i32;
    unsafe {
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, phys_w as i32, phys_h as i32, SWP_NOACTIVATE);
    }

    let dcomp = match DCompContext::new(hwnd, phys_w, phys_h, dpi) {
        Ok(ctx) => ctx,
        Err(_) => {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return None;
        }
    };
    let dw_f = &dcomp.dwrite_factory;
    let (Ok(fmt_tooltip), Ok(fmt_monogram), Ok(fmt_clock), Ok(fmt_date), Ok(fmt_bat_pct)) = (
        make_text_fmt(dw_f, 11.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER),
        make_text_fmt(dw_f, 18.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER),
        make_text_fmt(dw_f, 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER),
        make_text_fmt(dw_f, 9.5, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_CENTER),
        make_text_fmt(dw_f, 10.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING),
    ) else {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return None;
    };
    let tabular_typo = unsafe {
        dw_f.CreateTypography().ok().inspect(|t| {
            let _ = t.AddFontFeature(DWRITE_FONT_FEATURE {
                nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
                parameter: 1,
            });
        })
    };

    let mut state = DockState::new();
    state.sync_items(&config.dock.pinned_apps, &[], None, None);

    let mut dw = DockWindow {
        hwnd,
        scale,
        win_w_dip,
        dcomp: Some(dcomp),
        cached_brush: None,
        tabular_typo,
        fmt_tooltip,
        fmt_monogram,
        fmt_clock,
        fmt_date,
        fmt_bat_pct,
        icon_cache: HashMap::new(),
        state,
        config,
        controls: ControlsSnapshot::default(),
        running_apps: Vec::new(),
        foreground_exe: None,
        foreground_hwnd: None,
        slim_context: false,
        os_transparency,
        os_reduced_motion,
        app_tx,
        last_bar_rect: D2D_RECT_F::default(),
        last_status_rect: D2D_RECT_F::default(),
        last_layouts: Vec::new(),
        status_hits: Vec::new(),
        hovered_status: None,
        last_rgn_key: None,
        last_backdrop_key: None,
        last_frame_at: Instant::now(),
        last_popup_seen: None,
        anim_timer_running: false,
        hover_tracking: false,
        window_shown: false,
        leave_hide_ticks: 0,
    };
    dw.render_now();

    DOCK_CTX.with(|cell| {
        *cell.borrow_mut() = Some(dw);
    });
    Some(hwnd)
}

pub fn shutdown_dock() {
    DOCK_CTX.with(|cell| {
        if let Some(dw) = cell.borrow_mut().take() {
            unsafe {
                let _ = DestroyWindow(dw.hwnd);
            }
        }
    });
}

pub fn update_apps(
    apps: Vec<RunningApp>,
    foreground_exe: Option<String>,
    foreground_hwnd: Option<isize>,
) {
    DOCK_CTX.with(|cell| {
        if let Ok(mut b) = cell.try_borrow_mut() {
            if let Some(dw) = b.as_mut() {
                dw.running_apps = apps;
                dw.foreground_exe = foreground_exe;
                dw.foreground_hwnd = foreground_hwnd;
                dw.state.sync_items(
                    &dw.config.dock.pinned_apps,
                    &dw.running_apps,
                    dw.foreground_exe.as_deref(),
                    dw.foreground_hwnd,
                );
                dw.icon_cache
                    .retain(|k, _| dw.state.items.iter().any(|it| &it.exe_key == k));
                dw.render_now();
            }
        }
    });
}

pub fn update_controls(controls: ControlsSnapshot) {
    DOCK_CTX.with(|cell| {
        if let Ok(mut b) = cell.try_borrow_mut() {
            if let Some(dw) = b.as_mut() {
                dw.controls = controls;
                dw.render_now();
            }
        }
    });
}

pub fn redraw_if_visible() {
    DOCK_CTX.with(|cell| {
        if let Ok(mut b) = cell.try_borrow_mut() {
            if let Some(dw) = b.as_mut() {
                if dw.window_shown {
                    dw.render_now();
                }
            }
        }
    });
}

pub fn update_config(config: AppConfig, os_transparency: bool, os_reduced_motion: bool) {
    DOCK_CTX.with(|cell| {
        if let Ok(mut b) = cell.try_borrow_mut() {
            if let Some(dw) = b.as_mut() {
                dw.os_transparency = os_transparency;
                dw.os_reduced_motion = os_reduced_motion;
                dw.config = config;
                dw.state.sync_items(
                    &dw.config.dock.pinned_apps,
                    &dw.running_apps,
                    dw.foreground_exe.as_deref(),
                    dw.foreground_hwnd,
                );
                dw.icon_cache
                    .retain(|k, _| dw.state.items.iter().any(|it| &it.exe_key == k));
                dw.state.sync_reveal_target(&dw.config.dock, dw.slim_context);
                dw.render_now();
            }
        }
    });
}

pub fn update_fullscreen(fullscreen: bool) {
    DOCK_CTX.with(|cell| {
        if let Ok(mut b) = cell.try_borrow_mut() {
            if let Some(dw) = b.as_mut() {
                dw.state.fullscreen_hidden = fullscreen;
                dw.state.sync_reveal_target(&dw.config.dock, dw.slim_context);
                dw.render_now();
            }
        }
    });
}

pub fn update_slim_context(slim: bool) {
    DOCK_CTX.with(|cell| {
        if let Ok(mut b) = cell.try_borrow_mut() {
            if let Some(dw) = b.as_mut() {
                dw.slim_context = slim;
                if !slim {
                    dw.state.edge_revealed = false;
                }
                dw.state.sync_reveal_target(&dw.config.dock, dw.slim_context);
                dw.render_now();
            }
        }
    });
}

/// Poll bottom screen edge while auto-hidden so moving to the bottom 3px reveals the Dock.
pub fn poll_edge_reveal() {
    DOCK_CTX.with(|cell| {
        if let Ok(mut b) = cell.try_borrow_mut() {
            if let Some(dw) = b.as_mut() {
                let open_popup = foreground_native_popup();
                if let Some(kind) = open_popup {
                    dw.last_popup_seen = Some((kind, Instant::now()));
                }
                if !dw.config.dock.enabled
                    || dw.state.fullscreen_hidden
                    || !dw.config.dock.auto_hide_on_maximized
                    || !dw.slim_context
                {
                    return;
                }
                let mut pt = POINT::default();
                unsafe {
                    if GetCursorPos(&mut pt).is_err() {
                        return;
                    }
                }
                let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
                let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
                if !dw.state.edge_revealed {
                    if pt.x >= 0 && pt.x < sw && pt.y >= sh - 3 {
                        dw.state.edge_revealed = true;
                        dw.leave_hide_ticks = 0;
                        dw.state.sync_reveal_target(&dw.config.dock, dw.slim_context);
                        dw.render_now();
                    }
                } else {
                    if open_popup.is_some() {
                        dw.leave_hide_ticks = 0;
                        return;
                    }
                    let mut client = pt;
                    unsafe {
                        let _ = ScreenToClient(dw.hwnd, &mut client);
                    }
                    let ly = client.y as f32 / dw.scale;
                    if ly < dw.last_bar_rect.top - 44.0 {
                        dw.leave_hide_ticks = dw.leave_hide_ticks.saturating_add(1);
                        if dw.leave_hide_ticks >= 3 {
                            dw.leave_hide_ticks = 0;
                            dw.state.edge_revealed = false;
                            dw.state.hover_x = None;
                            dw.state.hovered_index = None;
                            dw.hovered_status = None;
                            dw.state.sync_reveal_target(&dw.config.dock, dw.slim_context);
                            dw.render_now();
                        }
                    } else {
                        dw.leave_hide_ticks = 0;
                    }
                }
            }
        }
    });
}

impl DockWindow {
    fn reduced_motion(&self) -> bool {
        self.config
            .island
            .reduced_motion
            .unwrap_or(self.os_reduced_motion)
    }

    fn invalidate_gpu(&mut self) {
        self.cached_brush = None;
        self.icon_cache.clear();
        self.last_backdrop_key = None;
    }

    fn recreate_dcomp(&mut self) {
        self.invalidate_gpu();
        self.dcomp = None;
        let phys_w = (self.win_w_dip * self.scale).round().max(1.0) as u32;
        let phys_h = (DOCK_WIN_HEIGHT as f32 * self.scale).round().max(1.0) as u32;
        self.dcomp = DCompContext::new(self.hwnd, phys_w, phys_h, self.scale * 96.0).ok();
    }

    fn reposition(&mut self) {
        let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
        let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
        self.win_w_dip = (sw as f32 / self.scale).min(1440.0).max(400.0);
        let phys_w = (self.win_w_dip * self.scale).round().max(1.0) as i32;
        let phys_h = (DOCK_WIN_HEIGHT as f32 * self.scale).round().max(1.0) as i32;
        let x = (sw - phys_w) / 2;
        let y = sh - phys_h;
        unsafe {
            let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, x, y, phys_w, phys_h, SWP_NOACTIVATE);
        }
        self.last_rgn_key = None;
        self.last_backdrop_key = None;
    }

    fn sync_anim_timer(&mut self, moving: bool) {
        if moving && !self.anim_timer_running {
            self.last_frame_at = Instant::now();
            unsafe {
                SetTimer(self.hwnd, TIMER_DOCK_ANIM, 16, None);
            }
            self.anim_timer_running = true;
        } else if !moving && self.anim_timer_running {
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_DOCK_ANIM);
            }
            self.anim_timer_running = false;
        }
    }

    fn ensure_icon(&mut self, ctx: &ID2D1RenderTarget, item: &DockItem) -> Option<ID2D1Bitmap> {
        if is_macos_builtin_icon(&item.exe_key) {
            return None;
        }
        let sample_hwnd = item.windows.first().map(|w| w.hwnd);
        if let Some((cached, tried_hwnd)) = self.icon_cache.get(&item.exe_key) {
            if cached.is_some() || *tried_hwnd || sample_hwnd.is_none() {
                return cached.clone();
            }
        }
        let bmp = extract_app_icon(&item.exe_path, sample_hwnd).and_then(|icon| {
            let props = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            let size = D2D_SIZE_U {
                width: icon.width,
                height: icon.height,
            };
            unsafe {
                ctx.CreateBitmap(size, Some(icon.bgra.as_ptr() as *const _), icon.width * 4, &props)
                    .ok()
            }
        });
        self.icon_cache
            .insert(item.exe_key.clone(), (bmp.clone(), sample_hwnd.is_some()));
        bmp
    }

    unsafe fn draw_tabular(
        &self,
        ctx: &ID2D1DeviceContext,
        dw_f: &IDWriteFactory,
        text: &str,
        fmt: &IDWriteTextFormat,
        rect: D2D_RECT_F,
        brush: &ID2D1SolidColorBrush,
        hex: u32,
        alpha: f32,
    ) {
        brush.SetColor(&color(hex, alpha));
        let w: Vec<u16> = text.encode_utf16().collect();
        let rw = (rect.right - rect.left).max(1.0);
        let rh = (rect.bottom - rect.top).max(1.0);
        if let Some(typo) = &self.tabular_typo {
            if let Ok(layout) = dw_f.CreateTextLayout(&w, fmt, rw, rh) {
                let range = windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_RANGE {
                    startPosition: 0,
                    length: w.len() as u32,
                };
                let _ = IDWriteTextLayout::SetTypography(&layout, typo, range);
                ctx.DrawTextLayout(
                    D2D_POINT_2F {
                        x: rect.left,
                        y: rect.top,
                    },
                    &layout,
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
                return;
            }
        }
        ctx.DrawText(
            &w,
            fmt,
            &rect,
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            Default::default(),
        );
    }

    unsafe fn draw_glass_shell(
        &self,
        ctx: &ID2D1DeviceContext,
        brush: &ID2D1SolidColorBrush,
        rect: D2D_RECT_F,
        radius: f32,
        glass_active: bool,
    ) {
        let (shell_hex, shell_alpha) = if glass_active {
            (SURFACE_GLASS_TINT, 0.72)
        } else {
            (SURFACE_BASE, 0.97)
        };
        brush.SetColor(&color(shell_hex, shell_alpha));
        let rr = D2D1_ROUNDED_RECT {
            rect,
            radiusX: radius,
            radiusY: radius,
        };
        ctx.FillRoundedRectangle(&rr, brush);
        if glass_active {
            let ir = inset(rect, 0.5, 0.5);
            brush.SetColor(&color(BORDER_GLASS_RIM, BORDER_GLASS_RIM_ALPHA));
            ctx.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: ir,
                    radiusX: radius - 0.5,
                    radiusY: radius - 0.5,
                },
                brush,
                1.0,
                None,
            );
            if rect.right - rect.left > radius * 2.0 + 4.0 {
                brush.SetColor(&color(BORDER_GLASS_RIM, BORDER_GLASS_TOP_SHEEN_ALPHA));
                ctx.DrawLine(
                    D2D_POINT_2F {
                        x: rect.left + radius,
                        y: rect.top + 1.0,
                    },
                    D2D_POINT_2F {
                        x: rect.right - radius,
                        y: rect.top + 1.0,
                    },
                    brush,
                    1.0,
                    None,
                );
            }
        } else {
            brush.SetColor(&color(BORDER_HAIRLINE, 1.0));
            ctx.DrawRoundedRectangle(&rr, brush, 1.0, None);
        }
    }

    unsafe fn draw_status_pill(
        &self,
        ctx: &ID2D1DeviceContext,
        factory: &ID2D1Factory1,
        dw_f: &IDWriteFactory,
        brush: &ID2D1SolidColorBrush,
        rect: D2D_RECT_F,
    ) -> Vec<(D2D_RECT_F, StatusPart)> {
        let mut hits = Vec::with_capacity(4);
        let cy = (rect.top + rect.bottom) * 0.5;
        let has_bat = self.controls.battery_pct.is_some();

        let ov_r = D2D_RECT_F {
            left: rect.left + 8.0,
            top: rect.top + 10.0,
            right: rect.left + 30.0,
            bottom: rect.bottom - 10.0,
        };
        let wifi_r = D2D_RECT_F {
            left: ov_r.right + 2.0,
            top: rect.top + 10.0,
            right: ov_r.right + 28.0,
            bottom: rect.bottom - 10.0,
        };
        let bt_r = D2D_RECT_F {
            left: wifi_r.right + 2.0,
            top: rect.top + 10.0,
            right: wifi_r.right + 28.0,
            bottom: rect.bottom - 10.0,
        };
        let vol_r = D2D_RECT_F {
            left: bt_r.right + 2.0,
            top: rect.top + 10.0,
            right: bt_r.right + 28.0,
            bottom: rect.bottom - 10.0,
        };

        // Soft hover highlight behind the active status icon/slot.
        if let Some(hp) = self.hovered_status {
            let hr = match hp {
                StatusPart::TrayOverflow => Some(ov_r),
                StatusPart::Wifi => Some(wifi_r),
                StatusPart::Bluetooth => Some(bt_r),
                StatusPart::Volume => Some(vol_r),
                StatusPart::Battery => has_bat.then_some(D2D_RECT_F {
                    left: vol_r.right + 3.0,
                    top: rect.top + 10.0,
                    right: vol_r.right + 57.0,
                    bottom: rect.bottom - 10.0,
                }),
                StatusPart::Clock => Some(D2D_RECT_F {
                    left: if has_bat { vol_r.right + 67.0 } else { vol_r.right + 12.0 },
                    top: rect.top + 10.0,
                    right: rect.right - 8.0,
                    bottom: rect.bottom - 10.0,
                }),
            };
            if let Some(r) = hr {
                brush.SetColor(&color(BORDER_GLASS_RIM, 0.12));
                ctx.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: r,
                        radiusX: 9.0,
                        radiusY: 9.0,
                    },
                    brush,
                );
            }
        }

        // Hidden tray overflow chevron (^).
        draw_chevron_up_icon(ctx, (ov_r.left + ov_r.right) * 0.5, cy, brush);
        hits.push((ov_r, StatusPart::TrayOverflow));

        // Wi-Fi SF-Symbol vector icon.
        let wifi_off = !self.controls.wifi_enabled
            || self.controls.wifi_label.eq_ignore_ascii_case("terputus")
            || self.controls.wifi_label.eq_ignore_ascii_case("mati");
        draw_wifi_icon(
            ctx,
            factory,
            (wifi_r.left + wifi_r.right) * 0.5,
            cy + 3.0,
            wifi_off,
            brush,
        );
        hits.push((wifi_r, StatusPart::Wifi));

        // Bluetooth SF-Symbol vector icon.
        draw_bluetooth_icon(
            ctx,
            (bt_r.left + bt_r.right) * 0.5,
            cy,
            self.controls.bluetooth_enabled,
            brush,
        );
        hits.push((bt_r, StatusPart::Bluetooth));

        // Volume SF-Symbol vector icon (scaled wave count).
        let vol_muted = self.controls.muted || self.controls.volume_pct == 0;
        draw_volume_icon(
            ctx,
            factory,
            (vol_r.left + vol_r.right) * 0.5,
            cy,
            vol_muted,
            self.controls.volume_pct,
            brush,
        );
        hits.push((vol_r, StatusPart::Volume));

        // Optional Battery icon + percentage.
        let div_x = if let Some(pct) = self.controls.battery_pct {
            let bat_r = D2D_RECT_F {
                left: vol_r.right + 3.0,
                top: rect.top + 10.0,
                right: vol_r.right + 57.0,
                bottom: rect.bottom - 10.0,
            };
            draw_battery_icon(
                ctx,
                bat_r.left + 3.0,
                cy,
                pct,
                self.controls.battery_charging,
                brush,
            );
            let txt_r = D2D_RECT_F {
                left: bat_r.left + 26.0,
                top: bat_r.top,
                right: bat_r.right,
                bottom: bat_r.bottom,
            };
            let pct_hex = if self.controls.battery_charging {
                ACCENT_EMERALD
            } else if pct <= 20 {
                ACCENT_AMBER
            } else {
                TEXT_PRIMARY
            };
            self.draw_tabular(
                ctx,
                dw_f,
                &format!("{pct}%"),
                &self.fmt_bat_pct,
                txt_r,
                brush,
                pct_hex,
                1.0,
            );
            hits.push((bat_r, StatusPart::Battery));
            bat_r.right + 6.0
        } else {
            vol_r.right + 7.0
        };

        // Subtle divider before Clock/Date.
        brush.SetColor(&color(BORDER_GLASS_RIM, 0.18));
        ctx.DrawLine(
            D2D_POINT_2F {
                x: div_x,
                y: rect.top + 14.0,
            },
            D2D_POINT_2F {
                x: div_x,
                y: rect.bottom - 14.0,
            },
            brush,
            1.0,
            None,
        );

        let now = Local::now();
        let clock_r = D2D_RECT_F {
            left: div_x + 5.0,
            top: rect.top + 10.0,
            right: rect.right - 8.0,
            bottom: rect.bottom - 10.0,
        };
        let time_r = D2D_RECT_F {
            left: clock_r.left,
            top: rect.top + 14.0,
            right: clock_r.right,
            bottom: cy + 2.0,
        };
        let date_r = D2D_RECT_F {
            left: clock_r.left,
            top: cy + 1.0,
            right: clock_r.right,
            bottom: rect.bottom - 12.0,
        };
        self.draw_tabular(
            ctx,
            dw_f,
            &now.format("%H:%M").to_string(),
            &self.fmt_clock,
            time_r,
            brush,
            TEXT_PRIMARY,
            1.0,
        );
        let short_date = format!(
            "{} {} {}",
            id_weekday_short(now.weekday()),
            now.day(),
            id_month_short(now.month())
        );
        self.draw_tabular(
            ctx,
            dw_f,
            &short_date,
            &self.fmt_date,
            date_r,
            brush,
            TEXT_MUTED,
            1.0,
        );
        hits.push((clock_r, StatusPart::Clock));
        hits
    }

    fn status_tooltip(&self, part: StatusPart) -> (String, D2D_RECT_F) {
        let text = match part {
            StatusPart::TrayOverflow => "Ikon tersembunyi".to_string(),
            StatusPart::Wifi => {
                if !self.controls.wifi_enabled {
                    "Wi-Fi: Mati".to_string()
                } else {
                    format!("Wi-Fi: {}", self.controls.wifi_label)
                }
            }
            StatusPart::Bluetooth => {
                if self.controls.bluetooth_enabled {
                    "Bluetooth: Aktif".to_string()
                } else {
                    "Bluetooth: Mati".to_string()
                }
            }
            StatusPart::Volume => {
                if self.controls.muted || self.controls.volume_pct == 0 {
                    "Volume: Senyap".to_string()
                } else {
                    format!("Volume: {}%", self.controls.volume_pct)
                }
            }
            StatusPart::Battery => match self.controls.battery_pct {
                Some(pct) if self.controls.battery_charging => {
                    format!("Baterai: {pct}% (Mengisi)")
                }
                Some(pct) => format!("Baterai: {pct}%"),
                None => "Daya".to_string(),
            },
            StatusPart::Clock => "Buka Kalender".to_string(),
        };
        let anchor_rect = self
            .status_hits
            .iter()
            .find(|(_, p)| *p == part)
            .map(|(r, _)| *r)
            .unwrap_or(self.last_status_rect);
        let cx = (anchor_rect.left + anchor_rect.right) * 0.5;
        let tw = ((text.chars().count() as f32 * 6.5) + 20.0).clamp(64.0, 220.0);
        let th = 22.0f32;
        let tx = (cx - tw * 0.5).clamp(4.0, self.win_w_dip - tw - 4.0);
        let ty = (self.last_status_rect.top - th - 8.0).max(2.0);
        (
            text,
            D2D_RECT_F {
                left: tx,
                top: ty,
                right: tx + tw,
                bottom: ty + th,
            },
        )
    }

    fn render_now(&mut self) {
        self.render_now_inner(true);
    }

    fn render_now_inner(&mut self, allow_retry: bool) {
        let now = Instant::now();
        let dt = now.saturating_duration_since(self.last_frame_at).as_secs_f32();
        self.last_frame_at = now;

        self.state.sync_reveal_target(&self.config.dock, self.slim_context);
        let reduced = self.reduced_motion();
        let magnify = self.config.dock.magnify_on_hover;
        let moving = self.state.step_animations(dt, reduced, magnify);

        let should_show = self.config.dock.enabled
            && !self.state.fullscreen_hidden
            && (self.state.reveal_spring.value > 0.02 || self.state.reveal_spring.target > 0.5);

        if !should_show {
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
            self.sync_anim_timer(false);
            return;
        }

        if !self.window_shown {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNA);
            }
            self.window_shown = true;
        }

        if self.dcomp.is_none() {
            self.recreate_dcomp();
        }
        let Some(dcomp) = self.dcomp.as_ref() else {
            self.sync_anim_timer(false);
            return;
        };

        let status_w = status_pill_width(self.controls.battery_pct.is_some());
        let (bar_rect, status_rect, divider_x, layouts) =
            self.state.compute_layout(self.win_w_dip, magnify, status_w);
        self.last_bar_rect = bar_rect;
        self.last_status_rect = status_rect;
        self.last_layouts = layouts.clone();

        // Pre-populate icon cache before borrowing dcomp context in draw.
        let rt_clone: Option<ID2D1RenderTarget> = windows::core::Interface::cast(&dcomp.d2d_ctx).ok();
        let mut bitmaps: Vec<Option<ID2D1Bitmap>> = Vec::with_capacity(self.state.items.len());
        if let Some(rt) = &rt_clone {
            let items_snap = self.state.items.clone();
            for it in &items_snap {
                bitmaps.push(self.ensure_icon(rt, it));
            }
        } else {
            bitmaps.resize(self.state.items.len(), None);
        }

        let Some(dcomp) = self.dcomp.as_ref() else {
            return;
        };
        let glass_active = self.config.island.glass_effect
            && dcomp.has_backdrop_blur()
            && self.os_transparency;

        dcomp.begin_draw();
        let ctx = &dcomp.d2d_ctx;
        let radius = 18.0f32;
        let mut tooltip_info: Option<(String, D2D_RECT_F)> = None;

        unsafe {
            let brush = if let Some(b) = &self.cached_brush {
                b.clone()
            } else {
                match ID2D1RenderTarget::CreateSolidColorBrush(
                    ctx,
                    &color(SURFACE_GLASS_TINT, 0.72),
                    None,
                ) {
                    Ok(b) => {
                        self.cached_brush = Some(b.clone());
                        b
                    }
                    Err(_) => {
                        let _ = dcomp.end_draw_and_present();
                        return;
                    }
                }
            };

            self.draw_glass_shell(ctx, &brush, bar_rect, radius, glass_active);
            self.draw_glass_shell(ctx, &brush, status_rect, radius, glass_active);

            if let Some(dx) = divider_x {
                brush.SetColor(&color(BORDER_GLASS_RIM, 0.20));
                ctx.DrawLine(
                    D2D_POINT_2F {
                        x: dx,
                        y: bar_rect.top + 12.0,
                    },
                    D2D_POINT_2F {
                        x: dx,
                        y: bar_rect.bottom - 12.0,
                    },
                    &brush,
                    1.0,
                    None,
                );
            }

            // Dock icons (macOS squircle style) + running indicator (single dot vs multi-window dash).
            for (layout, item) in layouts.iter().zip(self.state.items.iter()) {
                if draw_macos_builtin_icon(ctx, &dcomp.d2d_factory, layout.icon_rect, &item.exe_key, &brush) {
                    // Built-in macOS squircle icon drawn directly.
                } else if let Some(Some(bmp)) = bitmaps.get(layout.index) {
                    let sq_rad = layout.size * 0.225;
                    let sq = D2D1_ROUNDED_RECT {
                        rect: layout.icon_rect,
                        radiusX: sq_rad,
                        radiusY: sq_rad,
                    };
                    brush.SetColor(&color(SURFACE_ELEVATED, 0.82));
                    ctx.FillRoundedRectangle(&sq, &brush);
                    brush.SetColor(&color(BORDER_GLASS_RIM, 0.18));
                    ctx.DrawRoundedRectangle(&sq, &brush, 1.0, None);
                    let pad = layout.size * 0.12;
                    let inner = inset(layout.icon_rect, pad, pad);
                    ID2D1RenderTarget::DrawBitmap(
                        ctx,
                        bmp,
                        Some(&inner),
                        1.0,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        None,
                    );
                } else {
                    brush.SetColor(&color(SURFACE_ELEVATED, 0.95));
                    let sq = D2D1_ROUNDED_RECT {
                        rect: layout.icon_rect,
                        radiusX: layout.size * 0.225,
                        radiusY: layout.size * 0.225,
                    };
                    ctx.FillRoundedRectangle(&sq, &brush);
                    let letter = item
                        .label
                        .chars()
                        .next()
                        .unwrap_or('A')
                        .to_ascii_uppercase()
                        .to_string();
                    let w: Vec<u16> = letter.encode_utf16().collect();
                    brush.SetColor(&color(TEXT_PRIMARY, 1.0));
                    ctx.DrawText(
                        &w,
                        &self.fmt_monogram,
                        &layout.icon_rect,
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        Default::default(),
                    );
                }

                if item.windows.len() > 1 {
                    let (hex, alpha) = if item.is_foreground {
                        (ACCENT_EMERALD, 1.0)
                    } else {
                        (TEXT_PRIMARY, 0.80)
                    };
                    brush.SetColor(&color(hex, alpha));
                    let dash = D2D_RECT_F {
                        left: layout.cx - 5.0,
                        top: bar_rect.bottom - 6.6,
                        right: layout.cx + 5.0,
                        bottom: bar_rect.bottom - 3.4,
                    };
                    ctx.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: dash,
                            radiusX: 1.6,
                            radiusY: 1.6,
                        },
                        &brush,
                    );
                } else if item.windows.len() == 1 {
                    let (dot_hex, dot_alpha, dot_r) = if item.is_foreground {
                        (ACCENT_EMERALD, 1.0, 2.5)
                    } else {
                        (TEXT_PRIMARY, 0.65, 2.0)
                    };
                    brush.SetColor(&color(dot_hex, dot_alpha));
                    ctx.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F {
                                x: layout.cx,
                                y: bar_rect.bottom - 5.0,
                            },
                            radiusX: dot_r,
                            radiusY: dot_r,
                        },
                        &brush,
                    );
                }
            }

            // Detached glass status pill contents.
            self.status_hits = self.draw_status_pill(
                ctx,
                &dcomp.d2d_factory,
                &dcomp.dwrite_factory,
                &brush,
                status_rect,
            );

            // Floating tooltip above hovered Dock icon or status pill item.
            if let Some(hi) = self.state.hovered_index {
                if let (Some(layout), Some(item)) = (layouts.get(hi), self.state.items.get(hi)) {
                    let label = if item.windows.len() > 1 {
                        format!("{} ({})", item.label, item.windows.len())
                    } else {
                        item.label.clone()
                    };
                    let tw = ((label.chars().count() as f32 * 6.8) + 20.0).clamp(52.0, 210.0);
                    let th = 22.0f32;
                    let tx = (layout.cx - tw * 0.5).clamp(4.0, self.win_w_dip - tw - 4.0);
                    let ty = (layout.icon_rect.top - th - 8.0).max(2.0);
                    tooltip_info = Some((
                        label,
                        D2D_RECT_F {
                            left: tx,
                            top: ty,
                            right: tx + tw,
                            bottom: ty + th,
                        },
                    ));
                }
            } else if let Some(sp) = self.hovered_status {
                tooltip_info = Some(self.status_tooltip(sp));
            }

            if let Some((ref label, tr)) = tooltip_info {
                let trr = D2D1_ROUNDED_RECT {
                    rect: tr,
                    radiusX: 11.0,
                    radiusY: 11.0,
                };
                brush.SetColor(&color(SURFACE_GLASS_TINT, 0.92));
                ctx.FillRoundedRectangle(&trr, &brush);
                brush.SetColor(&color(BORDER_GLASS_RIM, 0.22));
                ctx.DrawRoundedRectangle(&trr, &brush, 1.0, None);
                let w: Vec<u16> = label.encode_utf16().collect();
                brush.SetColor(&color(TEXT_PRIMARY, 1.0));
                ctx.DrawText(
                    &w,
                    &self.fmt_tooltip,
                    &tr,
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    Default::default(),
                );
            }

            // Combine Dock bar + Status Pill (+ optional tooltip) into click-through region.
            let bar_top_dip = layouts
                .iter()
                .map(|l| l.icon_rect.top)
                .fold(bar_rect.top, f32::min);
            let bar_box = rect_to_rgn_box(
                D2D_RECT_F {
                    top: bar_top_dip,
                    ..bar_rect
                },
                self.scale,
            );
            let status_box = rect_to_rgn_box(status_rect, self.scale);
            let tip_box = tooltip_info.as_ref().map(|(_, tr)| rect_to_rgn_box(*tr, self.scale));
            let rgn_key = (bar_box, status_box, tip_box);
            if self.last_rgn_key != Some(rgn_key) {
                let rad = (18.0 * self.scale).ceil() as i32;
                let rgn = CreateRoundRectRgn(bar_box.0, bar_box.1, bar_box.2, bar_box.3, rad * 2, rad * 2);
                let srgn = CreateRoundRectRgn(
                    status_box.0,
                    status_box.1,
                    status_box.2,
                    status_box.3,
                    rad * 2,
                    rad * 2,
                );
                CombineRgn(rgn, rgn, srgn, RGN_OR);
                let _ = DeleteObject(srgn);
                if let Some(tb) = tip_box {
                    let trad = (11.0 * self.scale).ceil() as i32;
                    let trgn = CreateRoundRectRgn(tb.0, tb.1, tb.2, tb.3, trad * 2, trad * 2);
                    CombineRgn(rgn, rgn, trgn, RGN_OR);
                    let _ = DeleteObject(trgn);
                }
                if SetWindowRgn(self.hwnd, rgn, false) == 0 {
                    let _ = DeleteObject(rgn);
                }
                self.last_rgn_key = Some(rgn_key);
            }
        }

        let bar_bd = rect_to_rgn_box(bar_rect, 1.0);
        let status_bd = rect_to_rgn_box(status_rect, 1.0);
        let bd_key = (glass_active, bar_bd, status_bd);
        if self.last_backdrop_key != Some(bd_key) {
            dcomp.update_backdrop(
                glass_active,
                bar_rect,
                radius,
                false,
                Some((status_rect, radius)),
            );
            self.last_backdrop_key = Some(bd_key);
        }

        let need_recreate = match dcomp.end_draw_and_present() {
            Ok(lost) => lost,
            Err(_) => true,
        };
        if need_recreate {
            self.recreate_dcomp();
            if allow_retry {
                self.render_now_inner(false);
                return;
            }
        }
        self.sync_anim_timer(moving);
    }

    fn toggle_pin(&mut self, exe_path: &str) {
        let key = exe_key(exe_path);
        if let Some(pos) = self
            .config
            .dock
            .pinned_apps
            .iter()
            .position(|p| exe_key(p) == key)
        {
            self.config.dock.pinned_apps.remove(pos);
        } else {
            self.config.dock.pinned_apps.push(exe_path.to_string());
        }
        let _ = self.config.save(&config_path());
        let _ = self
            .app_tx
            .send(AppEvent::ConfigReloaded(self.config.clone(), None));
        self.state.sync_items(
            &self.config.dock.pinned_apps,
            &self.running_apps,
            self.foreground_exe.as_deref(),
            self.foreground_hwnd,
        );
        self.icon_cache
            .retain(|k, _| self.state.items.iter().any(|it| &it.exe_key == k));
        self.render_now();
    }
}

unsafe fn draw_macos_builtin_icon(
    ctx: &ID2D1DeviceContext,
    factory: &ID2D1Factory1,
    rect: D2D_RECT_F,
    exe_key: &str,
    brush: &ID2D1SolidColorBrush,
) -> bool {
    let base = exe_key.rsplit(['\\', '/']).next().unwrap_or(exe_key);
    let sz = rect.right - rect.left;
    let rad = sz * 0.225;
    let cx = (rect.left + rect.right) * 0.5;
    let cy = (rect.top + rect.bottom) * 0.5;

    match base {
        START_MENU_KEY => {
            // macOS-style dark slate squircle containing the 4 Windows 11 Start tiles.
            let rr = D2D1_ROUNDED_RECT { rect, radiusX: rad, radiusY: rad };
            brush.SetColor(&color(0x182030, 1.0));
            ctx.FillRoundedRectangle(&rr, brush);
            brush.SetColor(&color(BORDER_GLASS_RIM, 0.28));
            ctx.DrawRoundedRectangle(&rr, brush, 1.0, None);
            let tile = sz * 0.22;
            let gap = (sz * 0.055).max(1.8);
            let t_rad = (tile * 0.16).max(1.0);
            let left_x = cx - gap * 0.5 - tile;
            let right_x = cx + gap * 0.5;
            let top_y = cy - gap * 0.5 - tile;
            let bot_y = cy + gap * 0.5;
            brush.SetColor(&color(0x38BDF8, 1.0));
            for tx in [left_x, right_x] {
                ctx.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F { left: tx, top: top_y, right: tx + tile, bottom: top_y + tile },
                        radiusX: t_rad,
                        radiusY: t_rad,
                    },
                    brush,
                );
            }
            brush.SetColor(&color(0x0EA5E9, 1.0));
            for tx in [left_x, right_x] {
                ctx.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F { left: tx, top: bot_y, right: tx + tile, bottom: bot_y + tile },
                        radiusX: t_rad,
                        radiusY: t_rad,
                    },
                    brush,
                );
            }
            true
        }
        "explorer.exe" => {
            // macOS Finder squircle (dual-tone sky blue + crisp seam + smile).
            let rr = D2D1_ROUNDED_RECT { rect, radiusX: rad, radiusY: rad };
            brush.SetColor(&color(0x0284C7, 1.0));
            ctx.FillRoundedRectangle(&rr, brush);
            let left_half = D2D_RECT_F { right: cx + 1.0, ..rect };
            brush.SetColor(&color(0x38BDF8, 1.0));
            ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: left_half, radiusX: rad, radiusY: rad }, brush);
            // Center vertical divider nose line.
            brush.SetColor(&color(0x0B192C, 0.72));
            ctx.DrawLine(D2D_POINT_2F { x: cx + 0.5, y: rect.top + sz * 0.22 }, D2D_POINT_2F { x: cx - 1.5, y: cy + sz * 0.08 }, brush, 1.8, None);
            ctx.DrawLine(D2D_POINT_2F { x: cx - 1.5, y: cy + sz * 0.08 }, D2D_POINT_2F { x: cx + 2.5, y: cy + sz * 0.08 }, brush, 1.8, None);
            // Eyes.
            ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: cx - sz * 0.20, top: rect.top + sz * 0.30, right: cx - sz * 0.13, bottom: rect.top + sz * 0.44 }, radiusX: 1.5, radiusY: 1.5 }, brush);
            ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: cx + sz * 0.13, top: rect.top + sz * 0.30, right: cx + sz * 0.20, bottom: rect.top + sz * 0.44 }, radiusX: 1.5, radiusY: 1.5 }, brush);
            // Smile arc.
            if let Ok(geo) = factory.CreatePathGeometry() {
                if let Ok(sink) = geo.Open() {
                    sink.BeginFigure(D2D_POINT_2F { x: cx - sz * 0.22, y: cy + sz * 0.16 }, D2D1_FIGURE_BEGIN_HOLLOW);
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: D2D_POINT_2F { x: cx + sz * 0.22, y: cy + sz * 0.16 },
                        size: D2D_SIZE_F { width: sz * 0.28, height: sz * 0.24 },
                        rotationAngle: 0.0,
                        sweepDirection: windows::Win32::Graphics::Direct2D::D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
                        arcSize: D2D1_ARC_SIZE_SMALL,
                    });
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    if sink.Close().is_ok() {
                        ctx.DrawGeometry(&geo, brush, 2.0, None);
                    }
                }
            }
            brush.SetColor(&color(BORDER_GLASS_RIM, 0.28));
            ctx.DrawRoundedRectangle(&rr, brush, 1.0, None);
            true
        }
        "wt.exe" | "windowsterminal.exe" | "cmd.exe" | "powershell.exe" | "pwsh.exe" => {
            // macOS Terminal dark graphite squircle with emerald '>' and white '_'.
            let rr = D2D1_ROUNDED_RECT { rect, radiusX: rad, radiusY: rad };
            brush.SetColor(&color(0x1A1B20, 1.0));
            ctx.FillRoundedRectangle(&rr, brush);
            brush.SetColor(&color(0xC6C6D0, 0.55));
            ctx.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: inset(rect, 1.0, 1.0), radiusX: rad - 1.0, radiusY: rad - 1.0 }, brush, 1.8, None);
            let s = sz / 44.0;
            brush.SetColor(&color(ACCENT_EMERALD, 1.0));
            ctx.DrawLine(D2D_POINT_2F { x: rect.left + 10.0 * s, y: rect.top + 14.0 * s }, D2D_POINT_2F { x: rect.left + 18.0 * s, y: rect.top + 20.0 * s }, brush, 2.6 * s, None);
            ctx.DrawLine(D2D_POINT_2F { x: rect.left + 18.0 * s, y: rect.top + 20.0 * s }, D2D_POINT_2F { x: rect.left + 10.0 * s, y: rect.top + 26.0 * s }, brush, 2.6 * s, None);
            brush.SetColor(&color(TEXT_PRIMARY, 1.0));
            ctx.DrawLine(D2D_POINT_2F { x: rect.left + 20.0 * s, y: rect.top + 27.5 * s }, D2D_POINT_2F { x: rect.left + 30.0 * s, y: rect.top + 27.5 * s }, brush, 2.4 * s, None);
            true
        }
        "notepad.exe" => {
            // macOS Notes squircle (amber top header + crisp ruled white sheet).
            let rr = D2D1_ROUNDED_RECT { rect, radiusX: rad, radiusY: rad };
            brush.SetColor(&color(0xF8FAFC, 1.0));
            ctx.FillRoundedRectangle(&rr, brush);
            let hdr_h = sz * 0.28;
            brush.SetColor(&color(0xFACC15, 1.0));
            ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { bottom: rect.top + hdr_h + rad * 0.3, ..rect }, radiusX: rad, radiusY: rad }, brush);
            brush.SetColor(&color(0xF8FAFC, 1.0));
            ctx.FillRectangle(&D2D_RECT_F { top: rect.top + hdr_h, bottom: rect.top + hdr_h + rad * 0.4, ..rect }, brush);
            brush.SetColor(&color(0xCBD5E1, 0.9));
            for i in 0..3 {
                let ly = rect.top + hdr_h + sz * (0.18 + i as f32 * 0.17);
                ctx.DrawLine(D2D_POINT_2F { x: rect.left + sz * 0.14, y: ly }, D2D_POINT_2F { x: rect.right - sz * 0.14, y: ly }, brush, 1.2, None);
            }
            brush.SetColor(&color(BORDER_GLASS_RIM, 0.22));
            ctx.DrawRoundedRectangle(&rr, brush, 1.0, None);
            true
        }
        _ => false,
    }
}

unsafe fn draw_chevron_up_icon(
    ctx: &ID2D1DeviceContext,
    cx: f32,
    cy: f32,
    brush: &ID2D1SolidColorBrush,
) {
    brush.SetColor(&color(TEXT_PRIMARY, 0.85));
    ctx.DrawLine(
        D2D_POINT_2F { x: cx - 4.2, y: cy + 2.2 },
        D2D_POINT_2F { x: cx, y: cy - 2.3 },
        brush,
        1.5,
        None,
    );
    ctx.DrawLine(
        D2D_POINT_2F { x: cx, y: cy - 2.3 },
        D2D_POINT_2F { x: cx + 4.2, y: cy + 2.2 },
        brush,
        1.5,
        None,
    );
}

fn is_macos_builtin_icon(exe_key: &str) -> bool {
    let base = exe_key.rsplit(['\\', '/']).next().unwrap_or(exe_key);
    matches!(
        base,
        START_MENU_KEY
            | "explorer.exe"
            | "wt.exe"
            | "windowsterminal.exe"
            | "cmd.exe"
            | "powershell.exe"
            | "pwsh.exe"
            | "notepad.exe"
    )
}

fn foreground_native_popup() -> Option<NativePopupKind> {
    use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow};

    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return None;
        }
        let mut buf = [0u16; 128];
        let len = GetClassNameW(fg, &mut buf);
        if len <= 0 {
            return None;
        }
        match String::from_utf16_lossy(&buf[..len as usize]).as_str() {
            "ControlCenterWindow" => Some(NativePopupKind::QuickSettings),
            "TopLevelWindowForOverflowXamlIsland" => Some(NativePopupKind::TrayOverflow),
            _ => None,
        }
    }
}

unsafe fn draw_wifi_icon(
    ctx: &ID2D1DeviceContext,
    factory: &ID2D1Factory1,
    cx: f32,
    cy: f32,
    off: bool,
    brush: &ID2D1SolidColorBrush,
) {
    let hex = if off { TEXT_MUTED } else { TEXT_PRIMARY };
    let alpha = if off { 0.50 } else { 0.95 };
    brush.SetColor(&color(hex, alpha));
    ctx.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: cx, y: cy + 3.0 },
            radiusX: 1.4,
            radiusY: 1.4,
        },
        brush,
    );
    for r in [3.8f32, 6.8f32, 9.8f32] {
        let dx = r * 0.68;
        let dy = r * 0.73;
        if let Ok(geo) = factory.CreatePathGeometry() {
            if let Ok(sink) = geo.Open() {
                sink.BeginFigure(
                    D2D_POINT_2F {
                        x: cx - dx,
                        y: cy + 3.0 - dy,
                    },
                    D2D1_FIGURE_BEGIN_HOLLOW,
                );
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: D2D_POINT_2F {
                        x: cx + dx,
                        y: cy + 3.0 - dy,
                    },
                    size: D2D_SIZE_F {
                        width: r,
                        height: r,
                    },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: D2D1_ARC_SIZE_SMALL,
                });
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                if sink.Close().is_ok() {
                    ctx.DrawGeometry(&geo, brush, 1.35, None);
                }
            }
        }
    }
    if off {
        brush.SetColor(&color(TEXT_ERROR, 1.0));
        ctx.DrawLine(
            D2D_POINT_2F {
                x: cx - 6.5,
                y: cy - 7.5,
            },
            D2D_POINT_2F {
                x: cx + 6.5,
                y: cy + 4.5,
            },
            brush,
            1.5,
            None,
        );
    }
}

unsafe fn draw_bluetooth_icon(
    ctx: &ID2D1DeviceContext,
    cx: f32,
    cy: f32,
    enabled: bool,
    brush: &ID2D1SolidColorBrush,
) {
    let hex = if enabled { TEXT_PRIMARY } else { TEXT_MUTED };
    let alpha = if enabled { 0.95 } else { 0.42 };
    brush.SetColor(&color(hex, alpha));
    ctx.DrawLine(D2D_POINT_2F { x: cx, y: cy - 6.8 }, D2D_POINT_2F { x: cx, y: cy + 6.8 }, brush, 1.4, None);
    ctx.DrawLine(D2D_POINT_2F { x: cx, y: cy - 6.8 }, D2D_POINT_2F { x: cx + 4.2, y: cy - 3.2 }, brush, 1.4, None);
    ctx.DrawLine(D2D_POINT_2F { x: cx + 4.2, y: cy - 3.2 }, D2D_POINT_2F { x: cx - 3.8, y: cy + 3.2 }, brush, 1.4, None);
    ctx.DrawLine(D2D_POINT_2F { x: cx, y: cy + 6.8 }, D2D_POINT_2F { x: cx + 4.2, y: cy + 3.2 }, brush, 1.4, None);
    ctx.DrawLine(D2D_POINT_2F { x: cx + 4.2, y: cy + 3.2 }, D2D_POINT_2F { x: cx - 3.8, y: cy - 3.2 }, brush, 1.4, None);
}

unsafe fn draw_volume_icon(
    ctx: &ID2D1DeviceContext,
    factory: &ID2D1Factory1,
    cx: f32,
    cy: f32,
    muted: bool,
    volume_pct: u8,
    brush: &ID2D1SolidColorBrush,
) {
    let hex = if muted { TEXT_MUTED } else { TEXT_PRIMARY };
    brush.SetColor(&color(hex, if muted { 0.65 } else { 0.95 }));
    if let Ok(geo) = factory.CreatePathGeometry() {
        if let Ok(sink) = geo.Open() {
            sink.BeginFigure(
                D2D_POINT_2F {
                    x: cx - 7.0,
                    y: cy - 2.3,
                },
                D2D1_FIGURE_BEGIN_FILLED,
            );
            sink.AddLine(D2D_POINT_2F {
                x: cx - 4.0,
                y: cy - 2.3,
            });
            sink.AddLine(D2D_POINT_2F {
                x: cx - 0.9,
                y: cy - 5.2,
            });
            sink.AddLine(D2D_POINT_2F {
                x: cx - 0.9,
                y: cy + 5.2,
            });
            sink.AddLine(D2D_POINT_2F {
                x: cx - 4.0,
                y: cy + 2.3,
            });
            sink.AddLine(D2D_POINT_2F {
                x: cx - 7.0,
                y: cy + 2.3,
            });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            if sink.Close().is_ok() {
                ctx.FillGeometry(&geo, brush, None);
            }
        }
    }
    if muted {
        brush.SetColor(&color(TEXT_ERROR, 1.0));
        ctx.DrawLine(
            D2D_POINT_2F {
                x: cx + 1.5,
                y: cy - 2.8,
            },
            D2D_POINT_2F {
                x: cx + 6.2,
                y: cy + 2.8,
            },
            brush,
            1.5,
            None,
        );
        ctx.DrawLine(
            D2D_POINT_2F {
                x: cx + 6.2,
                y: cy - 2.8,
            },
            D2D_POINT_2F {
                x: cx + 1.5,
                y: cy + 2.8,
            },
            brush,
            1.5,
            None,
        );
    } else {
        let wave_count = if volume_pct > 66 {
            3
        } else if volume_pct > 33 {
            2
        } else {
            1
        };
        for (i, r) in [2.8f32, 5.2f32, 7.6f32].into_iter().take(wave_count).enumerate() {
            if let Ok(geo) = factory.CreatePathGeometry() {
                if let Ok(sink) = geo.Open() {
                    let dy = r * 0.68;
                    sink.BeginFigure(
                        D2D_POINT_2F {
                            x: cx + 0.5 + i as f32 * 0.6 + r * 0.45,
                            y: cy - dy,
                        },
                        D2D1_FIGURE_BEGIN_HOLLOW,
                    );
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: D2D_POINT_2F {
                            x: cx + 0.5 + i as f32 * 0.6 + r * 0.45,
                            y: cy + dy,
                        },
                        size: D2D_SIZE_F {
                            width: r,
                            height: r,
                        },
                        rotationAngle: 0.0,
                        sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                        arcSize: D2D1_ARC_SIZE_SMALL,
                    });
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    if sink.Close().is_ok() {
                        ctx.DrawGeometry(&geo, brush, 1.3, None);
                    }
                }
            }
        }
    }
}

unsafe fn draw_battery_icon(
    ctx: &ID2D1DeviceContext,
    left: f32,
    cy: f32,
    pct: u8,
    charging: bool,
    brush: &ID2D1SolidColorBrush,
) {
    let body = D2D_RECT_F {
        left,
        top: cy - 5.5,
        right: left + 19.5,
        bottom: cy + 5.5,
    };
    let fill_hex = if charging {
        ACCENT_EMERALD
    } else if pct <= 20 {
        ACCENT_AMBER
    } else {
        TEXT_PRIMARY
    };
    brush.SetColor(&color(TEXT_PRIMARY, 0.72));
    ctx.DrawRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: body,
            radiusX: 2.8,
            radiusY: 2.8,
        },
        brush,
        1.2,
        None,
    );
    ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: body.right + 1.0,
                top: cy - 2.3,
                right: body.right + 2.8,
                bottom: cy + 2.3,
            },
            radiusX: 1.0,
            radiusY: 1.0,
        },
        brush,
    );
    let inner_max_w = 15.5f32;
    let fill_w = (inner_max_w * (pct.min(100) as f32 / 100.0)).max(if pct > 0 { 1.8 } else { 0.0 });
    if fill_w > 0.0 {
        brush.SetColor(&color(fill_hex, 0.96));
        ctx.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: body.left + 2.0,
                    top: body.top + 2.0,
                    right: body.left + 2.0 + fill_w,
                    bottom: body.bottom - 2.0,
                },
                radiusX: 1.5,
                radiusY: 1.5,
            },
            brush,
        );
    }
    if charging {
        let bx = (body.left + body.right) * 0.5;
        brush.SetColor(&color(SURFACE_BASE, 0.95));
        ctx.DrawLine(D2D_POINT_2F { x: bx + 0.8, y: cy - 3.6 }, D2D_POINT_2F { x: bx - 1.6, y: cy + 0.2 }, brush, 1.35, None);
        ctx.DrawLine(D2D_POINT_2F { x: bx - 1.6, y: cy + 0.2 }, D2D_POINT_2F { x: bx + 1.4, y: cy + 0.2 }, brush, 1.35, None);
        ctx.DrawLine(D2D_POINT_2F { x: bx + 1.4, y: cy + 0.2 }, D2D_POINT_2F { x: bx - 0.8, y: cy + 3.6 }, brush, 1.35, None);
    }
}

fn hit_item_index(layouts: &[DockItemLayout], x: f32, y: f32) -> Option<usize> {
    layouts
        .iter()
        .find(|l| point_in_rect(x, y, l.hit_rect))
        .map(|l| l.index)
}

fn hit_status_part(hits: &[(D2D_RECT_F, StatusPart)], x: f32, y: f32) -> Option<StatusPart> {
    hits.iter()
        .find(|(r, _)| point_in_rect(x, y, *r))
        .map(|(_, p)| *p)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PopupClickAction {
    Open,
    Close,
    Ignore,
}

fn decide_popup_click(
    open_now: Option<NativePopupKind>,
    last_seen_match_age: Option<Duration>,
    expected: NativePopupKind,
) -> PopupClickAction {
    if open_now == Some(expected) {
        PopupClickAction::Close
    } else if last_seen_match_age.is_some_and(|age| age <= Duration::from_millis(350)) {
        PopupClickAction::Ignore
    } else {
        PopupClickAction::Open
    }
}

enum LeftClickPlan {
    Launch(String),
    ToggleSingle(isize, bool),
    PickWindow {
        exe_path: String,
        windows: Vec<AppWindow>,
        fg_hwnd: Option<isize>,
        anchor_x_dip: f32,
        anchor_y_dip: f32,
        scale: f32,
    },
    StatusOpenTab(ExpandedTab),
    StatusCmd(ControlCommand),
    CloseNativePopup(&'static str),
    ToggleStartMenu,
    None,
}

enum RightClickPlan {
    ItemMenu {
        exe_path: String,
        pinned: bool,
        windows: Vec<AppWindow>,
        fg_hwnd: Option<isize>,
    },
    StatusCmd(ControlCommand),
    BarMenu,
    WinXMenu,
}

unsafe fn show_window_picker_popup(
    hwnd: HWND,
    exe_path: &str,
    windows: &[AppWindow],
    fg_hwnd: Option<isize>,
    anchor_x_dip: f32,
    anchor_y_dip: f32,
    scale: f32,
) {
    let Ok(menu) = CreatePopupMenu() else { return };
    for (i, w) in windows.iter().take(MAX_PICKER_WINDOWS).enumerate() {
        let prefix = if fg_hwnd == Some(w.hwnd) { "• " } else { "" };
        let lbl = wide(&format!("{prefix}{}", truncate_title(&w.title, 48)));
        let _ = AppendMenuW(menu, MF_STRING, CMD_DOCK_WIN_BASE + i, PCWSTR(lbl.as_ptr()));
    }
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let new_lbl = wide("Buka jendela baru");
    let _ = AppendMenuW(menu, MF_STRING, CMD_DOCK_OPEN, PCWSTR(new_lbl.as_ptr()));

    let mut pt = POINT {
        x: (anchor_x_dip * scale).round() as i32,
        y: (anchor_y_dip * scale).round() as i32,
    };
    let _ = ClientToScreen(hwnd, &mut pt);
    let _ = SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(
        menu,
        TPM_CENTERALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD,
        pt.x,
        pt.y,
        0,
        hwnd,
        None,
    );
    let _ = DestroyMenu(menu);
    let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
    let id = cmd.0 as usize;
    if id == CMD_DOCK_OPEN {
        launch_app(exe_path);
    } else if id >= CMD_DOCK_WIN_BASE && id < CMD_DOCK_WIN_BASE + windows.len() {
        focus_window(windows[id - CMD_DOCK_WIN_BASE].hwnd);
    }
}

unsafe fn show_item_menu_popup(
    hwnd: HWND,
    exe_path: &str,
    pinned: bool,
    windows: &[AppWindow],
    fg_hwnd: Option<isize>,
) -> Option<usize> {
    let Ok(menu) = CreatePopupMenu() else { return None };
    if windows.len() > 1 {
        for (i, w) in windows.iter().take(MAX_PICKER_WINDOWS).enumerate() {
            let prefix = if fg_hwnd == Some(w.hwnd) { "• " } else { "" };
            let lbl = wide(&format!("{prefix}{}", truncate_title(&w.title, 48)));
            let _ = AppendMenuW(menu, MF_STRING, CMD_DOCK_WIN_BASE + i, PCWSTR(lbl.as_ptr()));
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    }
    let open_lbl = wide("Buka jendela baru");
    let pin_lbl = wide(if pinned { "Lepas dari Dock" } else { "Pin ke Dock" });
    let close_lbl = wide("Tutup aplikasi");
    let _ = AppendMenuW(menu, MF_STRING, CMD_DOCK_OPEN, PCWSTR(open_lbl.as_ptr()));
    let _ = AppendMenuW(menu, MF_STRING, CMD_DOCK_PIN, PCWSTR(pin_lbl.as_ptr()));
    if !windows.is_empty() {
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, CMD_DOCK_CLOSE, PCWSTR(close_lbl.as_ptr()));
    }
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(
        menu,
        TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD,
        pt.x,
        pt.y,
        0,
        hwnd,
        None,
    );
    let _ = DestroyMenu(menu);
    let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
    let id = cmd.0 as usize;
    if id == 0 {
        return None;
    }
    if id == CMD_DOCK_OPEN {
        launch_app(exe_path);
    } else if id == CMD_DOCK_CLOSE {
        close_app_windows(windows);
    } else if id >= CMD_DOCK_WIN_BASE && id < CMD_DOCK_WIN_BASE + windows.len() {
        focus_window(windows[id - CMD_DOCK_WIN_BASE].hwnd);
    } else if id == CMD_DOCK_PIN {
        return Some(id);
    }
    None
}

unsafe fn show_bar_menu_popup(hwnd: HWND, app_tx: &Sender<AppEvent>) {
    let Ok(menu) = CreatePopupMenu() else { return };
    let dash_lbl = wide("Buka Dashboard...");
    let restore_lbl = wide("Kembalikan Taskbar Windows");
    let quit_lbl = wide("Keluar");
    let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN_SETTINGS, PCWSTR(dash_lbl.as_ptr()));
    let _ = AppendMenuW(menu, MF_STRING, CMD_RESTORE_TASKBAR, PCWSTR(restore_lbl.as_ptr()));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT, PCWSTR(quit_lbl.as_ptr()));
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(
        menu,
        TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD,
        pt.x,
        pt.y,
        0,
        hwnd,
        None,
    );
    let _ = DestroyMenu(menu);
    let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
    match cmd.0 as usize {
        CMD_OPEN_SETTINGS => {
            let cls = wide("LilyLandIsland");
            if let Ok(ih) = windows::Win32::UI::WindowsAndMessaging::FindWindowW(
                PCWSTR(cls.as_ptr()),
                PCWSTR::null(),
            ) {
                if !ih.0.is_null() {
                    let _ = PostMessageW(ih, super::WM_OPEN_DASHBOARD, WPARAM(0), LPARAM(0));
                }
            }
        }
        CMD_RESTORE_TASKBAR => {
            restore_windows_taskbar();
            let _ = app_tx.send(AppEvent::RestoreWindowsTaskbar);
        }
        CMD_QUIT => {
            restore_windows_taskbar();
            PostQuitMessage(0);
        }
        _ => {}
    }
}

unsafe extern "system" fn dock_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => {
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let _ = ScreenToClient(hwnd, &mut pt);
            let inside = DOCK_CTX.with(|cell| {
                let Ok(b) = cell.try_borrow() else {
                    return false;
                };
                let Some(dw) = b.as_ref() else {
                    return false;
                };
                let lx = pt.x as f32 / dw.scale;
                let ly = pt.y as f32 / dw.scale;
                point_in_rect(lx, ly, dw.last_bar_rect)
                    || point_in_rect(lx, ly, dw.last_status_rect)
                    || hit_item_index(&dw.last_layouts, lx, ly).is_some()
            });
            return LRESULT(if inside {
                HTCLIENT as isize
            } else {
                HTTRANSPARENT as isize
            });
        }
        WM_SETCURSOR => {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = ScreenToClient(hwnd, &mut pt);
            let interactive = DOCK_CTX.with(|cell| {
                let Ok(b) = cell.try_borrow() else {
                    return false;
                };
                let Some(dw) = b.as_ref() else {
                    return false;
                };
                let lx = pt.x as f32 / dw.scale;
                let ly = pt.y as f32 / dw.scale;
                hit_item_index(&dw.last_layouts, lx, ly).is_some()
                    || hit_status_part(&dw.status_hits, lx, ly).is_some()
            });
            if let Ok(c) = LoadCursorW(None, if interactive { IDC_HAND } else { IDC_ARROW }) {
                SetCursor(c);
            }
            return LRESULT(1);
        }
        WM_MOUSEMOVE => {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            DOCK_CTX.with(|cell| {
                if let Ok(mut b) = cell.try_borrow_mut() {
                    if let Some(dw) = b.as_mut() {
                        if !dw.hover_tracking {
                            let mut tme = TRACKMOUSEEVENT {
                                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                                dwFlags: TME_LEAVE,
                                hwndTrack: hwnd,
                                dwHoverTime: 0,
                            };
                            let _ = TrackMouseEvent(&mut tme);
                            dw.hover_tracking = true;
                        }
                        let lx = px / dw.scale;
                        let ly = py / dw.scale;
                        let bar_cx = (dw.last_bar_rect.left + dw.last_bar_rect.right) * 0.5;
                        let in_bar_zone = lx >= dw.last_bar_rect.left - 12.0
                            && lx <= dw.last_bar_rect.right + 12.0
                            && ly >= dw.last_bar_rect.top - 28.0
                            && ly <= dw.last_bar_rect.bottom;
                        if in_bar_zone {
                            dw.state.hover_x = Some(lx - bar_cx);
                            dw.state.hovered_index = hit_item_index(&dw.last_layouts, lx, ly);
                            dw.hovered_status = None;
                        } else {
                            dw.state.hover_x = None;
                            dw.state.hovered_index = None;
                            dw.hovered_status = hit_status_part(&dw.status_hits, lx, ly);
                        }
                        dw.render_now();
                    }
                }
            });
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            DOCK_CTX.with(|cell| {
                if let Ok(mut b) = cell.try_borrow_mut() {
                    if let Some(dw) = b.as_mut() {
                        dw.hover_tracking = false;
                        dw.state.hover_x = None;
                        dw.state.hovered_index = None;
                        dw.hovered_status = None;
                        dw.render_now();
                    }
                }
            });
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let _ = ScreenToClient(hwnd, &mut pt);
            let tx_cmd = DOCK_CTX.with(|cell| {
                let Ok(b) = cell.try_borrow() else { return None };
                let dw = b.as_ref()?;
                let lx = pt.x as f32 / dw.scale;
                let ly = pt.y as f32 / dw.scale;
                if !point_in_rect(lx, ly, dw.last_status_rect) {
                    return None;
                }
                let step: i32 = if delta > 0 { 5 } else { -5 };
                let next = (dw.controls.volume_pct as i32 + step).clamp(0, 100) as u8;
                Some((dw.app_tx.clone(), next))
            });
            if let Some((tx, next)) = tx_cmd {
                let _ = tx.send(AppEvent::DockControlCommand(ControlCommand::SetVolume(next)));
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let (plan, app_tx) = DOCK_CTX.with(|cell| {
                let Ok(mut b) = cell.try_borrow_mut() else {
                    return (LeftClickPlan::None, None);
                };
                let Some(dw) = b.as_mut() else {
                    return (LeftClickPlan::None, None);
                };
                let lx = px / dw.scale;
                let ly = py / dw.scale;
                if let Some(idx) = hit_item_index(&dw.last_layouts, lx, ly) {
                    if let (Some(item), Some(layout)) = (
                        dw.state.items.get(idx),
                        dw.last_layouts.iter().find(|l| l.index == idx),
                    ) {
                        if item.exe_key == START_MENU_KEY {
                            return (LeftClickPlan::ToggleStartMenu, None);
                        } else if item.windows.is_empty() {
                            return (
                                LeftClickPlan::Launch(item.exe_path.clone()),
                                Some(dw.app_tx.clone()),
                            );
                        } else if item.windows.len() == 1 {
                            return (
                                LeftClickPlan::ToggleSingle(
                                    item.windows[0].hwnd,
                                    item.is_foreground,
                                ),
                                Some(dw.app_tx.clone()),
                            );
                        } else {
                            return (
                                LeftClickPlan::PickWindow {
                                    exe_path: item.exe_path.clone(),
                                    windows: item.windows.clone(),
                                    fg_hwnd: dw.foreground_hwnd,
                                    anchor_x_dip: layout.cx,
                                    anchor_y_dip: layout.icon_rect.top - 6.0,
                                    scale: dw.scale,
                                },
                                Some(dw.app_tx.clone()),
                            );
                        }
                    }
                } else if let Some(sp) = hit_status_part(&dw.status_hits, lx, ly) {
                    let anchor_dip_x = if sp == StatusPart::TrayOverflow {
                        dw.status_hits
                            .iter()
                            .find(|(_, p)| *p == StatusPart::TrayOverflow)
                            .map(|(r, _)| (r.left + r.right) * 0.5)
                            .unwrap_or((dw.last_status_rect.left + dw.last_status_rect.right) * 0.5)
                    } else {
                        (dw.last_status_rect.left + dw.last_status_rect.right) * 0.5
                    };
                    let mut anchor = POINT {
                        x: (anchor_dip_x * dw.scale).round() as i32,
                        y: (dw.last_status_rect.top * dw.scale).round() as i32,
                    };
                    let _ = ClientToScreen(hwnd, &mut anchor);
                    let plan = match sp {
                        StatusPart::TrayOverflow => {
                            let expected = NativePopupKind::TrayOverflow;
                            let open_now = foreground_native_popup();
                            let match_age = dw
                                .last_popup_seen
                                .filter(|(k, _)| *k == expected)
                                .map(|(_, t)| t.elapsed());
                            match decide_popup_click(open_now, match_age, expected) {
                                PopupClickAction::Close => {
                                    dw.last_popup_seen = None;
                                    LeftClickPlan::CloseNativePopup(
                                        "TopLevelWindowForOverflowXamlIsland",
                                    )
                                }
                                PopupClickAction::Ignore => {
                                    dw.last_popup_seen = None;
                                    LeftClickPlan::None
                                }
                                PopupClickAction::Open => {
                                    LeftClickPlan::StatusCmd(ControlCommand::ToggleTrayOverflow {
                                        anchor_x: anchor.x,
                                        dock_top: anchor.y,
                                    })
                                }
                            }
                        }
                        StatusPart::Wifi
                        | StatusPart::Bluetooth
                        | StatusPart::Volume
                        | StatusPart::Battery => {
                            let expected = NativePopupKind::QuickSettings;
                            let open_now = foreground_native_popup();
                            let match_age = dw
                                .last_popup_seen
                                .filter(|(k, _)| *k == expected)
                                .map(|(_, t)| t.elapsed());
                            match decide_popup_click(open_now, match_age, expected) {
                                PopupClickAction::Close => {
                                    dw.last_popup_seen = None;
                                    LeftClickPlan::CloseNativePopup("ControlCenterWindow")
                                }
                                PopupClickAction::Ignore => {
                                    dw.last_popup_seen = None;
                                    LeftClickPlan::None
                                }
                                PopupClickAction::Open => {
                                    LeftClickPlan::StatusCmd(ControlCommand::ToggleQuickSettings {
                                        anchor_x: anchor.x,
                                        dock_top: anchor.y,
                                    })
                                }
                            }
                        }
                        StatusPart::Clock => LeftClickPlan::StatusOpenTab(ExpandedTab::Calendar),
                    };
                    return (plan, Some(dw.app_tx.clone()));
                }
                (LeftClickPlan::None, None)
            });

            match plan {
                LeftClickPlan::Launch(path) => launch_app(&path),
                LeftClickPlan::ToggleSingle(h, fg) => activate_or_minimize_app(h, fg),
                LeftClickPlan::PickWindow {
                    exe_path,
                    windows,
                    fg_hwnd,
                    anchor_x_dip,
                    anchor_y_dip,
                    scale,
                } => {
                    show_window_picker_popup(
                        hwnd,
                        &exe_path,
                        &windows,
                        fg_hwnd,
                        anchor_x_dip,
                        anchor_y_dip,
                        scale,
                    );
                }
                LeftClickPlan::StatusOpenTab(tab) => {
                    if let Some(tx) = app_tx {
                        let _ = tx.send(AppEvent::OpenIslandTab(tab));
                    }
                }
                LeftClickPlan::StatusCmd(cmd) => {
                    if let Some(tx) = app_tx {
                        let _ = tx.send(AppEvent::DockControlCommand(cmd));
                    }
                }
                LeftClickPlan::CloseNativePopup(cls) => {
                    crate::services::controls::close_native_popup(cls);
                }
                LeftClickPlan::ToggleStartMenu => {
                    crate::services::controls::toggle_start_menu();
                }
                LeftClickPlan::None => {}
            }
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let (plan, app_tx) = DOCK_CTX.with(|cell| {
                let Ok(b) = cell.try_borrow() else {
                    return (RightClickPlan::BarMenu, None);
                };
                let Some(dw) = b.as_ref() else {
                    return (RightClickPlan::BarMenu, None);
                };
                let lx = px / dw.scale;
                let ly = py / dw.scale;
                if let Some(idx) = hit_item_index(&dw.last_layouts, lx, ly) {
                    if let Some(item) = dw.state.items.get(idx) {
                        if item.exe_key == START_MENU_KEY {
                            return (RightClickPlan::WinXMenu, None);
                        }
                        return (
                            RightClickPlan::ItemMenu {
                                exe_path: item.exe_path.clone(),
                                pinned: item.pinned,
                                windows: item.windows.clone(),
                                fg_hwnd: dw.foreground_hwnd,
                            },
                            Some(dw.app_tx.clone()),
                        );
                    }
                } else if let Some(sp) = hit_status_part(&dw.status_hits, lx, ly) {
                    let mut anchor = POINT {
                        x: (((dw.last_status_rect.left + dw.last_status_rect.right) * 0.5)
                            * dw.scale)
                            .round() as i32,
                        y: (dw.last_status_rect.top * dw.scale).round() as i32,
                    };
                    let _ = ClientToScreen(hwnd, &mut anchor);
                    let cmd = match sp {
                        StatusPart::Wifi => Some(ControlCommand::OpenQuickWifi {
                            anchor_x: anchor.x,
                            dock_top: anchor.y,
                        }),
                        StatusPart::Bluetooth => Some(ControlCommand::OpenQuickBluetooth {
                            anchor_x: anchor.x,
                            dock_top: anchor.y,
                        }),
                        StatusPart::Volume => Some(ControlCommand::ToggleMute),
                        StatusPart::Battery => Some(ControlCommand::OpenPower),
                        _ => None,
                    };
                    if let Some(c) = cmd {
                        return (RightClickPlan::StatusCmd(c), Some(dw.app_tx.clone()));
                    }
                }
                (RightClickPlan::BarMenu, Some(dw.app_tx.clone()))
            });

            match plan {
                RightClickPlan::ItemMenu {
                    exe_path,
                    pinned,
                    windows,
                    fg_hwnd,
                } => {
                    if show_item_menu_popup(hwnd, &exe_path, pinned, &windows, fg_hwnd)
                        == Some(CMD_DOCK_PIN)
                    {
                        DOCK_CTX.with(|cell| {
                            if let Ok(mut b) = cell.try_borrow_mut() {
                                if let Some(dw) = b.as_mut() {
                                    dw.toggle_pin(&exe_path);
                                }
                            }
                        });
                    }
                }
                RightClickPlan::StatusCmd(cmd) => {
                    if let Some(tx) = app_tx {
                        let _ = tx.send(AppEvent::DockControlCommand(cmd));
                    }
                }
                RightClickPlan::BarMenu => {
                    if let Some(tx) = app_tx {
                        show_bar_menu_popup(hwnd, &tx);
                    }
                }
                RightClickPlan::WinXMenu => {
                    crate::services::controls::open_win_x_menu();
                }
            }
            return LRESULT(0);
        }
        WM_TIMER => {
            if wparam.0 == TIMER_DOCK_ANIM {
                DOCK_CTX.with(|cell| {
                    if let Ok(mut b) = cell.try_borrow_mut() {
                        if let Some(dw) = b.as_mut() {
                            dw.render_now();
                        }
                    }
                });
            }
            return LRESULT(0);
        }
        windows::Win32::UI::WindowsAndMessaging::WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as f32;
            if new_dpi >= 48.0 {
                DOCK_CTX.with(|cell| {
                    if let Ok(mut b) = cell.try_borrow_mut() {
                        if let Some(dw) = b.as_mut() {
                            dw.scale = new_dpi / 96.0;
                            dw.reposition();
                            dw.recreate_dcomp();
                            dw.render_now();
                        }
                    }
                });
            }
            return LRESULT(0);
        }
        windows::Win32::UI::WindowsAndMessaging::WM_DISPLAYCHANGE => {
            DOCK_CTX.with(|cell| {
                if let Ok(mut b) = cell.try_borrow_mut() {
                    if let Some(dw) = b.as_mut() {
                        dw.reposition();
                        dw.recreate_dcomp();
                        dw.render_now();
                    }
                }
            });
            return LRESULT(0);
        }
        WM_DESTROY => {
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decide_popup_click_closes_when_open_ignores_recent_dismiss_and_opens_otherwise() {
        assert_eq!(
            decide_popup_click(
                Some(NativePopupKind::QuickSettings),
                Some(Duration::from_millis(50)),
                NativePopupKind::QuickSettings,
            ),
            PopupClickAction::Close
        );
        assert_eq!(
            decide_popup_click(
                None,
                Some(Duration::from_millis(100)),
                NativePopupKind::TrayOverflow,
            ),
            PopupClickAction::Ignore
        );
        assert_eq!(
            decide_popup_click(
                None,
                Some(Duration::from_millis(500)),
                NativePopupKind::TrayOverflow,
            ),
            PopupClickAction::Open
        );
        assert_eq!(
            decide_popup_click(
                Some(NativePopupKind::QuickSettings),
                Some(Duration::from_millis(500)),
                NativePopupKind::TrayOverflow,
            ),
            PopupClickAction::Open
        );
    }
}
