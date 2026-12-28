use super::dcomp::DCompContext;
use super::renderer::{
    color, inset, BORDER_GLASS_RIM, BORDER_GLASS_RIM_ALPHA, BORDER_GLASS_TOP_SHEEN_ALPHA,
    BORDER_HAIRLINE, SURFACE_BASE, SURFACE_ELEVATED, SURFACE_GLASS_TINT, TEXT_PRIMARY,
};
use super::tray::{CMD_OPEN_SETTINGS, CMD_QUIT, CMD_RESTORE_TASKBAR};
use super::wide;
use crate::config::{config_path, AppConfig};
use crate::events::AppEvent;
use crate::services::dock::{
    activate_or_minimize_app, close_app_windows, exe_key, extract_app_icon, launch_app,
    restore_windows_taskbar, RunningApp,
};
use crate::state::dock::{DockItem, DockItemLayout, DockState, DOCK_WIN_HEIGHT};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::mpsc::Sender;
use std::time::Instant;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1RenderTarget, ID2D1SolidColorBrush, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteTextFormat, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_READING_DIRECTION_LEFT_TO_RIGHT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateRoundRectRgn, DeleteObject, ScreenToClient, SetWindowRgn,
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
    SW_HIDE, SW_SHOWNA, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_DESTROY,
    WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_NCHITTEST, WM_NULL, WM_RBUTTONUP, WM_SETCURSOR, WM_TIMER,
    WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};

const TIMER_DOCK_ANIM: usize = 20;
const CMD_DOCK_OPEN: usize = 2001;
const CMD_DOCK_PIN: usize = 2002;
const CMD_DOCK_CLOSE: usize = 2003;
const ACCENT_EMERALD: u32 = 0x34D399;

pub struct DockWindow {
    hwnd: HWND,
    scale: f32,
    win_w_dip: f32,
    dcomp: Option<DCompContext>,
    cached_brush: Option<ID2D1SolidColorBrush>,
    fmt_tooltip: IDWriteTextFormat,
    fmt_monogram: IDWriteTextFormat,
    icon_cache: HashMap<String, Option<ID2D1Bitmap>>,
    state: DockState,
    config: AppConfig,
    running_apps: Vec<RunningApp>,
    foreground_exe: Option<String>,
    slim_context: bool,
    os_transparency: bool,
    os_reduced_motion: bool,
    app_tx: Sender<AppEvent>,

    last_bar_rect: D2D_RECT_F,
    last_layouts: Vec<DockItemLayout>,
    last_rgn_key: Option<(i32, i32, i32, i32)>,
    last_backdrop_key: Option<(bool, i32, i32, i32, i32)>,
    last_frame_at: Instant,
    anim_timer_running: bool,
    hover_tracking: bool,
    window_shown: bool,
    leave_hide_ticks: u8,
}

thread_local! {
    static DOCK_CTX: RefCell<Option<DockWindow>> = const { RefCell::new(None) };
    static DOCK_CLASS_READY: RefCell<bool> = const { RefCell::new(false) };
}

