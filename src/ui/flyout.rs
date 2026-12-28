use super::dcomp::DCompContext;
use super::renderer::{
    color, inset, BORDER_GLASS_RIM, BORDER_GLASS_RIM_ALPHA, BORDER_GLASS_TOP_SHEEN_ALPHA,
    BORDER_HAIRLINE, SURFACE_BASE, SURFACE_ELEVATED, SURFACE_GLASS_TINT, TEXT_ERROR, TEXT_MUTED,
    TEXT_PRIMARY, TEXT_SECONDARY,
};
use super::wide;
use crate::events::AppEvent;
use crate::services::controls::{
    BtDeviceKind, ControlCommand, ControlsSnapshot, FlyoutData, WifiNetwork,
};
use std::cell::RefCell;
use std::sync::mpsc::Sender;
use std::time::Instant;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1Factory1, ID2D1RenderTarget, ID2D1SolidColorBrush, D2D1_ARC_SEGMENT,
    D2D1_ARC_SIZE_SMALL, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
    D2D1_SWEEP_DIRECTION_CLOCKWISE,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteTextFormat, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_REGULAR,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_READING_DIRECTION_LEFT_TO_RIGHT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Gdi::{CreateRoundRectRgn, DeleteObject, ScreenToClient, SetWindowRgn};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, SetFocus, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetSystemMetrics, LoadCursorW,
    RegisterClassW, SetCursor, SetForegroundWindow, SetWindowPos, ShowWindow, CS_HREDRAW,
    CS_VREDRAW, HWND_TOPMOST, IDC_ARROW, IDC_HAND, SM_CXSCREEN, SM_CYSCREEN, SWP_SHOWWINDOW,
    SW_HIDE, WA_INACTIVE, WM_ACTIVATE, WM_CAPTURECHANGED, WM_CHAR, WM_DESTROY, WM_DISPLAYCHANGE,
    WM_DPICHANGED, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_SETCURSOR, WNDCLASSW, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const FLYOUT_W_DIP: f32 = 304.0;
const FLYOUT_RADIUS: f32 = 18.0;
const MAC_BLUE: u32 = 0x0A84FF;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlyoutKind {
    Wifi,
    Bluetooth,
    Volume,
}

#[derive(Debug, Clone)]
enum FlyoutAction {
    ToggleWifi,
    DisconnectWifi,
    ClickWifiNetwork(WifiNetwork),
    PwToggleReveal,
    PwSubmit,
    PwCancel,
    OpenWifiSettings,
    ToggleBluetooth,
    OpenBluetoothSettings,
    ToggleMute,
    SelectAudioOutput(String),
    OpenSoundSettings,
}

struct HitItem {
    rect: D2D_RECT_F,
    action: FlyoutAction,
}

struct FlyoutWindow {
    hwnd: HWND,
    scale: f32,
    height_dip: f32,
    dcomp: Option<DCompContext>,
    cached_brush: Option<ID2D1SolidColorBrush>,
    fmt_title: IDWriteTextFormat,
    fmt_body: IDWriteTextFormat,
    fmt_body_med: IDWriteTextFormat,
    fmt_sub: IDWriteTextFormat,
    fmt_right: IDWriteTextFormat,
    fmt_center: IDWriteTextFormat,
    fmt_section: IDWriteTextFormat,

    open: bool,
    kind: FlyoutKind,
    opened_at: Instant,
    anchor_x: i32,
    dock_top: i32,
    glass_effect: bool,
    os_transparency: bool,
    controls: ControlsSnapshot,
    data: FlyoutData,
    scroll_offset: usize,
    hover_idx: Option<usize>,
    hits: Vec<HitItem>,
    slider_rect: Option<D2D_RECT_F>,
    dragging_volume: bool,
    last_vol_sent: Instant,

    pw_target: Option<WifiNetwork>,
    pw_text: String,
    pw_reveal: bool,
    last_rgn_key: Option<(i32, i32, i32)>,
    last_backdrop_key: Option<(bool, i32, i32)>,
    app_tx: Sender<AppEvent>,
}

thread_local! {
    static FLYOUT_CTX: RefCell<Option<FlyoutWindow>> = const { RefCell::new(None) };
    static FLYOUT_CLASS_READY: RefCell<bool> = const { RefCell::new(false) };
}