fn make_text_fmt(dw: &IDWriteFactory, size: f32, weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT) -> windows::core::Result<IDWriteTextFormat> {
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
        let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        let _ = fmt.SetReadingDirection(DWRITE_READING_DIRECTION_LEFT_TO_RIGHT);
        Ok(fmt)
    }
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
            sw.min(1280),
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
    let win_w_dip = (sw as f32 / scale).min(1280.0).max(320.0);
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
    let (Ok(fmt_tooltip), Ok(fmt_monogram)) = (
        make_text_fmt(&dcomp.dwrite_factory, 11.5, DWRITE_FONT_WEIGHT_SEMI_BOLD),
        make_text_fmt(&dcomp.dwrite_factory, 18.0, DWRITE_FONT_WEIGHT_BOLD),
    ) else {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return None;
    };

    let mut state = DockState::new();
    state.sync_items(&config.dock.pinned_apps, &[], None);

    let mut dw = DockWindow {
        hwnd,
        scale,
        win_w_dip,
        dcomp: Some(dcomp),
        cached_brush: None,
        fmt_tooltip,
        fmt_monogram,
        icon_cache: HashMap::new(),
        state,
        config,
        running_apps: Vec::new(),
        foreground_exe: None,
        slim_context: false,
        os_transparency,
        os_reduced_motion,
        app_tx,
        last_bar_rect: D2D_RECT_F::default(),
        last_layouts: Vec::new(),
        last_rgn_key: None,
        last_backdrop_key: None,
        last_frame_at: Instant::now(),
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

pub fn update_apps(apps: Vec<RunningApp>, foreground_exe: Option<String>) {
    DOCK_CTX.with(|cell| {
        if let Ok(mut b) = cell.try_borrow_mut() {
            if let Some(dw) = b.as_mut() {
                dw.running_apps = apps;
                dw.foreground_exe = foreground_exe;
                dw.state.sync_items(
                    &dw.config.dock.pinned_apps,
                    &dw.running_apps,
                    dw.foreground_exe.as_deref(),
                );
                dw.render_now();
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
                );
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
        self.win_w_dip = (sw as f32 / self.scale).min(1280.0).max(320.0);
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
        if let Some(cached) = self.icon_cache.get(&item.exe_key) {
            return cached.clone();
        }
        let sample_hwnd = item.hwnds.first().copied();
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
        self.icon_cache.insert(item.exe_key.clone(), bmp.clone());
        bmp
    }

    fn render_now(&mut self) {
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

        let (bar_rect, divider_x, layouts) = self.state.compute_layout(self.win_w_dip, magnify);
        self.last_bar_rect = bar_rect;
        self.last_layouts = layouts.clone();

        // Pre-populate icon cache before borrowing dcomp context mutably in draw.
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

        unsafe {
            let (shell_hex, shell_alpha) = if glass_active {
                (SURFACE_GLASS_TINT, 0.72)
            } else {
                (SURFACE_BASE, 0.97)
            };
            let brush = if let Some(b) = &self.cached_brush {
                b.SetColor(&color(shell_hex, shell_alpha));
                b.clone()
            } else {
                match ID2D1RenderTarget::CreateSolidColorBrush(
                    ctx,
                    &color(shell_hex, shell_alpha),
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

            // Dock glass shell + specular rim.
            let rr = D2D1_ROUNDED_RECT {
                rect: bar_rect,
                radiusX: radius,
                radiusY: radius,
            };
            ctx.FillRoundedRectangle(&rr, &brush);
            if glass_active {
                let ir = inset(bar_rect, 0.5, 0.5);
                brush.SetColor(&color(BORDER_GLASS_RIM, BORDER_GLASS_RIM_ALPHA));
                ctx.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: ir,
                        radiusX: radius - 0.5,
                        radiusY: radius - 0.5,
                    },
                    &brush,
                    1.0,
                    None,
                );
                if bar_rect.right - bar_rect.left > radius * 2.0 + 4.0 {
                    brush.SetColor(&color(BORDER_GLASS_RIM, BORDER_GLASS_TOP_SHEEN_ALPHA));
                    ctx.DrawLine(
                        D2D_POINT_2F {
                            x: bar_rect.left + radius,
                            y: bar_rect.top + 1.0,
                        },
                        D2D_POINT_2F {
                            x: bar_rect.right - radius,
                            y: bar_rect.top + 1.0,
                        },
                        &brush,
                        1.0,
                        None,
                    );
                }
            } else {
                brush.SetColor(&color(BORDER_HAIRLINE, 1.0));
                ctx.DrawRoundedRectangle(&rr, &brush, 1.0, None);
            }

            // Vertical divider between pinned and running-only apps.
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

            // Icons + active indicator dots.
            for (layout, item) in layouts.iter().zip(self.state.items.iter()) {
                if let Some(Some(bmp)) = bitmaps.get(layout.index) {
                    ID2D1RenderTarget::DrawBitmap(
                        ctx,
                        bmp,
                        Some(&layout.icon_rect),
                        1.0,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        None,
                    );
                } else {
                    brush.SetColor(&color(SURFACE_ELEVATED, 0.95));
                    let sq = D2D1_ROUNDED_RECT {
                        rect: layout.icon_rect,
                        radiusX: layout.size * 0.24,
                        radiusY: layout.size * 0.24,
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

                if !item.hwnds.is_empty() {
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

            // Floating tooltip above hovered icon.
            let mut tooltip_rect: Option<D2D_RECT_F> = None;
            if let Some(hi) = self.state.hovered_index {
                if let (Some(layout), Some(item)) = (layouts.get(hi), self.state.items.get(hi)) {
                    let tw = ((item.label.chars().count() as f32 * 6.8) + 20.0).clamp(52.0, 180.0);
                    let th = 22.0f32;
                    let tx = (layout.cx - tw * 0.5).clamp(4.0, self.win_w_dip - tw - 4.0);
                    let ty = (layout.icon_rect.top - th - 8.0).max(2.0);
                    let tr = D2D_RECT_F {
                        left: tx,
                        top: ty,
                        right: tx + tw,
                        bottom: ty + th,
                    };
                    tooltip_rect = Some(tr);
                    let trr = D2D1_ROUNDED_RECT {
                        rect: tr,
                        radiusX: 11.0,
                        radiusY: 11.0,
                    };
                    brush.SetColor(&color(SURFACE_GLASS_TINT, 0.90));
                    ctx.FillRoundedRectangle(&trr, &brush);
                    brush.SetColor(&color(BORDER_GLASS_RIM, 0.22));
                    ctx.DrawRoundedRectangle(&trr, &brush, 1.0, None);
                    let w: Vec<u16> = item.label.encode_utf16().collect();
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
            }

            // Hit/click-through window region covers the bar, tallest magnified icon, and tooltip.
            let mut rgn_left_dip = bar_rect.left;
            let mut rgn_right_dip = bar_rect.right;
            let mut top_dip = layouts
                .iter()
                .map(|l| l.icon_rect.top)
                .fold(bar_rect.top, f32::min);
            if let Some(tr) = tooltip_rect {
                top_dip = top_dip.min(tr.top);
                rgn_left_dip = rgn_left_dip.min(tr.left);
                rgn_right_dip = rgn_right_dip.max(tr.right);
            }
            let rgn_l = ((rgn_left_dip * self.scale).floor() as i32 - 2).max(0);
            let rgn_t = ((top_dip * self.scale).floor() as i32 - 2).max(0);
            let rgn_r = (rgn_right_dip * self.scale).ceil() as i32 + 2;
            let rgn_b = (bar_rect.bottom * self.scale).ceil() as i32 + 2;
            let rgn_key = (rgn_l, rgn_t, rgn_r, rgn_b);
            if self.last_rgn_key != Some(rgn_key) {
                let rad = (18.0 * self.scale).ceil() as i32;
                let rgn = CreateRoundRectRgn(rgn_l, rgn_t, rgn_r, rgn_b, rad * 2, rad * 2);
                if SetWindowRgn(self.hwnd, rgn, false) == 0 {
                    let _ = DeleteObject(rgn);
                }
                self.last_rgn_key = Some(rgn_key);
            }
        }

        // Update GPU backdrop blur strictly on the Dock shell.
        let bd_key = (
            glass_active,
            bar_rect.left.floor() as i32,
            bar_rect.top.floor() as i32,
            bar_rect.right.ceil() as i32,
            bar_rect.bottom.ceil() as i32,
        );
        if self.last_backdrop_key != Some(bd_key) {
            dcomp.update_backdrop(glass_active, bar_rect, radius, false, None);
            self.last_backdrop_key = Some(bd_key);
        }

        let need_recreate = match dcomp.end_draw_and_present() {
            Ok(lost) => lost,
            Err(_) => true,
        };
        if need_recreate {
            self.recreate_dcomp();
        }
        self.sync_anim_timer(moving);
    }

    fn toggle_pin(&mut self, index: usize) {
        let Some(item) = self.state.items.get(index).cloned() else {
            return;
        };
        let key = exe_key(&item.exe_path);
        if let Some(pos) = self
            .config
            .dock
            .pinned_apps
            .iter()
            .position(|p| exe_key(p) == key)
        {
            self.config.dock.pinned_apps.remove(pos);
        } else {
            self.config.dock.pinned_apps.push(item.exe_path);
        }
        let _ = self.config.save(&config_path());
        self.state.sync_items(
            &self.config.dock.pinned_apps,
            &self.running_apps,
            self.foreground_exe.as_deref(),
        );
        self.render_now();
    }

    fn show_item_menu(&mut self, index: usize) {
        let Some(item) = self.state.items.get(index).cloned() else {
            return;
        };
        unsafe {
            let Ok(menu) = CreatePopupMenu() else { return };
            let open_lbl = wide("Buka jendela baru");
            let pin_lbl = wide(if item.pinned {
                "Lepas dari Dock"
            } else {
                "Pin ke Dock"
            });
            let close_lbl = wide("Tutup aplikasi");
            let _ = AppendMenuW(menu, MF_STRING, CMD_DOCK_OPEN, PCWSTR(open_lbl.as_ptr()));
            let _ = AppendMenuW(menu, MF_STRING, CMD_DOCK_PIN, PCWSTR(pin_lbl.as_ptr()));
            if !item.hwnds.is_empty() {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                let _ = AppendMenuW(menu, MF_STRING, CMD_DOCK_CLOSE, PCWSTR(close_lbl.as_ptr()));
            }
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
            let _ = PostMessageW(self.hwnd, WM_NULL, WPARAM(0), LPARAM(0));
            match cmd.0 as usize {
                CMD_DOCK_OPEN => launch_app(&item.exe_path),
                CMD_DOCK_PIN => self.toggle_pin(index),
                CMD_DOCK_CLOSE => close_app_windows(&item.hwnds),
                _ => {}
            }
        }
    }

    fn show_bar_menu(&mut self) {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else { return };
            let dash_lbl = wide("Buka Dashboard...");
            let restore_lbl = wide("Kembalikan Taskbar Windows");
            let quit_lbl = wide("Keluar");
            let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN_SETTINGS, PCWSTR(dash_lbl.as_ptr()));
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                CMD_RESTORE_TASKBAR,
                PCWSTR(restore_lbl.as_ptr()),
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT, PCWSTR(quit_lbl.as_ptr()));
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
            let _ = PostMessageW(self.hwnd, WM_NULL, WPARAM(0), LPARAM(0));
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
                    let _ = self.app_tx.send(AppEvent::RestoreWindowsTaskbar);
                }
                CMD_QUIT => {
                    restore_windows_taskbar();
                    PostQuitMessage(0);
                }
                _ => {}
            }
        }
    }
}

fn hit_item_index(layouts: &[DockItemLayout], x: f32, y: f32) -> Option<usize> {
    layouts
        .iter()
        .find(|l| {
            x >= l.hit_rect.left
                && x <= l.hit_rect.right
                && y >= l.hit_rect.top
                && y <= l.hit_rect.bottom
        })
        .map(|l| l.index)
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
                let in_bar = lx >= dw.last_bar_rect.left
                    && lx <= dw.last_bar_rect.right
                    && ly >= dw.last_bar_rect.top
                    && ly <= dw.last_bar_rect.bottom;
                in_bar || hit_item_index(&dw.last_layouts, lx, ly).is_some()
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
            let on_item = DOCK_CTX.with(|cell| {
                let Ok(b) = cell.try_borrow() else {
                    return false;
                };
                let Some(dw) = b.as_ref() else {
                    return false;
                };
                hit_item_index(&dw.last_layouts, pt.x as f32 / dw.scale, pt.y as f32 / dw.scale)
                    .is_some()
            });
            if let Ok(c) = LoadCursorW(None, if on_item { IDC_HAND } else { IDC_ARROW }) {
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
                        dw.state.hover_x = Some(lx - dw.win_w_dip * 0.5);
                        dw.state.hovered_index = hit_item_index(&dw.last_layouts, lx, ly);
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
                        dw.render_now();
                    }
                }
            });
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            DOCK_CTX.with(|cell| {
                if let Ok(b) = cell.try_borrow() {
                    if let Some(dw) = b.as_ref() {
                        if let Some(idx) = hit_item_index(
                            &dw.last_layouts,
                            px / dw.scale,
                            py / dw.scale,
                        ) {
                            if let Some(item) = dw.state.items.get(idx) {
                                if item.hwnds.is_empty() {
                                    launch_app(&item.exe_path);
                                } else {
                                    activate_or_minimize_app(&item.hwnds, item.is_foreground);
                                }
                            }
                        }
                    }
                }
            });
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            DOCK_CTX.with(|cell| {
                if let Ok(mut b) = cell.try_borrow_mut() {
                    if let Some(dw) = b.as_mut() {
                        if let Some(idx) = hit_item_index(
                            &dw.last_layouts,
                            px / dw.scale,
                            py / dw.scale,
                        ) {
                            dw.show_item_menu(idx);
                        } else {
                            dw.show_bar_menu();
                        }
                    }
                }
            });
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