fn make_fmt(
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

fn point_in_rect(x: f32, y: f32, r: D2D_RECT_F) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

pub fn init_flyout(glass_effect: bool, os_transparency: bool, app_tx: Sender<AppEvent>) {
    let hinstance = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let class_name = wide("LilyLandFlyout");

    FLYOUT_CLASS_READY.with(|ready| {
        if !*ready.borrow() {
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(flyout_wnd_proc),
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

    let title = wide("Lily-Land Kontrol");
    let hwnd = match unsafe {
        CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            0,
            0,
            FLYOUT_W_DIP as i32,
            260,
            None,
            None,
            hinstance,
            None,
        )
    } {
        Ok(h) => h,
        Err(_) => return,
    };

    let dpi = unsafe {
        let d = GetDpiForWindow(hwnd);
        if d == 0 { 96.0 } else { d as f32 }
    };
    let scale = dpi / 96.0;
    let init_h = 260.0f32;
    let phys_w = (FLYOUT_W_DIP * scale).round().max(1.0) as u32;
    let phys_h = (init_h * scale).round().max(1.0) as u32;
    let dcomp = match DCompContext::new(hwnd, phys_w, phys_h, dpi) {
        Ok(c) => c,
        Err(_) => {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return;
        }
    };
    let dw_f = &dcomp.dwrite_factory;
    let (
        Ok(fmt_title),
        Ok(fmt_body),
        Ok(fmt_body_med),
        Ok(fmt_sub),
        Ok(fmt_right),
        Ok(fmt_center),
        Ok(fmt_section),
    ) = (
        make_fmt(dw_f, 14.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING),
        make_fmt(dw_f, 12.2, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_TEXT_ALIGNMENT_LEADING),
        make_fmt(dw_f, 12.2, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_LEADING),
        make_fmt(dw_f, 10.5, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_TEXT_ALIGNMENT_LEADING),
        make_fmt(dw_f, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_TRAILING),
        make_fmt(dw_f, 11.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER),
        make_fmt(dw_f, 11.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING),
    )
    else {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return;
    };

    let fw = FlyoutWindow {
        hwnd,
        scale,
        height_dip: init_h,
        dcomp: Some(dcomp),
        cached_brush: None,
        fmt_title,
        fmt_body,
        fmt_body_med,
        fmt_sub,
        fmt_right,
        fmt_center,
        fmt_section,
        open: false,
        kind: FlyoutKind::Wifi,
        opened_at: Instant::now(),
        anchor_x: 960,
        dock_top: 980,
        glass_effect,
        os_transparency,
        controls: ControlsSnapshot::default(),
        data: FlyoutData::default(),
        scroll_offset: 0,
        hover_idx: None,
        hits: Vec::new(),
        slider_rect: None,
        dragging_volume: false,
        last_vol_sent: Instant::now(),
        pw_target: None,
        pw_text: String::new(),
        pw_reveal: false,
        last_rgn_key: None,
        last_backdrop_key: None,
        app_tx,
    };

    FLYOUT_CTX.with(|cell| {
        *cell.borrow_mut() = Some(fw);
    });
}

pub fn shutdown_flyout() {
    FLYOUT_CTX.with(|cell| {
        if let Some(fw) = cell.borrow_mut().take() {
            unsafe {
                let _ = DestroyWindow(fw.hwnd);
            }
        }
    });
}

pub fn is_open() -> bool {
    FLYOUT_CTX.with(|cell| cell.try_borrow().ok().and_then(|b| b.as_ref().map(|f| f.open)).unwrap_or(false))
}

pub fn toggle_flyout(kind: FlyoutKind, anchor_x_screen: i32, dock_top_screen: i32) {
    let want_load = FLYOUT_CTX.with(|cell| {
        let Ok(mut b) = cell.try_borrow_mut() else {
            return None;
        };
        let Some(fw) = b.as_mut() else {
            return None;
        };
        if fw.open && fw.kind == kind && fw.opened_at.elapsed().as_millis() > 120 {
            fw.hide();
            return None;
        }
        fw.kind = kind;
        fw.anchor_x = anchor_x_screen;
        fw.dock_top = dock_top_screen;
        fw.scroll_offset = 0;
        fw.hover_idx = None;
        fw.pw_target = None;
        fw.pw_text.clear();
        fw.pw_reveal = false;
        fw.data.wifi_status_msg = None;
        fw.open = true;
        fw.opened_at = Instant::now();
        fw.render_now();
        unsafe {
            let _ = SetForegroundWindow(fw.hwnd);
            let _ = SetFocus(fw.hwnd);
        }
        Some(fw.app_tx.clone())
    });
    if let Some(tx) = want_load {
        let _ = tx.send(AppEvent::DockControlCommand(ControlCommand::LoadFlyoutData));
    }
}

pub fn update_controls(controls: ControlsSnapshot) {
    FLYOUT_CTX.with(|cell| {
        if let Ok(mut b) = cell.try_borrow_mut() {
            if let Some(fw) = b.as_mut() {
                if !fw.dragging_volume {
                    fw.controls = controls;
                } else {
                    let keep_vol = fw.controls.volume_pct;
                    let keep_mute = fw.controls.muted;
                    fw.controls = controls;
                    fw.controls.volume_pct = keep_vol;
                    fw.controls.muted = keep_mute;
                }
                if fw.open {
                    fw.render_now();
                }
            }
        }
    });
}

pub fn update_flyout_data(data: FlyoutData) {
    FLYOUT_CTX.with(|cell| {
        if let Ok(mut b) = cell.try_borrow_mut() {
            if let Some(fw) = b.as_mut() {
                fw.data = data;
                if fw.open {
                    fw.render_now();
                }
            }
        }
    });
}

pub fn update_theme(glass_effect: bool, os_transparency: bool) {
    FLYOUT_CTX.with(|cell| {
        if let Ok(mut b) = cell.try_borrow_mut() {
            if let Some(fw) = b.as_mut() {
                fw.glass_effect = glass_effect;
                fw.os_transparency = os_transparency;
                fw.last_backdrop_key = None;
                if fw.open {
                    fw.render_now();
                }
            }
        }
    });
}

impl FlyoutWindow {
    fn hide(&mut self) {
        self.open = false;
        self.dragging_volume = false;
        self.pw_target = None;
        self.pw_text.clear();
        self.hover_idx = None;
        if let Some(dc) = &self.dcomp {
            dc.hide_backdrop();
        }
        self.last_backdrop_key = None;
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    fn desired_height_dip(&self) -> f32 {
        match self.kind {
            FlyoutKind::Wifi => {
                if self.pw_target.is_some() {
                    return 204.0;
                }
                if !self.data.wifi_enabled {
                    return 136.0;
                }
                let vis_rows = self.data.wifi_networks.len().clamp(1, 6) as f32;
                let msg_h = if self.data.wifi_status_msg.is_some() { 22.0 } else { 0.0 };
                (54.0 + 24.0 + msg_h + vis_rows * 38.0 + 44.0).clamp(170.0, 384.0)
            }
            FlyoutKind::Bluetooth => {
                if !self.data.bluetooth_enabled {
                    return 136.0;
                }
                let vis_rows = self.data.bluetooth_devices.len().clamp(1, 5) as f32;
                (54.0 + 24.0 + vis_rows * 40.0 + 44.0).clamp(170.0, 350.0)
            }
            FlyoutKind::Volume => {
                let vis_rows = self.data.audio_outputs.len().clamp(1, 5) as f32;
                (52.0 + 42.0 + 26.0 + vis_rows * 36.0 + 44.0).clamp(196.0, 360.0)
            }
        }
    }

    fn recreate_dcomp(&mut self, height_dip: f32) {
        self.cached_brush = None;
        self.last_backdrop_key = None;
        self.dcomp = None;
        let phys_w = (FLYOUT_W_DIP * self.scale).round().max(1.0) as u32;
        let phys_h = (height_dip * self.scale).round().max(1.0) as u32;
        self.dcomp = DCompContext::new(self.hwnd, phys_w, phys_h, self.scale * 96.0).ok();
    }

    fn position_window(&mut self, height_dip: f32) {
        let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
        let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
        let phys_w = (FLYOUT_W_DIP * self.scale).round().max(1.0) as i32;
        let phys_h = (height_dip * self.scale).round().max(1.0) as i32;
        let margin = (8.0 * self.scale).round() as i32;
        let x = (self.anchor_x - phys_w / 2).clamp(margin, (sw - phys_w - margin).max(margin));
        let y = (self.dock_top - (10.0 * self.scale).round() as i32 - phys_h)
            .clamp(margin, (sh - phys_h - margin).max(margin));
        unsafe {
            let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, x, y, phys_w, phys_h, SWP_SHOWWINDOW);
        }
    }

    fn apply_volume_at(&mut self, x_dip: f32, force: bool) {
        let Some(sr) = self.slider_rect else { return };
        let w = (sr.right - sr.left).max(1.0);
        let pct = (((x_dip - sr.left) / w).clamp(0.0, 1.0) * 100.0).round() as u8;
        self.controls.volume_pct = pct;
        self.controls.muted = pct == 0;
        if force || self.last_vol_sent.elapsed().as_millis() >= 40 {
            self.last_vol_sent = Instant::now();
            let _ = self
                .app_tx
                .send(AppEvent::DockControlCommand(ControlCommand::SetVolume(pct)));
        }
        self.render_now();
    }

    fn render_now(&mut self) {
        if !self.open {
            return;
        }
        let target_h = self.desired_height_dip();
        let size_changed = (target_h - self.height_dip).abs() > 0.5;
        self.height_dip = target_h;
        self.position_window(target_h);
        if size_changed || self.dcomp.is_none() {
            self.recreate_dcomp(target_h);
        }
        let Some(dcomp) = self.dcomp.as_ref() else {
            return;
        };

        let glass_active =
            self.glass_effect && dcomp.has_backdrop_blur() && self.os_transparency;
        let win_rect = D2D_RECT_F {
            left: 0.0,
            top: 0.0,
            right: FLYOUT_W_DIP,
            bottom: target_h,
        };
        let mut new_hits = Vec::new();
        let mut new_slider: Option<D2D_RECT_F> = None;

        dcomp.begin_draw();
        let ctx = &dcomp.d2d_ctx;

        unsafe {
            let brush = if let Some(b) = &self.cached_brush {
                b.clone()
            } else {
                match ID2D1RenderTarget::CreateSolidColorBrush(
                    ctx,
                    &color(SURFACE_GLASS_TINT, 0.78),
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

            let (bg_hex, bg_alpha) = if glass_active {
                (SURFACE_GLASS_TINT, 0.78)
            } else {
                (SURFACE_BASE, 0.97)
            };
            let rr = D2D1_ROUNDED_RECT {
                rect: win_rect,
                radiusX: FLYOUT_RADIUS,
                radiusY: FLYOUT_RADIUS,
            };
            brush.SetColor(&color(bg_hex, bg_alpha));
            ctx.FillRoundedRectangle(&rr, &brush);
            if glass_active {
                let ir = inset(win_rect, 0.5, 0.5);
                brush.SetColor(&color(BORDER_GLASS_RIM, BORDER_GLASS_RIM_ALPHA));
                ctx.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: ir,
                        radiusX: FLYOUT_RADIUS - 0.5,
                        radiusY: FLYOUT_RADIUS - 0.5,
                    },
                    &brush,
                    1.0,
                    None,
                );
                brush.SetColor(&color(BORDER_GLASS_RIM, BORDER_GLASS_TOP_SHEEN_ALPHA));
                ctx.DrawLine(
                    D2D_POINT_2F {
                        x: FLYOUT_RADIUS,
                        y: 1.0,
                    },
                    D2D_POINT_2F {
                        x: FLYOUT_W_DIP - FLYOUT_RADIUS,
                        y: 1.0,
                    },
                    &brush,
                    1.0,
                    None,
                );
            } else {
                brush.SetColor(&color(BORDER_HAIRLINE, 1.0));
                ctx.DrawRoundedRectangle(&rr, &brush, 1.0, None);
            }

            match self.kind {
                FlyoutKind::Wifi => self.draw_wifi_panel(ctx, &dcomp.d2d_factory, &brush, &mut new_hits, target_h),
                FlyoutKind::Bluetooth => self.draw_bt_panel(ctx, &dcomp.d2d_factory, &brush, &mut new_hits, target_h),
                FlyoutKind::Volume => {
                    new_slider = self.draw_volume_panel(ctx, &dcomp.d2d_factory, &brush, &mut new_hits, target_h);
                }
            }

            let pw_i = (FLYOUT_W_DIP * self.scale).round() as i32;
            let ph_i = (target_h * self.scale).round() as i32;
            let rad_i = (FLYOUT_RADIUS * self.scale).ceil() as i32;
            let rgn_key = (pw_i, ph_i, rad_i);
            if self.last_rgn_key != Some(rgn_key) {
                let rgn = CreateRoundRectRgn(0, 0, pw_i, ph_i, rad_i * 2, rad_i * 2);
                if SetWindowRgn(self.hwnd, rgn, false) == 0 {
                    let _ = DeleteObject(rgn);
                }
                self.last_rgn_key = Some(rgn_key);
            }
        }

        self.hits = new_hits;
        self.slider_rect = new_slider;

        let bd_key = (glass_active, FLYOUT_W_DIP as i32, target_h.ceil() as i32);
        if self.last_backdrop_key != Some(bd_key) {
            dcomp.update_backdrop(glass_active, win_rect, FLYOUT_RADIUS, false, None);
            self.last_backdrop_key = Some(bd_key);
        }

        let need_recreate = dcomp.end_draw_and_present().unwrap_or(true);
        if need_recreate {
            self.recreate_dcomp(target_h);
        }
    }

    unsafe fn draw_text(
        &self,
        ctx: &ID2D1DeviceContext,
        text: &str,
        fmt: &IDWriteTextFormat,
        rect: D2D_RECT_F,
        brush: &ID2D1SolidColorBrush,
        hex: u32,
        alpha: f32,
    ) {
        let w: Vec<u16> = text.encode_utf16().collect();
        brush.SetColor(&color(hex, alpha));
        ctx.DrawText(&w, fmt, &rect, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, Default::default());
    }

    unsafe fn draw_mac_toggle(
        &self,
        ctx: &ID2D1DeviceContext,
        brush: &ID2D1SolidColorBrush,
        rect: D2D_RECT_F,
        on: bool,
    ) {
        let h = rect.bottom - rect.top;
        brush.SetColor(&color(if on { MAC_BLUE } else { BORDER_GLASS_RIM }, if on { 1.0 } else { 0.20 }));
        ctx.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect,
                radiusX: h * 0.5,
                radiusY: h * 0.5,
            },
            brush,
        );
        let r = (h - 4.0) * 0.5;
        let cx = if on { rect.right - 2.0 - r } else { rect.left + 2.0 + r };
        brush.SetColor(&color(TEXT_PRIMARY, 1.0));
        ctx.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F {
                    x: cx,
                    y: (rect.top + rect.bottom) * 0.5,
                },
                radiusX: r,
                radiusY: r,
            },
            brush,
        );
    }

    unsafe fn draw_divider(&self, ctx: &ID2D1DeviceContext, brush: &ID2D1SolidColorBrush, y: f32) {
        brush.SetColor(&color(BORDER_GLASS_RIM, 0.12));
        ctx.DrawLine(
            D2D_POINT_2F { x: 14.0, y },
            D2D_POINT_2F { x: FLYOUT_W_DIP - 14.0, y },
            brush,
            1.0,
            None,
        );
    }

    unsafe fn draw_hover_bg(
        &self,
        ctx: &ID2D1DeviceContext,
        brush: &ID2D1SolidColorBrush,
        rect: D2D_RECT_F,
        hit_index: usize,
    ) {
        if self.hover_idx == Some(hit_index) {
            brush.SetColor(&color(BORDER_GLASS_RIM, 0.10));
            ctx.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect,
                    radiusX: 9.0,
                    radiusY: 9.0,
                },
                brush,
            );
        }
    }

    unsafe fn draw_footer(
        &self,
        ctx: &ID2D1DeviceContext,
        brush: &ID2D1SolidColorBrush,
        label: &str,
        action: FlyoutAction,
        hits: &mut Vec<HitItem>,
        total_h: f32,
    ) {
        let fy = total_h - 40.0;
        self.draw_divider(ctx, brush, fy);
        let r = D2D_RECT_F {
            left: 10.0,
            top: fy + 5.0,
            right: FLYOUT_W_DIP - 10.0,
            bottom: total_h - 6.0,
        };
        let idx = hits.len();
        self.draw_hover_bg(ctx, brush, r, idx);
        self.draw_text(
            ctx,
            label,
            &self.fmt_body,
            inset(r, 8.0, 0.0),
            brush,
            TEXT_SECONDARY,
            1.0,
        );
        hits.push(HitItem { rect: r, action });
    }

    unsafe fn draw_wifi_panel(
        &self,
        ctx: &ID2D1DeviceContext,
        factory: &ID2D1Factory1,
        brush: &ID2D1SolidColorBrush,
        hits: &mut Vec<HitItem>,
        total_h: f32,
    ) {
        // Header + toggle.
        self.draw_text(
            ctx,
            "Wi-Fi",
            &self.fmt_title,
            D2D_RECT_F { left: 16.0, top: 14.0, right: 200.0, bottom: 40.0 },
            brush,
            TEXT_PRIMARY,
            1.0,
        );
        let tog_r = D2D_RECT_F {
            left: FLYOUT_W_DIP - 56.0,
            top: 16.0,
            right: FLYOUT_W_DIP - 16.0,
            bottom: 38.0,
        };
        self.draw_mac_toggle(ctx, brush, tog_r, self.data.wifi_enabled);
        hits.push(HitItem { rect: tog_r, action: FlyoutAction::ToggleWifi });
        self.draw_divider(ctx, brush, 48.0);

        if let Some(target) = &self.pw_target {
            // Inline password entry right inside the flyout.
            self.draw_text(
                ctx,
                &format!("Kata sandi untuk {}", target.ssid),
                &self.fmt_body_med,
                D2D_RECT_F { left: 16.0, top: 58.0, right: FLYOUT_W_DIP - 16.0, bottom: 82.0 },
                brush,
                TEXT_PRIMARY,
                1.0,
            );
            let box_r = D2D_RECT_F {
                left: 16.0,
                top: 90.0,
                right: FLYOUT_W_DIP - 16.0,
                bottom: 124.0,
            };
            brush.SetColor(&color(SURFACE_ELEVATED, 0.92));
            ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: box_r, radiusX: 9.0, radiusY: 9.0 }, brush);
            brush.SetColor(&color(MAC_BLUE, 0.85));
            ctx.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: box_r, radiusX: 9.0, radiusY: 9.0 }, brush, 1.2, None);

            let display = if self.pw_text.is_empty() {
                "Masukkan kata sandi...".to_string()
            } else if self.pw_reveal {
                self.pw_text.clone()
            } else {
                "•".repeat(self.pw_text.chars().count())
            };
            let txt_hex = if self.pw_text.is_empty() { TEXT_MUTED } else { TEXT_PRIMARY };
            self.draw_text(
                ctx,
                &display,
                &self.fmt_body,
                D2D_RECT_F { left: box_r.left + 10.0, top: box_r.top, right: box_r.right - 48.0, bottom: box_r.bottom },
                brush,
                txt_hex,
                1.0,
            );
            let rev_r = D2D_RECT_F { left: box_r.right - 46.0, top: box_r.top + 4.0, right: box_r.right - 6.0, bottom: box_r.bottom - 4.0 };
            self.draw_text(ctx, if self.pw_reveal { "Tutup" } else { "Lihat" }, &self.fmt_sub, rev_r, brush, TEXT_SECONDARY, 1.0);
            hits.push(HitItem { rect: rev_r, action: FlyoutAction::PwToggleReveal });

            let cancel_r = D2D_RECT_F { left: 16.0, top: 140.0, right: 146.0, bottom: 174.0 };
            let ok_r = D2D_RECT_F { left: 158.0, top: 140.0, right: FLYOUT_W_DIP - 16.0, bottom: 174.0 };
            brush.SetColor(&color(BORDER_GLASS_RIM, 0.14));
            ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: cancel_r, radiusX: 9.0, radiusY: 9.0 }, brush);
            self.draw_text(ctx, "Batal", &self.fmt_center, cancel_r, brush, TEXT_PRIMARY, 1.0);
            hits.push(HitItem { rect: cancel_r, action: FlyoutAction::PwCancel });

            let can_submit = self.pw_text.chars().count() >= 8;
            brush.SetColor(&color(MAC_BLUE, if can_submit { 1.0 } else { 0.42 }));
            ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: ok_r, radiusX: 9.0, radiusY: 9.0 }, brush);
            self.draw_text(ctx, "Sambungkan", &self.fmt_center, ok_r, brush, TEXT_PRIMARY, 1.0);
            hits.push(HitItem { rect: ok_r, action: FlyoutAction::PwSubmit });
            return;
        }

        if !self.data.wifi_enabled {
            self.draw_text(
                ctx,
                "Wi-Fi dimatikan",
                &self.fmt_body,
                D2D_RECT_F { left: 16.0, top: 56.0, right: FLYOUT_W_DIP - 16.0, bottom: 86.0 },
                brush,
                TEXT_MUTED,
                1.0,
            );
            self.draw_footer(ctx, brush, "Pengaturan Wi-Fi Lainnya...", FlyoutAction::OpenWifiSettings, hits, total_h);
            return;
        }

        let mut y = 54.0f32;
        if let Some(msg) = &self.data.wifi_status_msg {
            let is_err = msg.to_ascii_lowercase().contains("gagal")
                || msg.to_ascii_lowercase().contains("ditolak");
            self.draw_text(
                ctx,
                msg,
                &self.fmt_sub,
                D2D_RECT_F { left: 16.0, top: y, right: FLYOUT_W_DIP - 16.0, bottom: y + 18.0 },
                brush,
                if is_err { TEXT_ERROR } else { TEXT_SECONDARY },
                1.0,
            );
            y += 22.0;
        }
        self.draw_text(
            ctx,
            "Jaringan Tersedia",
            &self.fmt_section,
            D2D_RECT_F { left: 16.0, top: y, right: FLYOUT_W_DIP - 16.0, bottom: y + 20.0 },
            brush,
            TEXT_MUTED,
            1.0,
        );
        y += 24.0;

        if self.data.wifi_networks.is_empty() {
            self.draw_text(
                ctx,
                "Memindai jaringan...",
                &self.fmt_body,
                D2D_RECT_F { left: 16.0, top: y, right: FLYOUT_W_DIP - 16.0, bottom: y + 32.0 },
                brush,
                TEXT_MUTED,
                1.0,
            );
        } else {
            let max_vis = 6;
            let max_off = self.data.wifi_networks.len().saturating_sub(max_vis);
            let off = self.scroll_offset.min(max_off);
            for net in self.data.wifi_networks.iter().skip(off).take(max_vis) {
                let row_r = D2D_RECT_F {
                    left: 10.0,
                    top: y,
                    right: FLYOUT_W_DIP - 10.0,
                    bottom: y + 36.0,
                };
                let idx = hits.len();
                self.draw_hover_bg(ctx, brush, row_r, idx);

                // Circular macOS badge.
                let cx = row_r.left + 20.0;
                let cy = (row_r.top + row_r.bottom) * 0.5;
                brush.SetColor(&color(
                    if net.connected { MAC_BLUE } else { BORDER_GLASS_RIM },
                    if net.connected { 1.0 } else { 0.16 },
                ));
                ctx.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: 12.0, radiusY: 12.0 }, brush);
                draw_mini_wifi_glyph(ctx, factory, cx, cy + 2.0, brush);

                let text_r = if net.connected { row_r.right - 64.0 } else { row_r.right - 48.0 };
                self.draw_text(
                    ctx,
                    &net.ssid,
                    &self.fmt_body_med,
                    D2D_RECT_F { left: row_r.left + 40.0, top: row_r.top + 3.0, right: text_r, bottom: row_r.top + 20.0 },
                    brush,
                    TEXT_PRIMARY,
                    1.0,
                );
                let sub = if net.connected {
                    "Terhubung"
                } else if net.has_profile {
                    "Tersimpan"
                } else if net.secured {
                    "Terkunci"
                } else {
                    "Terbuka"
                };
                self.draw_text(
                    ctx,
                    sub,
                    &self.fmt_sub,
                    D2D_RECT_F { left: row_r.left + 40.0, top: row_r.top + 19.0, right: text_r, bottom: row_r.bottom - 3.0 },
                    brush,
                    if net.connected { MAC_BLUE } else { TEXT_MUTED },
                    1.0,
                );

                if net.connected {
                    let disc_r = D2D_RECT_F {
                        left: row_r.right - 56.0,
                        top: cy - 11.0,
                        right: row_r.right - 6.0,
                        bottom: cy + 11.0,
                    };
                    brush.SetColor(&color(BORDER_GLASS_RIM, 0.16));
                    ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: disc_r, radiusX: 11.0, radiusY: 11.0 }, brush);
                    self.draw_text(ctx, "Putus", &self.fmt_center, disc_r, brush, TEXT_PRIMARY, 1.0);
                    hits.push(HitItem { rect: disc_r, action: FlyoutAction::DisconnectWifi });
                } else {
                    if net.secured {
                        draw_lock_glyph(ctx, row_r.right - 36.0, cy, brush);
                    }
                    draw_signal_bars(ctx, row_r.right - 22.0, cy + 5.0, net.signal_pct, brush);
                    hits.push(HitItem {
                        rect: row_r,
                        action: FlyoutAction::ClickWifiNetwork(net.clone()),
                    });
                }
                y += 38.0;
            }
        }

        self.draw_footer(ctx, brush, "Pengaturan Wi-Fi Lainnya...", FlyoutAction::OpenWifiSettings, hits, total_h);
    }

    unsafe fn draw_bt_panel(
        &self,
        ctx: &ID2D1DeviceContext,
        factory: &ID2D1Factory1,
        brush: &ID2D1SolidColorBrush,
        hits: &mut Vec<HitItem>,
        total_h: f32,
    ) {
        self.draw_text(
            ctx,
            "Bluetooth",
            &self.fmt_title,
            D2D_RECT_F { left: 16.0, top: 14.0, right: 200.0, bottom: 40.0 },
            brush,
            TEXT_PRIMARY,
            1.0,
        );
        let tog_r = D2D_RECT_F {
            left: FLYOUT_W_DIP - 56.0,
            top: 16.0,
            right: FLYOUT_W_DIP - 16.0,
            bottom: 38.0,
        };
        self.draw_mac_toggle(ctx, brush, tog_r, self.data.bluetooth_enabled);
        hits.push(HitItem { rect: tog_r, action: FlyoutAction::ToggleBluetooth });
        self.draw_divider(ctx, brush, 48.0);

        if !self.data.bluetooth_enabled {
            self.draw_text(
                ctx,
                "Bluetooth dimatikan",
                &self.fmt_body,
                D2D_RECT_F { left: 16.0, top: 56.0, right: FLYOUT_W_DIP - 16.0, bottom: 86.0 },
                brush,
                TEXT_MUTED,
                1.0,
            );
            self.draw_footer(ctx, brush, "Tambah / Kelola Perangkat...", FlyoutAction::OpenBluetoothSettings, hits, total_h);
            return;
        }

        let mut y = 54.0f32;
        self.draw_text(
            ctx,
            "Perangkat",
            &self.fmt_section,
            D2D_RECT_F { left: 16.0, top: y, right: FLYOUT_W_DIP - 16.0, bottom: y + 20.0 },
            brush,
            TEXT_MUTED,
            1.0,
        );
        y += 24.0;

        if self.data.bluetooth_devices.is_empty() {
            self.draw_text(
                ctx,
                "Belum ada perangkat terpasang",
                &self.fmt_body,
                D2D_RECT_F { left: 16.0, top: y, right: FLYOUT_W_DIP - 16.0, bottom: y + 32.0 },
                brush,
                TEXT_MUTED,
                1.0,
            );
        } else {
            let max_vis = 5;
            let max_off = self.data.bluetooth_devices.len().saturating_sub(max_vis);
            let off = self.scroll_offset.min(max_off);
            for dev in self.data.bluetooth_devices.iter().skip(off).take(max_vis) {
                let row_r = D2D_RECT_F {
                    left: 10.0,
                    top: y,
                    right: FLYOUT_W_DIP - 10.0,
                    bottom: y + 38.0,
                };
                let idx = hits.len();
                self.draw_hover_bg(ctx, brush, row_r, idx);

                let cx = row_r.left + 20.0;
                let cy = (row_r.top + row_r.bottom) * 0.5;
                brush.SetColor(&color(
                    if dev.connected { MAC_BLUE } else { BORDER_GLASS_RIM },
                    if dev.connected { 1.0 } else { 0.16 },
                ));
                ctx.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: 12.0, radiusY: 12.0 }, brush);
                draw_bt_device_glyph(ctx, factory, dev.kind, cx, cy, brush);

                self.draw_text(
                    ctx,
                    &dev.name,
                    &self.fmt_body_med,
                    D2D_RECT_F { left: row_r.left + 40.0, top: row_r.top + 3.0, right: row_r.right - 10.0, bottom: row_r.top + 20.0 },
                    brush,
                    TEXT_PRIMARY,
                    1.0,
                );
                self.draw_text(
                    ctx,
                    if dev.connected { "Terhubung" } else { "Terpasang" },
                    &self.fmt_sub,
                    D2D_RECT_F { left: row_r.left + 40.0, top: row_r.top + 20.0, right: row_r.right - 10.0, bottom: row_r.bottom - 3.0 },
                    brush,
                    if dev.connected { MAC_BLUE } else { TEXT_MUTED },
                    1.0,
                );
                hits.push(HitItem { rect: row_r, action: FlyoutAction::OpenBluetoothSettings });
                y += 40.0;
            }
        }

        self.draw_footer(ctx, brush, "Tambah / Kelola Perangkat...", FlyoutAction::OpenBluetoothSettings, hits, total_h);
    }

    unsafe fn draw_volume_panel(
        &self,
        ctx: &ID2D1DeviceContext,
        factory: &ID2D1Factory1,
        brush: &ID2D1SolidColorBrush,
        hits: &mut Vec<HitItem>,
        total_h: f32,
    ) -> Option<D2D_RECT_F> {
        let pct = if self.controls.muted { 0 } else { self.controls.volume_pct };
        self.draw_text(
            ctx,
            "Suara",
            &self.fmt_title,
            D2D_RECT_F { left: 16.0, top: 14.0, right: 160.0, bottom: 40.0 },
            brush,
            TEXT_PRIMARY,
            1.0,
        );
        self.draw_text(
            ctx,
            &format!("{pct}%"),
            &self.fmt_right,
            D2D_RECT_F { left: 170.0, top: 14.0, right: FLYOUT_W_DIP - 80.0, bottom: 40.0 },
            brush,
            TEXT_SECONDARY,
            1.0,
        );
        let mute_r = D2D_RECT_F {
            left: FLYOUT_W_DIP - 72.0,
            top: 16.0,
            right: FLYOUT_W_DIP - 16.0,
            bottom: 38.0,
        };
        brush.SetColor(&color(
            if self.controls.muted { TEXT_ERROR } else { BORDER_GLASS_RIM },
            if self.controls.muted { 0.24 } else { 0.14 },
        ));
        ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: mute_r, radiusX: 11.0, radiusY: 11.0 }, brush);
        self.draw_text(
            ctx,
            if self.controls.muted { "Mati" } else { "Senyap" },
            &self.fmt_center,
            mute_r,
            brush,
            if self.controls.muted { TEXT_ERROR } else { TEXT_PRIMARY },
            1.0,
        );
        hits.push(HitItem { rect: mute_r, action: FlyoutAction::ToggleMute });

        // Draggable macOS horizontal capsule slider.
        let sr = D2D_RECT_F {
            left: 16.0,
            top: 50.0,
            right: FLYOUT_W_DIP - 16.0,
            bottom: 78.0,
        };
        let sw = sr.right - sr.left;
        brush.SetColor(&color(BORDER_GLASS_RIM, 0.16));
        ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: sr, radiusX: 14.0, radiusY: 14.0 }, brush);
        let fill_w = (sw * (pct as f32 / 100.0)).max(if pct > 0 { 28.0 } else { 0.0 }).min(sw);
        if fill_w > 0.0 {
            brush.SetColor(&color(TEXT_PRIMARY, 0.94));
            ctx.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { right: sr.left + fill_w, ..sr },
                    radiusX: 14.0,
                    radiusY: 14.0,
                },
                brush,
            );
        }
        let icon_hex = if fill_w >= 26.0 { SURFACE_BASE } else { TEXT_PRIMARY };
        draw_mini_speaker(ctx, factory, sr.left + 16.0, (sr.top + sr.bottom) * 0.5, self.controls.muted || pct == 0, icon_hex, brush);

        let mut y = 94.0f32;
        self.draw_divider(ctx, brush, y - 6.0);
        self.draw_text(
            ctx,
            "Output",
            &self.fmt_section,
            D2D_RECT_F { left: 16.0, top: y, right: FLYOUT_W_DIP - 16.0, bottom: y + 20.0 },
            brush,
            TEXT_MUTED,
            1.0,
        );
        y += 24.0;

        if self.data.audio_outputs.is_empty() {
            self.draw_text(
                ctx,
                "Tidak ada output audio aktif",
                &self.fmt_body,
                D2D_RECT_F { left: 16.0, top: y, right: FLYOUT_W_DIP - 16.0, bottom: y + 30.0 },
                brush,
                TEXT_MUTED,
                1.0,
            );
        } else {
            let max_vis = 5;
            let max_off = self.data.audio_outputs.len().saturating_sub(max_vis);
            let off = self.scroll_offset.min(max_off);
            for dev in self.data.audio_outputs.iter().skip(off).take(max_vis) {
                let row_r = D2D_RECT_F {
                    left: 10.0,
                    top: y,
                    right: FLYOUT_W_DIP - 10.0,
                    bottom: y + 34.0,
                };
                let idx = hits.len();
                self.draw_hover_bg(ctx, brush, row_r, idx);

                let cx = row_r.left + 19.0;
                let cy = (row_r.top + row_r.bottom) * 0.5;
                brush.SetColor(&color(
                    if dev.is_default { MAC_BLUE } else { BORDER_GLASS_RIM },
                    if dev.is_default { 1.0 } else { 0.16 },
                ));
                ctx.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: 11.0, radiusY: 11.0 }, brush);
                draw_mini_speaker(ctx, factory, cx + 1.0, cy, false, TEXT_PRIMARY, brush);

                self.draw_text(
                    ctx,
                    &dev.name,
                    &self.fmt_body,
                    D2D_RECT_F { left: row_r.left + 38.0, top: row_r.top, right: row_r.right - 26.0, bottom: row_r.bottom },
                    brush,
                    TEXT_PRIMARY,
                    1.0,
                );
                if dev.is_default {
                    brush.SetColor(&color(TEXT_PRIMARY, 1.0));
                    ctx.DrawLine(D2D_POINT_2F { x: row_r.right - 18.0, y: cy }, D2D_POINT_2F { x: row_r.right - 14.0, y: cy + 4.0 }, brush, 1.6, None);
                    ctx.DrawLine(D2D_POINT_2F { x: row_r.right - 14.0, y: cy + 4.0 }, D2D_POINT_2F { x: row_r.right - 8.0, y: cy - 3.5 }, brush, 1.6, None);
                }
                hits.push(HitItem {
                    rect: row_r,
                    action: FlyoutAction::SelectAudioOutput(dev.id.clone()),
                });
                y += 36.0;
            }
        }

        self.draw_footer(ctx, brush, "Pengaturan Suara...", FlyoutAction::OpenSoundSettings, hits, total_h);
        Some(sr)
    }

    fn execute_action(&mut self, action: FlyoutAction) {
        match action {
            FlyoutAction::ToggleWifi => {
                let next = !self.data.wifi_enabled;
                self.data.wifi_enabled = next;
                let _ = self.app_tx.send(AppEvent::DockControlCommand(ControlCommand::SetWifiEnabled(next)));
                self.render_now();
            }
            FlyoutAction::DisconnectWifi => {
                self.data.wifi_status_msg = Some("Memutuskan koneksi...".to_string());
                let _ = self.app_tx.send(AppEvent::DockControlCommand(ControlCommand::DisconnectWifi));
                self.render_now();
            }
            FlyoutAction::ClickWifiNetwork(net) => {
                if net.has_profile || !net.secured {
                    self.data.wifi_status_msg = Some(format!("Menyambungkan ke {}...", net.ssid));
                    let _ = self.app_tx.send(AppEvent::DockControlCommand(ControlCommand::ConnectWifi {
                        ssid: net.ssid,
                        profile_name: net.profile_name,
                        password: None,
                        secured: net.secured,
                        auth_wpa3: net.auth_wpa3,
                    }));
                } else {
                    self.pw_target = Some(net);
                    self.pw_text.clear();
                    self.pw_reveal = false;
                }
                self.render_now();
            }
            FlyoutAction::PwToggleReveal => {
                self.pw_reveal = !self.pw_reveal;
                self.render_now();
            }
            FlyoutAction::PwCancel => {
                self.pw_target = None;
                self.pw_text.clear();
                self.render_now();
            }
            FlyoutAction::PwSubmit => {
                self.submit_password();
            }
            FlyoutAction::OpenWifiSettings => {
                let _ = self.app_tx.send(AppEvent::DockControlCommand(ControlCommand::OpenWifi));
                self.hide();
            }
            FlyoutAction::ToggleBluetooth => {
                let next = !self.data.bluetooth_enabled;
                self.data.bluetooth_enabled = next;
                let _ = self.app_tx.send(AppEvent::DockControlCommand(ControlCommand::SetBluetoothEnabled(next)));
                self.render_now();
            }
            FlyoutAction::OpenBluetoothSettings => {
                let _ = self.app_tx.send(AppEvent::DockControlCommand(ControlCommand::OpenBluetooth));
                self.hide();
            }
            FlyoutAction::ToggleMute => {
                self.controls.muted = !self.controls.muted;
                let _ = self.app_tx.send(AppEvent::DockControlCommand(ControlCommand::ToggleMute));
                self.render_now();
            }
            FlyoutAction::SelectAudioOutput(id) => {
                for d in &mut self.data.audio_outputs {
                    d.is_default = d.id == id;
                }
                let _ = self.app_tx.send(AppEvent::DockControlCommand(ControlCommand::SetDefaultAudioOutput(id)));
                self.render_now();
            }
            FlyoutAction::OpenSoundSettings => {
                let _ = self.app_tx.send(AppEvent::DockControlCommand(ControlCommand::OpenSound));
                self.hide();
            }
        }
    }

    fn submit_password(&mut self) {
        if self.pw_text.chars().count() < 8 {
            return;
        }
        if let Some(net) = self.pw_target.take() {
            let pw = std::mem::take(&mut self.pw_text);
            self.data.wifi_status_msg = Some(format!("Menyambungkan ke {}...", net.ssid));
            let _ = self.app_tx.send(AppEvent::DockControlCommand(ControlCommand::ConnectWifi {
                ssid: net.ssid,
                profile_name: net.profile_name,
                password: Some(pw),
                secured: true,
                auth_wpa3: net.auth_wpa3,
            }));
            self.render_now();
        }
    }
}

unsafe fn draw_mini_wifi_glyph(
    ctx: &ID2D1DeviceContext,
    factory: &ID2D1Factory1,
    cx: f32,
    cy: f32,
    brush: &ID2D1SolidColorBrush,
) {
    brush.SetColor(&color(TEXT_PRIMARY, 1.0));
    ctx.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy + 2.5 }, radiusX: 1.2, radiusY: 1.2 }, brush);
    for r in [3.4f32, 6.0f32] {
        if let Ok(geo) = factory.CreatePathGeometry() {
            if let Ok(sink) = geo.Open() {
                let dx = r * 0.72;
                let dy = r * 0.69;
                sink.BeginFigure(D2D_POINT_2F { x: cx - dx, y: cy + 2.5 - dy }, D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: D2D_POINT_2F { x: cx + dx, y: cy + 2.5 - dy },
                    size: D2D_SIZE_F { width: r, height: r },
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

unsafe fn draw_lock_glyph(ctx: &ID2D1DeviceContext, cx: f32, cy: f32, brush: &ID2D1SolidColorBrush) {
    brush.SetColor(&color(TEXT_MUTED, 0.85));
    ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F { left: cx - 3.5, top: cy - 0.5, right: cx + 3.5, bottom: cy + 5.0 },
            radiusX: 1.2,
            radiusY: 1.2,
        },
        brush,
    );
    ctx.DrawEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy - 1.5 }, radiusX: 2.2, radiusY: 2.5 }, brush, 1.1, None);
}

unsafe fn draw_signal_bars(ctx: &ID2D1DeviceContext, x_left: f32, bottom: f32, pct: u8, brush: &ID2D1SolidColorBrush) {
    let active = if pct >= 70 { 3 } else if pct >= 38 { 2 } else { 1 };
    for i in 0..3 {
        let h = 4.0 + i as f32 * 3.2;
        let lx = x_left + i as f32 * 4.2;
        brush.SetColor(&color(TEXT_PRIMARY, if i < active { 0.92 } else { 0.25 }));
        ctx.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: lx, top: bottom - h, right: lx + 2.6, bottom },
                radiusX: 1.0,
                radiusY: 1.0,
            },
            brush,
        );
    }
}

unsafe fn draw_bt_device_glyph(
    ctx: &ID2D1DeviceContext,
    factory: &ID2D1Factory1,
    kind: BtDeviceKind,
    cx: f32,
    cy: f32,
    brush: &ID2D1SolidColorBrush,
) {
    brush.SetColor(&color(TEXT_PRIMARY, 0.95));
    match kind {
        BtDeviceKind::Audio => {
            if let Ok(geo) = factory.CreatePathGeometry() {
                if let Ok(sink) = geo.Open() {
                    sink.BeginFigure(D2D_POINT_2F { x: cx - 5.0, y: cy + 1.0 }, D2D1_FIGURE_BEGIN_HOLLOW);
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: D2D_POINT_2F { x: cx + 5.0, y: cy + 1.0 },
                        size: D2D_SIZE_F { width: 5.0, height: 5.5 },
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
            ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: cx - 6.0, top: cy, right: cx - 3.2, bottom: cy + 4.8 }, radiusX: 1.2, radiusY: 1.2 }, brush);
            ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: cx + 3.2, top: cy, right: cx + 6.0, bottom: cy + 4.8 }, radiusX: 1.2, radiusY: 1.2 }, brush);
        }
        BtDeviceKind::Input => {
            ctx.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: cx - 6.0, top: cy - 3.5, right: cx + 6.0, bottom: cy + 3.5 }, radiusX: 1.6, radiusY: 1.6 }, brush, 1.2, None);
            ctx.DrawLine(D2D_POINT_2F { x: cx - 3.5, y: cy + 1.0 }, D2D_POINT_2F { x: cx + 3.5, y: cy + 1.0 }, brush, 1.2, None);
        }
        BtDeviceKind::Phone => {
            ctx.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: cx - 3.5, top: cy - 5.5, right: cx + 3.5, bottom: cy + 5.5 }, radiusX: 1.5, radiusY: 1.5 }, brush, 1.2, None);
        }
        BtDeviceKind::Other => {
            ctx.DrawLine(D2D_POINT_2F { x: cx, y: cy - 5.5 }, D2D_POINT_2F { x: cx, y: cy + 5.5 }, brush, 1.3, None);
            ctx.DrawLine(D2D_POINT_2F { x: cx, y: cy - 5.5 }, D2D_POINT_2F { x: cx + 3.5, y: cy - 2.5 }, brush, 1.3, None);
            ctx.DrawLine(D2D_POINT_2F { x: cx + 3.5, y: cy - 2.5 }, D2D_POINT_2F { x: cx - 3.0, y: cy + 2.8 }, brush, 1.3, None);
            ctx.DrawLine(D2D_POINT_2F { x: cx, y: cy + 5.5 }, D2D_POINT_2F { x: cx + 3.5, y: cy + 2.5 }, brush, 1.3, None);
            ctx.DrawLine(D2D_POINT_2F { x: cx + 3.5, y: cy + 2.5 }, D2D_POINT_2F { x: cx - 3.0, y: cy - 2.8 }, brush, 1.3, None);
        }
    }
}

unsafe fn draw_mini_speaker(
    ctx: &ID2D1DeviceContext,
    factory: &ID2D1Factory1,
    cx: f32,
    cy: f32,
    muted: bool,
    hex: u32,
    brush: &ID2D1SolidColorBrush,
) {
    brush.SetColor(&color(hex, 0.95));
    if let Ok(geo) = factory.CreatePathGeometry() {
        if let Ok(sink) = geo.Open() {
            sink.BeginFigure(D2D_POINT_2F { x: cx - 5.5, y: cy - 2.0 }, D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLine(D2D_POINT_2F { x: cx - 3.2, y: cy - 2.0 });
            sink.AddLine(D2D_POINT_2F { x: cx - 0.5, y: cy - 4.8 });
            sink.AddLine(D2D_POINT_2F { x: cx - 0.5, y: cy + 4.8 });
            sink.AddLine(D2D_POINT_2F { x: cx - 3.2, y: cy + 2.0 });
            sink.AddLine(D2D_POINT_2F { x: cx - 5.5, y: cy + 2.0 });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            if sink.Close().is_ok() {
                ctx.FillGeometry(&geo, brush, None);
            }
        }
    }
    if muted {
        ctx.DrawLine(D2D_POINT_2F { x: cx + 1.4, y: cy - 2.5 }, D2D_POINT_2F { x: cx + 5.2, y: cy + 2.5 }, brush, 1.4, None);
        ctx.DrawLine(D2D_POINT_2F { x: cx + 5.2, y: cy - 2.5 }, D2D_POINT_2F { x: cx + 1.4, y: cy + 2.5 }, brush, 1.4, None);
    }
}

unsafe extern "system" fn flyout_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SETCURSOR => {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = ScreenToClient(hwnd, &mut pt);
            let interactive = FLYOUT_CTX.with(|cell| {
                let Ok(b) = cell.try_borrow() else { return false };
                let Some(fw) = b.as_ref() else { return false };
                let lx = pt.x as f32 / fw.scale;
                let ly = pt.y as f32 / fw.scale;
                fw.slider_rect.is_some_and(|sr| point_in_rect(lx, ly, sr))
                    || fw.hits.iter().any(|h| point_in_rect(lx, ly, h.rect))
            });
            if let Ok(c) = LoadCursorW(None, if interactive { IDC_HAND } else { IDC_ARROW }) {
                SetCursor(c);
            }
            return LRESULT(1);
        }
        WM_MOUSEMOVE => {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            FLYOUT_CTX.with(|cell| {
                if let Ok(mut b) = cell.try_borrow_mut() {
                    if let Some(fw) = b.as_mut() {
                        let lx = px / fw.scale;
                        let ly = py / fw.scale;
                        if fw.dragging_volume {
                            fw.apply_volume_at(lx, false);
                            return;
                        }
                        let new_hover = fw.hits.iter().position(|h| point_in_rect(lx, ly, h.rect));
                        if new_hover != fw.hover_idx {
                            fw.hover_idx = new_hover;
                            fw.render_now();
                        }
                    }
                }
            });
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let hit_slider = FLYOUT_CTX.with(|cell| {
                let Ok(mut b) = cell.try_borrow_mut() else { return false };
                let Some(fw) = b.as_mut() else { return false };
                let lx = px / fw.scale;
                let ly = py / fw.scale;
                if fw.slider_rect.is_some_and(|sr| point_in_rect(lx, ly, sr)) {
                    fw.dragging_volume = true;
                    fw.apply_volume_at(lx, true);
                    return true;
                }
                if let Some(action) = fw.hits.iter().find(|h| point_in_rect(lx, ly, h.rect)).map(|h| h.action.clone()) {
                    fw.execute_action(action);
                }
                false
            });
            if hit_slider {
                SetCapture(hwnd);
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let was_drag = FLYOUT_CTX.with(|cell| {
                let Ok(mut b) = cell.try_borrow_mut() else { return false };
                let Some(fw) = b.as_mut() else { return false };
                if fw.dragging_volume {
                    fw.dragging_volume = false;
                    fw.apply_volume_at(px / fw.scale, true);
                    return true;
                }
                false
            });
            if was_drag {
                let _ = ReleaseCapture();
            }
            return LRESULT(0);
        }
        WM_CAPTURECHANGED => {
            FLYOUT_CTX.with(|cell| {
                if let Ok(mut b) = cell.try_borrow_mut() {
                    if let Some(fw) = b.as_mut() {
                        fw.dragging_volume = false;
                    }
                }
            });
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            FLYOUT_CTX.with(|cell| {
                if let Ok(mut b) = cell.try_borrow_mut() {
                    if let Some(fw) = b.as_mut() {
                        if delta < 0 {
                            fw.scroll_offset = fw.scroll_offset.saturating_add(1);
                        } else if delta > 0 {
                            fw.scroll_offset = fw.scroll_offset.saturating_sub(1);
                        }
                        fw.render_now();
                    }
                }
            });
            return LRESULT(0);
        }
        WM_CHAR => {
            let code = wparam.0 as u32;
            FLYOUT_CTX.with(|cell| {
                if let Ok(mut b) = cell.try_borrow_mut() {
                    if let Some(fw) = b.as_mut() {
                        if fw.pw_target.is_none() {
                            return;
                        }
                        if let Some(ch) = char::from_u32(code) {
                            match ch {
                                '\x08' => {
                                    fw.pw_text.pop();
                                    fw.render_now();
                                }
                                c if !c.is_control() && fw.pw_text.chars().count() < 63 => {
                                    fw.pw_text.push(c);
                                    fw.render_now();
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
            FLYOUT_CTX.with(|cell| {
                if let Ok(mut b) = cell.try_borrow_mut() {
                    if let Some(fw) = b.as_mut() {
                        if vk == VK_ESCAPE.0 {
                            if fw.pw_target.is_some() {
                                fw.pw_target = None;
                                fw.pw_text.clear();
                                fw.render_now();
                            } else {
                                fw.hide();
                            }
                        } else if vk == VK_RETURN.0 && fw.pw_target.is_some() {
                            fw.submit_password();
                        }
                    }
                }
            });
            return LRESULT(0);
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                FLYOUT_CTX.with(|cell| {
                    if let Ok(mut b) = cell.try_borrow_mut() {
                        if let Some(fw) = b.as_mut() {
                            if fw.open && fw.opened_at.elapsed().as_millis() > 180 {
                                fw.hide();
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
                FLYOUT_CTX.with(|cell| {
                    if let Ok(mut b) = cell.try_borrow_mut() {
                        if let Some(fw) = b.as_mut() {
                            fw.scale = new_dpi / 96.0;
                            fw.last_rgn_key = None;
                            fw.recreate_dcomp(fw.height_dip);
                            if fw.open {
                                fw.render_now();
                            }
                        }
                    }
                });
            }
            return LRESULT(0);
        }
        WM_DISPLAYCHANGE => {
            FLYOUT_CTX.with(|cell| {
                if let Ok(mut b) = cell.try_borrow_mut() {
                    if let Some(fw) = b.as_mut() {
                        if fw.open {
                            fw.render_now();
                        }
                    }
                }
            });
            return LRESULT(0);
        }
        WM_DESTROY => return LRESULT(0),
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
