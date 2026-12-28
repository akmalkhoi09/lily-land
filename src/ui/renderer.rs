use crate::config::IslandStyle;
use crate::events::{AlbumArt, ExpandedTab, PlaybackStatus, UiAction};
use crate::services::calendar::{
    build_month_grid, format_full_id_date, format_id_month_year, holiday_name, id_month_short,
    id_weekday_short, upcoming_id_holiday,
};
use crate::services::lyrics::{active_line_index, LyricsState};
use crate::services::notifications::NotificationAccessState;
use crate::services::prayer::format_countdown;
use crate::services::weather::{WeatherIcon, WeatherState};
use crate::state::{FocusPhase, IslandMode, IslandState, PrayerLoadState};
use chrono::{Datelike, Local, Timelike, Weekday};
use std::time::Instant;
use windows::core::PCWSTR;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT,
    D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1DeviceContext, ID2D1Factory1, ID2D1RenderTarget, ID2D1SolidColorBrush,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL,
    D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT, D2D1_SWEEP_DIRECTION_CLOCKWISE,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteTextFormat, IDWriteTypography, DWRITE_FONT_FEATURE,
    DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, DWRITE_FONT_STRETCH_NORMAL,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_READING_DIRECTION_LEFT_TO_RIGHT,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Foundation::Numerics::Matrix3x2;

// Palette from DESIGN.md (WCAG 2.x verified by unit test below).
pub const SURFACE_BASE: u32 = 0x0A0A0C;
pub const SURFACE_GLASS_TINT: u32 = 0x0B0C10;
pub const SURFACE_GLASS_ALPHA: f32 = 0.74;
pub const BORDER_GLASS_RIM: u32 = 0xFFFFFF;
pub const BORDER_GLASS_RIM_ALPHA: f32 = 0.22;
pub const BORDER_GLASS_TOP_SHEEN_ALPHA: f32 = 0.14;
pub const SURFACE_ELEVATED: u32 = 0x16161A;
pub const SURFACE_ACTIVE_PILL: u32 = 0x24242B;
pub const SURFACE_ACCENT_TINT: u32 = 0x132E27;
pub const BORDER_HAIRLINE: u32 = 0x2A2A32;
pub const BORDER_CONTROL: u32 = 0x6E6E7A;
pub const TEXT_PRIMARY: u32 = 0xF5F5F7;
pub const TEXT_SECONDARY: u32 = 0xC6C6D0;
pub const TEXT_MUTED: u32 = 0xBDBDC8;
pub const ACCENT_EMERALD: u32 = 0x34D399;
pub const TEXT_ON_ACCENT: u32 = 0x0A0A0C;
pub const ACCENT_AMBER: u32 = 0xFBBF24;
pub const TEXT_ERROR: u32 = 0xFCA5A5;
pub const SURFACE_MUTED_RED: u32 = 0x2B1418;
pub const SKY_BG: u32 = 0x0E121B;

pub(super) fn color(hex: u32, alpha: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((hex >> 16) & 0xFF) as f32 / 255.0,
        g: ((hex >> 8) & 0xFF) as f32 / 255.0,
        b: (hex & 0xFF) as f32 / 255.0,
        a: alpha,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SliderKind {
    Volume,
    Brightness,
}

#[derive(Debug, Clone)]
pub struct SliderTrack {
    pub rect: D2D_RECT_F,
    pub kind: SliderKind,
}

#[derive(Debug, Clone)]
pub struct HitRegion {
    pub rect: D2D_RECT_F,
    pub action: UiAction,
}

#[derive(Debug, Clone)]
pub struct RenderFrameOutput {
    pub pill_rect: D2D_RECT_F,
    pub corner_radius: f32,
    pub side_rect: Option<(D2D_RECT_F, f32)>,
    pub hits: Vec<HitRegion>,
    pub sliders: Vec<SliderTrack>,
}

pub struct IslandRenderer {
    fmt_slim: IDWriteTextFormat,
    fmt_clock: IDWriteTextFormat,
    fmt_body: IDWriteTextFormat,
    fmt_body_med: IDWriteTextFormat,
    fmt_lyric_active: IDWriteTextFormat,
    fmt_lyric_dim: IDWriteTextFormat,
    fmt_lyric_wrap: IDWriteTextFormat,
    fmt_heading: IDWriteTextFormat,
    fmt_temp_xl: IDWriteTextFormat,
    fmt_meta: IDWriteTextFormat,
    fmt_meta_wrap: IDWriteTextFormat,
    fmt_meta_center: IDWriteTextFormat,
    fmt_meta_right: IDWriteTextFormat,
    fmt_tiny_center: IDWriteTextFormat,
    fmt_tiny_left: IDWriteTextFormat,
    art_key: String,
    art_bitmap: Option<ID2D1Bitmap>,
    cached_brush: Option<ID2D1SolidColorBrush>,
    tabular_typo: Option<IDWriteTypography>,
    started_at: Instant,
    elevated_alpha: f32,
}

impl IslandRenderer {
    pub fn new(dw: &IDWriteFactory) -> windows::core::Result<Self> {
        let make_fmt = |size: f32,
                        weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
                        align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
                        v_align: windows::Win32::Graphics::DirectWrite::DWRITE_PARAGRAPH_ALIGNMENT,
                        wrap: bool|
         -> windows::core::Result<IDWriteTextFormat> {
            let family: Vec<u16> = "Segoe UI Variable\0".encode_utf16().collect();
            let locale: Vec<u16> = "id-ID\0".encode_utf16().collect();
            unsafe {
                let fmt = dw.CreateTextFormat(
                    PCWSTR(family.as_ptr()),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    PCWSTR(locale.as_ptr()),
                )?;
                let _ = fmt.SetTextAlignment(align);
                let _ = fmt.SetParagraphAlignment(v_align);
                let _ = fmt.SetWordWrapping(if wrap {
                    DWRITE_WORD_WRAPPING_WRAP
                } else {
                    DWRITE_WORD_WRAPPING_NO_WRAP
                });
                let _ = fmt.SetReadingDirection(DWRITE_READING_DIRECTION_LEFT_TO_RIGHT);
                Ok(fmt)
            }
        };

        let tabular_typo = unsafe {
            dw.CreateTypography().ok().inspect(|t| {
                let _ = t.AddFontFeature(DWRITE_FONT_FEATURE {
                    nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
                    parameter: 1,
                });
            })
        };
        let c = DWRITE_PARAGRAPH_ALIGNMENT_CENTER;
        let n = DWRITE_PARAGRAPH_ALIGNMENT_NEAR;
        Ok(Self {
            fmt_slim: make_fmt(11.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, c, false)?,
            fmt_clock: make_fmt(12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, c, false)?,
            fmt_body: make_fmt(12.0, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_TEXT_ALIGNMENT_LEADING, c, false)?,
            fmt_body_med: make_fmt(12.5, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_LEADING, c, false)?,
            fmt_lyric_active: make_fmt(14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, c, false)?,
            fmt_lyric_dim: make_fmt(12.0, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_TEXT_ALIGNMENT_CENTER, c, false)?,
            fmt_lyric_wrap: make_fmt(11.5, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_TEXT_ALIGNMENT_CENTER, c, true)?,
            fmt_heading: make_fmt(14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, c, false)?,
            fmt_temp_xl: make_fmt(38.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, c, false)?,
            fmt_meta: make_fmt(11.0, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_TEXT_ALIGNMENT_LEADING, c, false)?,
            fmt_meta_wrap: make_fmt(11.5, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_TEXT_ALIGNMENT_LEADING, n, true)?,
            fmt_meta_center: make_fmt(11.2, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_CENTER, c, false)?,
            fmt_meta_right: make_fmt(11.5, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_TRAILING, c, false)?,
            fmt_tiny_center: make_fmt(10.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, c, false)?,
            fmt_tiny_left: make_fmt(10.5, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_LEADING, c, false)?,
            art_key: String::new(),
            art_bitmap: None,
            cached_brush: None,
            tabular_typo,
            started_at: Instant::now(),
            elevated_alpha: 1.0,
        })
    }

    pub fn invalidate_gpu(&mut self) {
        self.art_key.clear();
        self.art_bitmap = None;
        self.cached_brush = None;
    }

    fn ensure_art_bitmap(
        &mut self,
        ctx: &ID2D1DeviceContext,
        key: &str,
        art: Option<&AlbumArt>,
    ) -> Option<ID2D1Bitmap> {
        let Some(art) = art else {
            self.art_key.clear();
            self.art_bitmap = None;
            return None;
        };
        if self.art_key == key && self.art_bitmap.is_some() {
            return self.art_bitmap.clone();
        }
        let Some(stride) = art.width.checked_mul(4) else {
            return None;
        };
        let Some(expected_len) = stride.checked_mul(art.height) else {
            return None;
        };
        if art.width == 0 || art.height == 0 || art.bgra.len() < expected_len as usize {
            return None;
        }
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let size = windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U {
            width: art.width,
            height: art.height,
        };
        let bmp = unsafe {
            ID2D1RenderTarget::CreateBitmap(ctx, size, Some(art.bgra.as_ptr() as *const _), stride, &props)
                .ok()?
        };
        self.art_key = key.to_string();
        self.art_bitmap = Some(bmp.clone());
        Some(bmp)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        ctx: &ID2D1DeviceContext,
        d2d_factory: &ID2D1Factory1,
        dw: &IDWriteFactory,
        win_w: f32,
        state: &IslandState,
        now: Instant,
        reduced_motion: bool,
        glass_active: bool,
    ) -> RenderFrameOutput {
        self.elevated_alpha = if glass_active { 0.88 } else { 1.0 };
        let now_local = Local::now();
        let now_dt = now_local.naive_local();
        let is_notch = state.config.island.style == IslandStyle::FlushNotch;
        let flush_top = is_notch || state.current_mode == IslandMode::Slim;
        let pill_w = state.width_spring.value.max(64.0).min(win_w - 8.0);
        let pill_h = state.height_spring.value.max(18.0);
        let radius = state.radius_spring.value.min(pill_h * 0.5).max(8.0);

        let left = (win_w - pill_w) * 0.5;
        let top = if flush_top { 0.0 } else { 2.0 };
        let pill_rect = D2D_RECT_F {
            left,
            top,
            right: left + pill_w,
            bottom: top + pill_h,
        };

        let mut hits: Vec<HitRegion> = Vec::new();
        let mut sliders: Vec<SliderTrack> = Vec::new();
        let mut side_rect: Option<(D2D_RECT_F, f32)> = None;
        let art_bmp = state
            .media
            .as_ref()
            .and_then(|m| self.ensure_art_bitmap(ctx, &m.track_key(), m.art.as_ref()));

        unsafe {
            let (shell_hex, shell_alpha) = if glass_active {
                (SURFACE_GLASS_TINT, SURFACE_GLASS_ALPHA)
            } else {
                (SURFACE_BASE, 0.97)
            };
            let brush = if let Some(b) = &self.cached_brush {
                b.SetColor(&color(shell_hex, shell_alpha));
                b.clone()
            } else {
                let Ok(b) = ID2D1RenderTarget::CreateSolidColorBrush(
                    ctx,
                    &color(shell_hex, shell_alpha),
                    None,
                ) else {
                    return RenderFrameOutput {
                        pill_rect,
                        corner_radius: radius,
                        side_rect,
                        hits,
                        sliders,
                    };
                };
                self.cached_brush = Some(b.clone());
                b
            };

            let border_hex = if state.current_mode == IslandMode::PrayerAlert {
                ACCENT_AMBER
            } else if state.current_mode == IslandMode::FocusAlert {
                ACCENT_EMERALD
            } else {
                BORDER_HAIRLINE
            };
            let use_glass_rim = glass_active && border_hex == BORDER_HAIRLINE;
            let (rim_hex, rim_alpha) = if use_glass_rim {
                (BORDER_GLASS_RIM, BORDER_GLASS_RIM_ALPHA)
            } else {
                (border_hex, 1.0)
            };

            if flush_top {
                draw_flush_notch(ctx, d2d_factory, pill_rect, radius, &brush, rim_hex, rim_alpha, use_glass_rim);
            } else {
                let rr = D2D1_ROUNDED_RECT { rect: pill_rect, radiusX: radius, radiusY: radius };
                ctx.FillRoundedRectangle(&rr, &brush);
                if use_glass_rim {
                    let ir = inset(pill_rect, 0.5, 0.5);
                    let irad = (radius - 0.5).max(1.0);
                    brush.SetColor(&color(rim_hex, rim_alpha));
                    ctx.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: ir, radiusX: irad, radiusY: irad }, &brush, 1.0, None);
                    if pill_rect.right - pill_rect.left > radius * 2.0 + 4.0 {
                        brush.SetColor(&color(BORDER_GLASS_RIM, BORDER_GLASS_TOP_SHEEN_ALPHA));
                        ctx.DrawLine(
                            D2D_POINT_2F { x: pill_rect.left + radius, y: pill_rect.top + 1.0 },
                            D2D_POINT_2F { x: pill_rect.right - radius, y: pill_rect.top + 1.0 },
                            &brush,
                            1.0,
                            None,
                        );
                    }
                } else {
                    brush.SetColor(&color(rim_hex, rim_alpha));
                    ctx.DrawRoundedRectangle(&rr, &brush, 1.0, None);
                }
            }

            match state.current_mode {
                IslandMode::Slim => {
                    let focus_run = state.focus.is_running();
                    let clock = if focus_run {
                        state.focus.format_mmss()
                    } else {
                        now_local.format("%H:%M").to_string()
                    };
                    let live = state.has_live_indicator(now_dt);
                    if live {
                        brush.SetColor(&color(ACCENT_EMERALD, 1.0));
                        ctx.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: D2D_POINT_2F { x: pill_rect.left + 12.0, y: (pill_rect.top + pill_rect.bottom) * 0.5 },
                                radiusX: 2.5,
                                radiusY: 2.5,
                            },
                            &brush,
                        );
                    }
                    let tr = D2D_RECT_F {
                        left: pill_rect.left + if live { 15.0 } else { 4.0 },
                        top: pill_rect.top,
                        right: pill_rect.right - 4.0,
                        bottom: pill_rect.bottom,
                    };
                    self.draw_tabular_text(ctx, dw, &clock, &self.fmt_slim, tr, &brush, if focus_run { ACCENT_EMERALD } else { TEXT_PRIMARY });
                    hits.push(HitRegion { rect: pill_rect, action: UiAction::ToggleExpand });
                }
                IslandMode::Standby => {
                    let focus_run = state.focus.is_running();
                    let clock = if focus_run && state.config.island.show_date_in_standby {
                        format!("{}  {}  {}", state.focus.format_mmss(), format_short_id_date(now_local), now_local.format("%H:%M"))
                    } else if focus_run {
                        format!("{}  {}", state.focus.format_mmss(), now_local.format("%H:%M"))
                    } else if state.config.island.show_date_in_standby {
                        format!("{}  {}", format_short_id_date(now_local), now_local.format("%H:%M"))
                    } else {
                        now_local.format("%H:%M").to_string()
                    };
                    let live = state.has_live_indicator(now_dt);
                    if live {
                        brush.SetColor(&color(ACCENT_EMERALD, 1.0));
                        ctx.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: D2D_POINT_2F { x: pill_rect.left + 18.0, y: (pill_rect.top + pill_rect.bottom) * 0.5 },
                                radiusX: 3.5,
                                radiusY: 3.5,
                            },
                            &brush,
                        );
                    }
                    let tr = D2D_RECT_F {
                        left: pill_rect.left + if live { 22.0 } else { 8.0 },
                        top: pill_rect.top,
                        right: pill_rect.right - 8.0,
                        bottom: pill_rect.bottom,
                    };
                    self.draw_tabular_text(ctx, dw, &clock, &self.fmt_clock, tr, &brush, TEXT_PRIMARY);
                    hits.push(HitRegion { rect: pill_rect, action: UiAction::ToggleExpand });
                }
                IslandMode::Preview => {
                    let label = if let Some(m) = &state.media {
                        if !m.title.trim().is_empty() && m.status == PlaybackStatus::Playing {
                            format!("{} - {}", m.title, m.artist)
                        } else if let Some(ps) = state.prayer_status(now_dt) {
                            format!("{} {} ({})", ps.next_name.label(), ps.next_time.format("%H:%M"), format_countdown(ps.remaining_secs))
                        } else {
                            format!("{}  {}", format_short_id_date(now_local), now_local.format("%H:%M"))
                        }
                    } else if let Some(ps) = state.prayer_status(now_dt) {
                        format!("{} {} ({})", ps.next_name.label(), ps.next_time.format("%H:%M"), format_countdown(ps.remaining_secs))
                    } else {
                        format!("{}  {}", format_short_id_date(now_local), now_local.format("%H:%M"))
                    };
                    self.draw_text(ctx, &label, &self.fmt_body_med, inset(pill_rect, 14.0, 0.0), &brush, TEXT_PRIMARY);
                    hits.push(HitRegion { rect: pill_rect, action: UiAction::ToggleExpand });
                }
                IslandMode::CompactMusic => {
                    self.draw_compact_music(ctx, pill_rect, state, art_bmp.as_ref(), now, reduced_motion, &brush);
                    hits.push(HitRegion { rect: pill_rect, action: UiAction::ToggleExpand });
                }
                IslandMode::SplitMusicPrayer => {
                    let ps = state.prayer_status(now_dt);
                    let playing = state.is_media_playing();
                    if playing && ps.is_some() {
                        let split_x = pill_rect.right - 122.0;
                        let left_rect = D2D_RECT_F { right: split_x - 6.0, ..pill_rect };
                        let right_rect = D2D_RECT_F { left: split_x + 4.0, top: pill_rect.top + 5.0, right: pill_rect.right - 6.0, bottom: pill_rect.bottom - 5.0 };
                        self.draw_compact_music(ctx, left_rect, state, art_bmp.as_ref(), now, reduced_motion, &brush);
                        brush.SetColor(&color(SURFACE_ELEVATED, self.elevated_alpha));
                        ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: right_rect, radiusX: 14.0, radiusY: 14.0 }, &brush);
                        if let Some(ps) = ps {
                            let badge = format!("{} {}", ps.next_name.label(), format_countdown(ps.remaining_secs));
                            self.draw_tabular_text(ctx, dw, &badge, &self.fmt_meta_center, right_rect, &brush, ACCENT_AMBER);
                        }
                        hits.push(HitRegion { rect: right_rect, action: UiAction::SwapSplitFocus });
                        hits.push(HitRegion { rect: left_rect, action: UiAction::ToggleExpand });
                    } else if let Some(ps) = ps {
                        let label = format!("Menuju {} {} ({})", ps.next_name.label(), ps.next_time.format("%H:%M"), format_countdown(ps.remaining_secs));
                        self.draw_tabular_text(ctx, dw, &label, &self.fmt_clock, inset(pill_rect, 14.0, 0.0), &brush, ACCENT_AMBER);
                        hits.push(HitRegion { rect: pill_rect, action: UiAction::ToggleExpand });
                    }
                }
                IslandMode::PrayerAlert => {
                    if let Some(alert) = &state.prayer_alert {
                        let heading = format!("Waktu {} telah masuk ({})", alert.name.label(), alert.time.format("%H:%M"));
                        brush.SetColor(&color(ACCENT_AMBER, 1.0));
                        ctx.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: pill_rect.left + 22.0, y: (pill_rect.top + pill_rect.bottom) * 0.5 }, radiusX: 5.0, radiusY: 5.0 }, &brush);
                        self.draw_text(ctx, &heading, &self.fmt_heading, D2D_RECT_F { left: pill_rect.left + 36.0, top: pill_rect.top + 8.0, right: pill_rect.right - 78.0, bottom: pill_rect.top + 32.0 }, &brush, TEXT_PRIMARY);
                        self.draw_text(ctx, &state.config.prayer.city_name, &self.fmt_meta, D2D_RECT_F { left: pill_rect.left + 36.0, top: pill_rect.top + 30.0, right: pill_rect.right - 78.0, bottom: pill_rect.bottom - 8.0 }, &brush, TEXT_SECONDARY);
                        let btn = D2D_RECT_F { left: pill_rect.right - 72.0, top: pill_rect.top + 15.0, right: pill_rect.right - 14.0, bottom: pill_rect.bottom - 15.0 };
                        self.draw_button(ctx, btn, "Tutup", true, state.focused_control_index == Some(0), &brush);
                        hits.push(HitRegion { rect: btn, action: UiAction::DismissPrayerAlert });
                    }
                }
                IslandMode::FocusAlert => {
                    let heading = format!("Sesi fokus selesai ({}m)", state.focus.preset_minutes);
                    brush.SetColor(&color(ACCENT_EMERALD, 1.0));
                    ctx.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: pill_rect.left + 22.0, y: (pill_rect.top + pill_rect.bottom) * 0.5 }, radiusX: 5.0, radiusY: 5.0 }, &brush);
                    self.draw_text(ctx, &heading, &self.fmt_heading, D2D_RECT_F { left: pill_rect.left + 36.0, top: pill_rect.top + 8.0, right: pill_rect.right - 78.0, bottom: pill_rect.top + 30.0 }, &brush, TEXT_PRIMARY);
                    self.draw_text(ctx, "Istirahat sejenak sebelum sesi berikutnya.", &self.fmt_meta, D2D_RECT_F { left: pill_rect.left + 36.0, top: pill_rect.top + 29.0, right: pill_rect.right - 78.0, bottom: pill_rect.bottom - 8.0 }, &brush, TEXT_SECONDARY);
                    let btn = D2D_RECT_F { left: pill_rect.right - 72.0, top: pill_rect.top + 14.0, right: pill_rect.right - 14.0, bottom: pill_rect.bottom - 14.0 };
                    self.draw_button(ctx, btn, "Tutup", true, state.focused_control_index == Some(0), &brush);
                    hits.push(HitRegion { rect: btn, action: UiAction::DismissFocusAlert });
                }
                IslandMode::NotificationToast => {
                    if let Some(toast) = &state.active_toast {
                        let body_text = if state.config.notifications.privacy_hide_body {
                            "Isi pesan disembunyikan".to_string()
                        } else if toast.item.body.is_empty() {
                            toast.item.app_name.clone()
                        } else {
                            toast.item.body.clone()
                        };
                        let click_area = D2D_RECT_F { right: pill_rect.right - 64.0, ..pill_rect };
                        self.draw_text(ctx, &toast.item.title, &self.fmt_body_med, D2D_RECT_F { left: pill_rect.left + 16.0, top: pill_rect.top + 10.0, right: click_area.right, bottom: pill_rect.top + 32.0 }, &brush, TEXT_PRIMARY);
                        self.draw_text(ctx, &body_text, &self.fmt_meta, D2D_RECT_F { left: pill_rect.left + 16.0, top: pill_rect.top + 32.0, right: click_area.right, bottom: pill_rect.bottom - 10.0 }, &brush, TEXT_SECONDARY);
                        hits.push(HitRegion {
                            rect: click_area,
                            action: UiAction::ClickNotification { id: toast.item.id, app_id: toast.item.app_id.clone(), app_name: toast.item.app_name.clone() },
                        });
                        let btn = D2D_RECT_F { left: pill_rect.right - 58.0, top: pill_rect.top + 19.0, right: pill_rect.right - 14.0, bottom: pill_rect.bottom - 19.0 };
                        self.draw_button(ctx, btn, "X", false, state.focused_control_index == Some(0), &brush);
                        hits.push(HitRegion { rect: btn, action: UiAction::DismissNotification(toast.item.id) });
                    }
                }
                IslandMode::Expanded(tab) => {
                    self.draw_expanded(ctx, d2d_factory, dw, pill_rect, state, tab, art_bmp.as_ref(), now, now_dt, reduced_motion, &mut hits, &mut sliders, &brush);
                }
            }

            // Detached mic-mute toggle bubble beside the Island while a call/capture is active.
            if state.config.island.show_mic_toggle && state.controls.mic_active {
                let (sz, gap, top) = if state.expanded {
                    (34.0_f32, 8.0_f32, pill_rect.top + 8.0)
                } else {
                    let s = pill_h.clamp(22.0, 34.0);
                    let g = if state.current_mode == IslandMode::Slim { 6.0 } else { 8.0 };
                    (s, g, (pill_rect.top + pill_rect.bottom - s) * 0.5)
                };
                let left = pill_rect.right + gap;
                if left + sz <= win_w - 2.0 {
                    let sr = D2D_RECT_F {
                        left,
                        top,
                        right: left + sz,
                        bottom: top + sz,
                    };
                    let srad = sz * 0.5;
                    let srr = D2D1_ROUNDED_RECT { rect: sr, radiusX: srad, radiusY: srad };
                    let (bg_hex, bg_alpha, border_hex, border_alpha, icon_hex) = if state.controls.mic_muted {
                        let a = if glass_active { 0.86 } else { 0.98 };
                        (SURFACE_MUTED_RED, a, TEXT_ERROR, 0.95, TEXT_ERROR)
                    } else if glass_active {
                        (SURFACE_GLASS_TINT, SURFACE_GLASS_ALPHA, ACCENT_EMERALD, 0.85, ACCENT_EMERALD)
                    } else {
                        (SURFACE_BASE, 0.97, ACCENT_EMERALD, 0.95, ACCENT_EMERALD)
                    };
                    brush.SetColor(&color(bg_hex, bg_alpha));
                    ctx.FillRoundedRectangle(&srr, &brush);
                    brush.SetColor(&color(border_hex, border_alpha));
                    ctx.DrawRoundedRectangle(&srr, &brush, 1.3, None);
                    draw_mic_icon(
                        ctx,
                        (sr.left + sr.right) * 0.5,
                        (sr.top + sr.bottom) * 0.5,
                        (sz * 0.036).clamp(0.76, 1.05),
                        state.controls.mic_muted,
                        &brush,
                        icon_hex,
                    );
                    hits.push(HitRegion {
                        rect: sr,
                        action: UiAction::ControlToggleMicMute,
                    });
                    side_rect = Some((sr, srad));
                }
            }
        }

        RenderFrameOutput {
            pill_rect,
            corner_radius: radius,
            side_rect,
            hits,
            sliders,
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_compact_music(
        &self,
        ctx: &ID2D1DeviceContext,
        rect: D2D_RECT_F,
        state: &IslandState,
        art_bmp: Option<&ID2D1Bitmap>,
        now: Instant,
        reduced_motion: bool,
        brush: &ID2D1SolidColorBrush,
    ) {
        let art_size = 24.0;
        let art_rect = D2D_RECT_F { left: rect.left + 10.0, top: (rect.top + rect.bottom - art_size) * 0.5, right: rect.left + 10.0 + art_size, bottom: (rect.top + rect.bottom + art_size) * 0.5 };
        if let Some(bmp) = art_bmp {
            ID2D1RenderTarget::DrawBitmap(ctx, bmp, Some(&art_rect), 1.0, Default::default(), None);
        } else {
            brush.SetColor(&color(SURFACE_ELEVATED, self.elevated_alpha));
            ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: art_rect, radiusX: 6.0, radiusY: 6.0 }, brush);
            brush.SetColor(&color(ACCENT_EMERALD, 1.0));
            ctx.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: (art_rect.left + art_rect.right) * 0.5, y: (art_rect.top + art_rect.bottom) * 0.5 }, radiusX: 4.0, radiusY: 4.0 }, brush);
        }

        let display_line = if let Some(m) = &state.media {
            let pos = m.current_position_ms(now);
            match &state.lyrics {
                LyricsState::Synced(track) => active_line_index(&track.synced, pos)
                    .map(|i| track.synced[i].text.clone())
                    .unwrap_or_else(|| format!("{} - {}", m.title, m.artist)),
                _ => {
                    if m.artist.trim().is_empty() { m.title.clone() } else { format!("{} - {}", m.title, m.artist) }
                }
            }
        } else {
            "Tidak ada media".to_string()
        };

        self.draw_text(ctx, &display_line, &self.fmt_body_med, D2D_RECT_F { left: art_rect.right + 10.0, top: rect.top, right: rect.right - 34.0, bottom: rect.bottom }, brush, TEXT_PRIMARY);

        let eq_x = rect.right - 26.0;
        let eq_cy = (rect.top + rect.bottom) * 0.5;
        let phase = if reduced_motion || !state.is_media_playing() { 0.4 } else { now.saturating_duration_since(self.started_at).as_secs_f32() * 7.5 };
        brush.SetColor(&color(ACCENT_EMERALD, 1.0));
        for i in 0..4 {
            let h = if state.is_media_playing() && !reduced_motion {
                4.0 + ((phase + i as f32 * 1.3).sin().abs() * 10.0)
            } else {
                5.0 + (i % 2) as f32 * 3.0
            };
            let bx = eq_x + i as f32 * 4.5;
            ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: bx, top: eq_cy - h * 0.5, right: bx + 2.5, bottom: eq_cy + h * 0.5 }, radiusX: 1.2, radiusY: 1.2 }, brush);
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_expanded(
        &self,
        ctx: &ID2D1DeviceContext,
        factory: &ID2D1Factory1,
        dw: &IDWriteFactory,
        pill_rect: D2D_RECT_F,
        state: &IslandState,
        tab: ExpandedTab,
        art_bmp: Option<&ID2D1Bitmap>,
        now: Instant,
        now_dt: chrono::NaiveDateTime,
        reduced_motion: bool,
        hits: &mut Vec<HitRegion>,
        sliders: &mut Vec<SliderTrack>,
        brush: &ID2D1SolidColorBrush,
    ) {
        let pad = 16.0;
        let nav_h = 34.0;
        let nav_bottom = pill_rect.bottom - 10.0;
        let nav_top = nav_bottom - nav_h;
        let body = D2D_RECT_F {
            left: pill_rect.left + pad,
            top: pill_rect.top + 14.0,
            right: pill_rect.right - pad,
            bottom: nav_top - 10.0,
        };

        // Clipped slide animation for tab content.
        let slide_dx = (1.0 - state.tab_anim.value) * 18.0 * state.tab_slide_dir;
        ctx.PushAxisAlignedClip(&pill_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        let prev_transform = Matrix3x2::identity();
        ctx.SetTransform(&Matrix3x2::translation(slide_dx, 0.0));

        match tab {
            ExpandedTab::Music => self.draw_music_tab(ctx, dw, body, state, art_bmp, now, hits, brush),
            ExpandedTab::Calendar => self.draw_calendar_tab(ctx, dw, body, state, now_dt, hits, brush),
            ExpandedTab::Prayer => self.draw_prayer_tab(ctx, factory, dw, body, state, now, now_dt, reduced_motion, brush),
            ExpandedTab::Focus => self.draw_focus_tab(ctx, dw, body, state, hits, brush),
            ExpandedTab::Weather => self.draw_weather_tab(ctx, dw, body, state, hits, brush),
            ExpandedTab::Notifications => self.draw_notifications_tab(ctx, body, state, hits, brush),
            ExpandedTab::Controls => self.draw_controls_tab(ctx, dw, body, state, hits, sliders, brush),
        }

        ctx.SetTransform(&prev_transform);
        ctx.PopAxisAlignedClip();

        // Anchored bottom icon-pill navigation bar.
        let nav_rect = D2D_RECT_F {
            left: pill_rect.left + 14.0,
            top: nav_top,
            right: pill_rect.right - 14.0,
            bottom: nav_bottom,
        };
        brush.SetColor(&color(SURFACE_ELEVATED, self.elevated_alpha));
        ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: nav_rect, radiusX: 17.0, radiusY: 17.0 }, brush);
        brush.SetColor(&color(BORDER_HAIRLINE, 1.0));
        ctx.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: nav_rect, radiusX: 17.0, radiusY: 17.0 }, brush, 1.0, None);

        let tabs = state.visible_tabs();
        let mut x = nav_rect.left + 6.0;
        let item_h = 26.0;
        let item_y = nav_rect.top + 4.0;
        for (i, t) in tabs.iter().enumerate() {
            let active = *t == tab;
            let focused = state.focused_control_index == Some(i);
            let iw = if active { 82.0 } else { 30.0 };
            let ir = D2D_RECT_F { left: x, top: item_y, right: x + iw, bottom: item_y + item_h };
            if active {
                brush.SetColor(&color(SURFACE_ACTIVE_PILL, 1.0));
                ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: ir, radiusX: 13.0, radiusY: 13.0 }, brush);
                brush.SetColor(&color(ACCENT_EMERALD, 0.7));
                ctx.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: ir, radiusX: 13.0, radiusY: 13.0 }, brush, 1.0, None);
                draw_tab_icon(ctx, *t, ir.left + 13.5, (ir.top + ir.bottom) * 0.5, brush, ACCENT_EMERALD);
                self.draw_text(ctx, t.label(), &self.fmt_tiny_left, D2D_RECT_F { left: ir.left + 25.0, top: ir.top, right: ir.right - 5.0, bottom: ir.bottom }, brush, TEXT_PRIMARY);
            } else {
                draw_tab_icon(ctx, *t, (ir.left + ir.right) * 0.5, (ir.top + ir.bottom) * 0.5, brush, TEXT_SECONDARY);
            }
            if focused {
                brush.SetColor(&color(ACCENT_EMERALD, 1.0));
                ctx.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: ir, radiusX: 13.0, radiusY: 13.0 }, brush, 2.0, None);
            }
            hits.push(HitRegion { rect: ir, action: UiAction::SwitchTab(*t) });
            x += iw + 3.0;
        }

        // Right-side Settings gear & Close X icons.
        let close_r = D2D_RECT_F { left: nav_rect.right - 32.0, top: item_y, right: nav_rect.right - 6.0, bottom: item_y + item_h };
        let gear_r = D2D_RECT_F { left: close_r.left - 30.0, top: item_y, right: close_r.left - 4.0, bottom: item_y + item_h };
        draw_gear_icon(ctx, (gear_r.left + gear_r.right) * 0.5, (gear_r.top + gear_r.bottom) * 0.5, brush, TEXT_SECONDARY);
        if state.focused_control_index == Some(tabs.len()) {
            brush.SetColor(&color(ACCENT_EMERALD, 1.0));
            ctx.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: gear_r, radiusX: 13.0, radiusY: 13.0 }, brush, 2.0, None);
        }
        hits.push(HitRegion { rect: gear_r, action: UiAction::OpenSettings });

        let cx = (close_r.left + close_r.right) * 0.5;
        let cy = (close_r.top + close_r.bottom) * 0.5;
        brush.SetColor(&color(TEXT_SECONDARY, 1.0));
        ctx.DrawLine(D2D_POINT_2F { x: cx - 4.0, y: cy - 4.0 }, D2D_POINT_2F { x: cx + 4.0, y: cy + 4.0 }, brush, 1.5, None);
        ctx.DrawLine(D2D_POINT_2F { x: cx + 4.0, y: cy - 4.0 }, D2D_POINT_2F { x: cx - 4.0, y: cy + 4.0 }, brush, 1.5, None);
        if state.focused_control_index == Some(tabs.len() + 1) {
            brush.SetColor(&color(ACCENT_EMERALD, 1.0));
            ctx.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: close_r, radiusX: 13.0, radiusY: 13.0 }, brush, 2.0, None);
        }
        hits.push(HitRegion { rect: close_r, action: UiAction::Collapse });
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_music_tab(
        &self,
        ctx: &ID2D1DeviceContext,
        dw: &IDWriteFactory,
        body: D2D_RECT_F,
        state: &IslandState,
        art_bmp: Option<&ID2D1Bitmap>,
        now: Instant,
        hits: &mut Vec<HitRegion>,
        brush: &ID2D1SolidColorBrush,
    ) {
        let Some(m) = &state.media else {
            return;
        };

        let art_sz = 48.0;
        let art_rect = D2D_RECT_F { left: body.left, top: body.top, right: body.left + art_sz, bottom: body.top + art_sz };
        if let Some(bmp) = art_bmp {
            ID2D1RenderTarget::DrawBitmap(ctx, bmp, Some(&art_rect), 1.0, Default::default(), None);
        } else {
            brush.SetColor(&color(SURFACE_ELEVATED, self.elevated_alpha));
            ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: art_rect, radiusX: 10.0, radiusY: 10.0 }, brush);
        }

        let info_left = art_rect.right + 12.0;
        self.draw_text(ctx, &m.title, &self.fmt_heading, D2D_RECT_F { left: info_left, top: body.top + 2.0, right: body.right - 120.0, bottom: body.top + 24.0 }, brush, TEXT_PRIMARY);
        self.draw_text(ctx, &m.artist, &self.fmt_meta, D2D_RECT_F { left: info_left, top: body.top + 24.0, right: body.right - 120.0, bottom: body.top + 42.0 }, brush, TEXT_SECONDARY);

        let cy = body.top + 24.0;
        let btn_next = D2D_RECT_F { left: body.right - 30.0, top: cy - 15.0, right: body.right, bottom: cy + 15.0 };
        let btn_pp = D2D_RECT_F { left: btn_next.left - 42.0, top: cy - 17.0, right: btn_next.left - 8.0, bottom: cy + 17.0 };
        let btn_prev = D2D_RECT_F { left: btn_pp.left - 38.0, top: cy - 15.0, right: btn_pp.left - 8.0, bottom: cy + 15.0 };

        // Circular bright Play/Pause button matching reference feel.
        brush.SetColor(&color(SURFACE_ELEVATED, self.elevated_alpha));
        ctx.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: (btn_prev.left + btn_prev.right) * 0.5, y: cy }, radiusX: 14.0, radiusY: 14.0 }, brush);
        ctx.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: (btn_next.left + btn_next.right) * 0.5, y: cy }, radiusX: 14.0, radiusY: 14.0 }, brush);
        brush.SetColor(&color(TEXT_PRIMARY, 1.0));
        ctx.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: (btn_pp.left + btn_pp.right) * 0.5, y: cy }, radiusX: 17.0, radiusY: 17.0 }, brush);

        let pp_lbl = if m.status == PlaybackStatus::Playing { "||" } else { ">" };
        self.draw_text(ctx, "<<", &self.fmt_tiny_center, btn_prev, brush, TEXT_PRIMARY);
        self.draw_text(ctx, pp_lbl, &self.fmt_meta_center, btn_pp, brush, TEXT_ON_ACCENT);
        self.draw_text(ctx, ">>", &self.fmt_tiny_center, btn_next, brush, TEXT_PRIMARY);
        hits.push(HitRegion { rect: btn_prev, action: UiAction::MediaPrev });
        hits.push(HitRegion { rect: btn_pp, action: UiAction::MediaPlayPause });
        hits.push(HitRegion { rect: btn_next, action: UiAction::MediaNext });

        // Prominent 3-line centered synced lyrics pane.
        let pos_ms = m.current_position_ms(now);
        let lyrics_top = art_rect.bottom + 14.0;
        match &state.lyrics {
            LyricsState::Loading => {
                self.draw_text(ctx, "Mencari lirik di LRCLIB...", &self.fmt_meta_center, D2D_RECT_F { top: lyrics_top, bottom: lyrics_top + 28.0, ..body }, brush, TEXT_SECONDARY);
            }
            LyricsState::Synced(track) => {
                let active = active_line_index(&track.synced, pos_ms).unwrap_or(0);
                let start = active.saturating_sub(1);
                let mut ly = lyrics_top;
                for i in start..(start + 3).min(track.synced.len()) {
                    let is_cur = i == active;
                    let fmt = if is_cur { &self.fmt_lyric_active } else { &self.fmt_lyric_dim };
                    let col = if is_cur { TEXT_PRIMARY } else { TEXT_SECONDARY };
                    self.draw_text(ctx, &track.synced[i].text, fmt, D2D_RECT_F { top: ly, bottom: ly + 26.0, ..body }, brush, col);
                    ly += 27.0;
                }
            }
            LyricsState::Plain(text) => {
                let snippet: String = text.lines().take(3).collect::<Vec<_>>().join(" / ");
                self.draw_text(ctx, &snippet, &self.fmt_lyric_wrap, D2D_RECT_F { top: lyrics_top, bottom: body.bottom - 26.0, ..body }, brush, TEXT_SECONDARY);
            }
            LyricsState::NotFound => {
                self.draw_text(ctx, "Lirik tidak ditemukan untuk lagu ini.", &self.fmt_meta_center, D2D_RECT_F { top: lyrics_top, bottom: lyrics_top + 28.0, ..body }, brush, TEXT_MUTED);
            }
            LyricsState::Error(err) => {
                self.draw_text(ctx, &format!("Lirik gagal dimuat: {err}"), &self.fmt_lyric_wrap, D2D_RECT_F { top: lyrics_top, bottom: body.bottom - 26.0, ..body }, brush, TEXT_ERROR);
            }
            LyricsState::Idle => {}
        }

        // Bottom progress bar with tabular timestamps.
        let bar_y = body.bottom - 12.0;
        let ratio = if m.duration_ms > 0 { (pos_ms as f32 / m.duration_ms as f32).clamp(0.0, 1.0) } else { 0.0 };
        let bar_l = body.left + 40.0;
        let bar_r = body.right - 40.0;
        let bar_rect = D2D_RECT_F { left: bar_l, top: bar_y + 4.0, right: bar_r, bottom: bar_y + 8.0 };
        self.draw_tabular_text(ctx, dw, &format_mmss(pos_ms), &self.fmt_tiny_left, D2D_RECT_F { left: body.left, top: bar_y - 2.0, right: bar_l - 4.0, bottom: bar_y + 14.0 }, brush, TEXT_MUTED);
        self.draw_tabular_text(ctx, dw, &format_mmss(m.duration_ms), &self.fmt_meta_right, D2D_RECT_F { left: bar_r + 4.0, top: bar_y - 2.0, right: body.right, bottom: bar_y + 14.0 }, brush, TEXT_MUTED);
        brush.SetColor(&color(SURFACE_ELEVATED, self.elevated_alpha));
        ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: bar_rect, radiusX: 2.0, radiusY: 2.0 }, brush);
        brush.SetColor(&color(ACCENT_EMERALD, 1.0));
        ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { right: bar_rect.left + (bar_rect.right - bar_rect.left) * ratio, ..bar_rect }, radiusX: 2.0, radiusY: 2.0 }, brush);
    }

    unsafe fn draw_calendar_tab(
        &self,
        ctx: &ID2D1DeviceContext,
        dw: &IDWriteFactory,
        body: D2D_RECT_F,
        state: &IslandState,
        now_dt: chrono::NaiveDateTime,
        hits: &mut Vec<HitRegion>,
        brush: &ID2D1SolidColorBrush,
    ) {
        let today = now_dt.date();
        let viewing_away = state.selected_date != today
            || state.calendar_year != today.year()
            || state.calendar_month != today.month();
        let top_date = format_full_id_date(today);
        if viewing_away {
            self.draw_text(ctx, &top_date, &self.fmt_heading, D2D_RECT_F { right: body.right - 196.0, bottom: body.top + 22.0, ..body }, brush, TEXT_PRIMARY);
            self.draw_text(ctx, &state.config.prayer.city_name, &self.fmt_meta_right, D2D_RECT_F { left: body.right - 196.0, right: body.right - 68.0, bottom: body.top + 22.0, ..body }, brush, TEXT_SECONDARY);
            let reset_r = D2D_RECT_F { left: body.right - 60.0, top: body.top + 1.0, right: body.right, bottom: body.top + 21.0 };
            self.draw_button(ctx, reset_r, "Hari ini", false, false, brush);
            hits.push(HitRegion { rect: reset_r, action: UiAction::CalendarResetToday });
        } else {
            self.draw_text(ctx, &top_date, &self.fmt_heading, D2D_RECT_F { right: body.right - 125.0, bottom: body.top + 22.0, ..body }, brush, TEXT_PRIMARY);
            self.draw_text(ctx, &state.config.prayer.city_name, &self.fmt_meta_right, D2D_RECT_F { left: body.right - 125.0, bottom: body.top + 22.0, ..body }, brush, TEXT_SECONDARY);
        }

        let left_w = 216.0;
        let nav_y = body.top + 28.0;
        let prev_r = D2D_RECT_F { left: body.left, top: nav_y, right: body.left + 24.0, bottom: nav_y + 22.0 };
        let next_r = D2D_RECT_F { left: body.left + left_w - 24.0, top: nav_y, right: body.left + left_w, bottom: nav_y + 22.0 };
        self.draw_text(ctx, "<", &self.fmt_meta_center, prev_r, brush, TEXT_SECONDARY);
        self.draw_text(ctx, &format_id_month_year(state.calendar_year, state.calendar_month), &self.fmt_meta_center, D2D_RECT_F { left: prev_r.right, top: nav_y, right: next_r.left, bottom: nav_y + 22.0 }, brush, TEXT_PRIMARY);
        self.draw_text(ctx, ">", &self.fmt_meta_center, next_r, brush, TEXT_SECONDARY);
        hits.push(HitRegion { rect: prev_r, action: UiAction::CalendarPrevMonth });
        hits.push(HitRegion { rect: next_r, action: UiAction::CalendarNextMonth });

        let cell_w = left_w / 7.0;
        let days_hdr = ["Sen", "Sel", "Rab", "Kam", "Jum", "Sab", "Min"];
        let hdr_y = nav_y + 24.0;
        for (i, d) in days_hdr.iter().enumerate() {
            self.draw_text(ctx, d, &self.fmt_tiny_center, D2D_RECT_F { left: body.left + i as f32 * cell_w, top: hdr_y, right: body.left + (i + 1) as f32 * cell_w, bottom: hdr_y + 16.0 }, brush, TEXT_MUTED);
        }

        let grid = build_month_grid(state.calendar_year, state.calendar_month, today);
        let cell_h = 20.0;
        let grid_y = hdr_y + 18.0;
        for (idx, cell) in grid.iter().enumerate() {
            let col = (idx % 7) as f32;
            let row = (idx / 7) as f32;
            let cr = D2D_RECT_F {
                left: body.left + col * cell_w,
                top: grid_y + row * cell_h,
                right: body.left + (col + 1.0) * cell_w,
                bottom: grid_y + (row + 1.0) * cell_h,
            };
            let is_selected = cell.date == state.selected_date;
            let center = D2D_POINT_2F { x: (cr.left + cr.right) * 0.5, y: (cr.top + cr.bottom) * 0.5 };
            if cell.is_today && is_selected {
                brush.SetColor(&color(ACCENT_EMERALD, 1.0));
                ctx.FillEllipse(&D2D1_ELLIPSE { point: center, radiusX: 9.5, radiusY: 9.5 }, brush);
            } else if is_selected {
                brush.SetColor(&color(SURFACE_ACTIVE_PILL, 1.0));
                ctx.FillEllipse(&D2D1_ELLIPSE { point: center, radiusX: 9.5, radiusY: 9.5 }, brush);
                brush.SetColor(&color(ACCENT_EMERALD, 1.0));
                ctx.DrawEllipse(&D2D1_ELLIPSE { point: center, radiusX: 9.5, radiusY: 9.5 }, brush, 1.5, None);
            } else if cell.is_today {
                brush.SetColor(&color(SURFACE_ACCENT_TINT, 1.0));
                ctx.FillEllipse(&D2D1_ELLIPSE { point: center, radiusX: 9.5, radiusY: 9.5 }, brush);
            }
            let col_hex = if cell.is_today && is_selected {
                TEXT_ON_ACCENT
            } else if is_selected {
                TEXT_PRIMARY
            } else if cell.is_today {
                ACCENT_EMERALD
            } else if !cell.in_month {
                BORDER_CONTROL
            } else if cell.is_holiday {
                ACCENT_AMBER
            } else {
                TEXT_PRIMARY
            };
            self.draw_tabular_text(ctx, dw, &cell.day.to_string(), &self.fmt_tiny_center, cr, brush, col_hex);
            if state.tasks.has_pending_tasks(cell.date) {
                brush.SetColor(&color(if cell.is_today && is_selected { TEXT_ON_ACCENT } else { ACCENT_EMERALD }, 1.0));
                ctx.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: center.x, y: cr.bottom - 1.6 },
                        radiusX: 1.7,
                        radiusY: 1.7,
                    },
                    brush,
                );
            }
            hits.push(HitRegion { rect: cr, action: UiAction::CalendarSelectDate(cell.date) });
        }

        // Right summary & task panel.
        let div_x = body.left + left_w + 14.0;
        brush.SetColor(&color(BORDER_HAIRLINE, 1.0));
        ctx.DrawLine(D2D_POINT_2F { x: div_x, y: body.top + 30.0 }, D2D_POINT_2F { x: div_x, y: body.bottom - 2.0 }, brush, 1.0, None);

        let rx = div_x + 14.0;
        let rw = (body.right - rx).max(80.0);
        let sel = state.selected_date;
        let panel_title = if sel == today {
            "Hari ini".to_string()
        } else {
            format!("{}, {} {}", id_weekday_short(sel.weekday()), sel.day(), id_month_short(sel.month()))
        };
        self.draw_text(ctx, &panel_title, &self.fmt_body_med, D2D_RECT_F { left: rx, top: body.top + 26.0, right: rx + rw, bottom: body.top + 44.0 }, brush, TEXT_PRIMARY);

        if sel == today {
            if let Some((name, dt, days)) = upcoming_id_holiday(today) {
                let txt = if days == 0 {
                    format!("Libur: {name}")
                } else {
                    format!("Libur: {name} ({} {}, {days}h)", dt.day(), id_month_short(dt.month()))
                };
                self.draw_text(ctx, &txt, &self.fmt_meta, D2D_RECT_F { left: rx, top: body.top + 43.0, right: rx + rw, bottom: body.top + 60.0 }, brush, TEXT_SECONDARY);
            }
        } else {
            let diff = (sel - today).num_days();
            let offset_txt = if diff > 0 { format!("{diff}h lagi") } else { format!("{}h lalu", -diff) };
            let (desc, desc_color) = if let Some(hname) = holiday_name(sel) {
                (format!("Libur: {hname} ({offset_txt})"), ACCENT_AMBER)
            } else if sel.weekday() == Weekday::Sun {
                (format!("Minggu  ·  {offset_txt}"), TEXT_SECONDARY)
            } else {
                (format!("Hari biasa  ·  {offset_txt}"), TEXT_SECONDARY)
            };
            self.draw_text(ctx, &desc, &self.fmt_meta, D2D_RECT_F { left: rx, top: body.top + 43.0, right: rx + rw, bottom: body.top + 60.0 }, brush, desc_color);
        }

        // Compact prayer + weather strip.
        let strip = D2D_RECT_F { left: rx, top: body.top + 64.0, right: rx + rw, bottom: body.top + 86.0 };
        brush.SetColor(&color(SURFACE_ELEVATED, self.elevated_alpha));
        ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: strip, radiusX: 7.0, radiusY: 7.0 }, brush);
        let mut strip_parts: Vec<String> = Vec::new();
        if let Some(ps) = state.prayer_status(now_dt) {
            strip_parts.push(format!("{} {}", ps.next_name.label(), ps.next_time.format("%H:%M")));
        }
        if let WeatherState::Ready(w) = &state.weather {
            strip_parts.push(format!("{:.0}° {}", w.temp_c, w.condition_label));
        }
        if !strip_parts.is_empty() {
            self.draw_tabular_text(ctx, dw, &strip_parts.join("  ·  "), &self.fmt_tiny_left, inset(strip, 8.0, 0.0), brush, ACCENT_EMERALD);
        }

        // Task list for selected date.
        self.draw_text(ctx, "Tugas", &self.fmt_tiny_left, D2D_RECT_F { left: rx, top: body.top + 92.0, right: rx + rw, bottom: body.top + 108.0 }, brush, TEXT_MUTED);
        let day_tasks = state.tasks.for_date(sel);
        let mut ty = body.top + 108.0;
        if day_tasks.is_empty() {
            self.draw_text(ctx, "Belum ada tugas", &self.fmt_meta, D2D_RECT_F { left: rx, top: ty + 6.0, right: rx + rw, bottom: ty + 28.0 }, brush, TEXT_MUTED);
        } else {
            for task in day_tasks.iter().take(3) {
                let row_r = D2D_RECT_F { left: rx, top: ty, right: rx + rw, bottom: ty + 22.0 };
                let chk_r = D2D_RECT_F { left: rx, top: ty + 3.0, right: rx + 16.0, bottom: ty + 19.0 };
                let del_r = D2D_RECT_F { left: rx + rw - 18.0, top: ty + 2.0, right: rx + rw, bottom: ty + 20.0 };

                let chk_box = D2D_RECT_F { left: chk_r.left + 1.0, top: chk_r.top + 1.5, right: chk_r.left + 13.5, bottom: chk_r.top + 14.0 };
                if task.done {
                    brush.SetColor(&color(ACCENT_EMERALD, 1.0));
                    ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: chk_box, radiusX: 3.5, radiusY: 3.5 }, brush);
                    brush.SetColor(&color(TEXT_ON_ACCENT, 1.0));
                    ctx.DrawLine(D2D_POINT_2F { x: chk_box.left + 3.0, y: chk_box.top + 6.5 }, D2D_POINT_2F { x: chk_box.left + 5.2, y: chk_box.top + 9.0 }, brush, 1.5, None);
                    ctx.DrawLine(D2D_POINT_2F { x: chk_box.left + 5.2, y: chk_box.top + 9.0 }, D2D_POINT_2F { x: chk_box.left + 9.5, y: chk_box.top + 3.5 }, brush, 1.5, None);
                } else {
                    brush.SetColor(&color(BORDER_CONTROL, 1.0));
                    ctx.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: chk_box, radiusX: 3.5, radiusY: 3.5 }, brush, 1.2, None);
                }
                self.draw_text(
                    ctx,
                    &task.text,
                    &self.fmt_meta,
                    D2D_RECT_F { left: chk_r.right + 4.0, top: row_r.top, right: del_r.left - 2.0, bottom: row_r.bottom },
                    brush,
                    if task.done { TEXT_MUTED } else { TEXT_PRIMARY },
                );
                self.draw_text(ctx, "x", &self.fmt_tiny_center, del_r, brush, TEXT_MUTED);
                hits.push(HitRegion { rect: chk_r, action: UiAction::CalendarToggleTask(task.id) });
                hits.push(HitRegion { rect: del_r, action: UiAction::CalendarDeleteTask(task.id) });
                ty += 23.0;
            }
        }

        // Bottom task input box.
        let inp_r = D2D_RECT_F { left: rx, top: body.bottom - 26.0, right: rx + rw, bottom: body.bottom - 1.0 };
        let inp_rr = D2D1_ROUNDED_RECT { rect: inp_r, radiusX: 8.0, radiusY: 8.0 };
        brush.SetColor(&color(SURFACE_ELEVATED, self.elevated_alpha));
        ctx.FillRoundedRectangle(&inp_rr, brush);
        brush.SetColor(&color(if state.task_input_active { ACCENT_EMERALD } else { BORDER_CONTROL }, if state.task_input_active { 1.0 } else { 0.7 }));
        ctx.DrawRoundedRectangle(&inp_rr, brush, if state.task_input_active { 1.4 } else { 1.0 }, None);
        if state.task_draft.is_empty() && !state.task_input_active {
            self.draw_text(ctx, "Tambah tugas... (Enter)", &self.fmt_tiny_left, inset(inp_r, 8.0, 0.0), brush, TEXT_MUTED);
        } else {
            let shown = if state.task_input_active { format!("{}|", state.task_draft) } else { state.task_draft.clone() };
            self.draw_text(ctx, &shown, &self.fmt_meta, inset(inp_r, 8.0, 0.0), brush, TEXT_PRIMARY);
        }
        hits.push(HitRegion { rect: inp_r, action: UiAction::CalendarFocusTaskInput });
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_prayer_tab(
        &self,
        ctx: &ID2D1DeviceContext,
        factory: &ID2D1Factory1,
        dw: &IDWriteFactory,
        body: D2D_RECT_F,
        state: &IslandState,
        now: Instant,
        now_dt: chrono::NaiveDateTime,
        reduced_motion: bool,
        brush: &ID2D1SolidColorBrush,
    ) {
        match &state.prayer {
            PrayerLoadState::Loading => {
                self.draw_text(ctx, "Memuat jadwal sholat...", &self.fmt_body, body, brush, TEXT_SECONDARY);
            }
            PrayerLoadState::Ready { today, source, .. } => {
                let ps = state.prayer_status(now_dt);
                let title = if let Some(s) = &ps {
                    format!("{}  {}", s.next_name.label(), s.next_time.format("%H:%M"))
                } else {
                    state.config.prayer.city_name.clone()
                };
                self.draw_tabular_text(ctx, dw, &title, &self.fmt_heading, D2D_RECT_F { right: body.right - 150.0, bottom: body.top + 22.0, ..body }, brush, TEXT_PRIMARY);
                let right_lbl = if let Some(s) = &ps {
                    format!("{} lagi", format_countdown(s.remaining_secs))
                } else {
                    source.label().to_string()
                };
                self.draw_tabular_text(ctx, dw, &right_lbl, &self.fmt_meta_right, D2D_RECT_F { left: body.right - 150.0, bottom: body.top + 22.0, ..body }, brush, ACCENT_EMERALD);

                // Celestial sky backdrop card with live moon/sun and twinkling stars.
                let sky_rect = D2D_RECT_F { left: body.left, top: body.top + 26.0, right: body.right, bottom: body.top + 82.0 };
                let sky_rr = D2D1_ROUNDED_RECT { rect: sky_rect, radiusX: 12.0, radiusY: 12.0 };
                brush.SetColor(&color(SKY_BG, 1.0));
                ctx.FillRoundedRectangle(&sky_rr, brush);
                ctx.PushAxisAlignedClip(&sky_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

                let t_sec = if reduced_motion {
                    0.0
                } else {
                    now.saturating_duration_since(self.started_at).as_secs_f32()
                };
                let sky_w = sky_rect.right - sky_rect.left;
                let sky_h = sky_rect.bottom - sky_rect.top;

                // 10 deterministic twinkling stars across the upper sky.
                const STARS: [(f32, f32, f32, f32); 10] = [
                    (0.08, 0.24, 1.1, 0.0),
                    (0.16, 0.48, 0.9, 1.3),
                    (0.24, 0.20, 1.4, 2.5),
                    (0.35, 0.36, 1.0, 0.8),
                    (0.45, 0.16, 1.1, 3.7),
                    (0.56, 0.28, 1.5, 1.9),
                    (0.67, 0.18, 1.0, 4.4),
                    (0.76, 0.42, 1.2, 2.9),
                    (0.85, 0.22, 1.3, 0.5),
                    (0.93, 0.46, 0.9, 3.1),
                ];
                for (fx, fy, sr, phase) in STARS {
                    let alpha = if reduced_motion {
                        0.55
                    } else {
                        0.28 + 0.62 * (0.5 + 0.5 * (t_sec * 1.4 + phase).sin())
                    };
                    let sx = sky_rect.left + sky_w * fx;
                    let sy = sky_rect.top + sky_h * fy;
                    brush.SetColor(&color(TEXT_PRIMARY, alpha));
                    ctx.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: sx, y: sy }, radiusX: sr, radiusY: sr }, brush);
                    if sr >= 1.35 && alpha > 0.72 {
                        brush.SetColor(&color(TEXT_PRIMARY, alpha * 0.6));
                        ctx.DrawLine(D2D_POINT_2F { x: sx - 3.0, y: sy }, D2D_POINT_2F { x: sx + 3.0, y: sy }, brush, 0.7, None);
                        ctx.DrawLine(D2D_POINT_2F { x: sx, y: sy - 3.0 }, D2D_POINT_2F { x: sx, y: sy + 3.0 }, brush, 0.7, None);
                    }
                }

                // Horizon and Bezier trajectory arc.
                let ax0 = sky_rect.left + 16.0;
                let ax1 = sky_rect.right - 16.0;
                let arc_top = sky_rect.top + 8.0;
                let arc_bot = sky_rect.bottom - 15.0;
                let cp1 = D2D_POINT_2F { x: ax0 + 92.0, y: arc_top - 4.0 };
                let cp2 = D2D_POINT_2F { x: ax1 - 92.0, y: arc_top - 4.0 };
                let p0 = D2D_POINT_2F { x: ax0, y: arc_bot };
                let p3 = D2D_POINT_2F { x: ax1, y: arc_bot };

                brush.SetColor(&color(BORDER_HAIRLINE, 0.95));
                ctx.DrawLine(D2D_POINT_2F { x: sky_rect.left, y: arc_bot }, D2D_POINT_2F { x: sky_rect.right, y: arc_bot }, brush, 1.0, None);

                if let Ok(geo) = factory.CreatePathGeometry() {
                    if let Ok(sink) = geo.Open() {
                        sink.BeginFigure(p0, D2D1_FIGURE_BEGIN_HOLLOW);
                        sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: cp1, point2: cp2, point3: p3 });
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        if sink.Close().is_ok() {
                            brush.SetColor(&color(BORDER_CONTROL, 0.85));
                            ctx.DrawGeometry(&geo, brush, 1.4, None);
                        }
                    }
                }

                // 5 prayer milestone dots placed at actual day fractions along the Bezier curve.
                let next_name = ps.map(|s| s.next_name);
                for (name, time) in today.times {
                    let frac = ((time.hour() * 3600 + time.minute() * 60 + time.second()) as f32 / 86400.0).clamp(0.0, 1.0);
                    let pt = cubic_bezier_pt(p0, cp1, cp2, p3, frac);
                    let is_next = next_name == Some(name);
                    if is_next {
                        brush.SetColor(&color(ACCENT_EMERALD, 0.25));
                        ctx.FillEllipse(&D2D1_ELLIPSE { point: pt, radiusX: 6.0, radiusY: 6.0 }, brush);
                        brush.SetColor(&color(ACCENT_EMERALD, 1.0));
                        ctx.FillEllipse(&D2D1_ELLIPSE { point: pt, radiusX: 3.1, radiusY: 3.1 }, brush);
                    } else {
                        brush.SetColor(&color(TEXT_SECONDARY, 0.85));
                        ctx.FillEllipse(&D2D1_ELLIPSE { point: pt, radiusX: 2.1, radiusY: 2.1 }, brush);
                    }
                }

                // Live celestial orb tracking exact clock seconds.
                let secs_today = now_dt.hour() * 3600 + now_dt.minute() * 60 + now_dt.second();
                let day_frac = (secs_today as f32 / 86400.0).clamp(0.0, 1.0);
                let orb = cubic_bezier_pt(p0, cp1, cp2, p3, day_frac);
                let is_night = secs_today < 19_800 || secs_today >= 64_800;
                if is_night {
                    brush.SetColor(&color(TEXT_PRIMARY, 0.14));
                    ctx.FillEllipse(&D2D1_ELLIPSE { point: orb, radiusX: 11.5, radiusY: 11.5 }, brush);
                    brush.SetColor(&color(TEXT_PRIMARY, 1.0));
                    ctx.FillEllipse(&D2D1_ELLIPSE { point: orb, radiusX: 6.0, radiusY: 6.0 }, brush);
                    brush.SetColor(&color(SKY_BG, 1.0));
                    ctx.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F { x: orb.x + 2.6, y: orb.y - 1.5 },
                            radiusX: 5.0,
                            radiusY: 5.0,
                        },
                        brush,
                    );
                } else {
                    brush.SetColor(&color(ACCENT_AMBER, 0.22));
                    ctx.FillEllipse(&D2D1_ELLIPSE { point: orb, radiusX: 11.5, radiusY: 11.5 }, brush);
                    brush.SetColor(&color(ACCENT_AMBER, 1.0));
                    ctx.FillEllipse(&D2D1_ELLIPSE { point: orb, radiusX: 5.6, radiusY: 5.6 }, brush);
                }

                // Subtle horizon clock marks.
                let lbl_top = arc_bot;
                self.draw_text(ctx, "00:00", &self.fmt_tiny_left, D2D_RECT_F { left: ax0, top: lbl_top, right: ax0 + 44.0, bottom: sky_rect.bottom - 1.0 }, brush, TEXT_MUTED);
                self.draw_text(ctx, "12:00", &self.fmt_tiny_center, D2D_RECT_F { left: (ax0 + ax1) * 0.5 - 24.0, top: lbl_top, right: (ax0 + ax1) * 0.5 + 24.0, bottom: sky_rect.bottom - 1.0 }, brush, TEXT_MUTED);
                self.draw_text(ctx, "24:00", &self.fmt_meta_right, D2D_RECT_F { left: ax1 - 44.0, top: lbl_top, right: ax1, bottom: sky_rect.bottom - 1.0 }, brush, TEXT_MUTED);

                ctx.PopAxisAlignedClip();
                brush.SetColor(&color(BORDER_HAIRLINE, 0.9));
                ctx.DrawRoundedRectangle(&sky_rr, brush, 1.0, None);

                // 5 horizontal prayer cards.
                let gap = 6.0;
                let cw = (body.right - body.left - gap * 4.0) / 5.0;
                let cy_top = body.top + 88.0;
                let cy_bot = body.bottom - 2.0;
                for (i, (name, time)) in today.times.iter().enumerate() {
                    let cx = body.left + i as f32 * (cw + gap);
                    let cr = D2D_RECT_F { left: cx, top: cy_top, right: cx + cw, bottom: cy_bot };
                    let is_next = next_name == Some(*name);
                    brush.SetColor(&color(if is_next { SURFACE_ACCENT_TINT } else { SURFACE_ELEVATED }, if is_next { 1.0 } else { self.elevated_alpha }));
                    ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: cr, radiusX: 10.0, radiusY: 10.0 }, brush);
                    if is_next {
                        brush.SetColor(&color(ACCENT_EMERALD, 0.85));
                        ctx.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: cr, radiusX: 10.0, radiusY: 10.0 }, brush, 1.2, None);
                    }
                    self.draw_text(ctx, name.label(), &self.fmt_tiny_center, D2D_RECT_F { top: cr.top + 8.0, bottom: cr.top + 26.0, ..cr }, brush, if is_next { ACCENT_EMERALD } else { TEXT_SECONDARY });
                    self.draw_tabular_text(ctx, dw, &time.format("%H:%M").to_string(), &self.fmt_clock, D2D_RECT_F { top: cr.top + 26.0, bottom: cr.bottom - 6.0, ..cr }, brush, if is_next { ACCENT_EMERALD } else { TEXT_PRIMARY });
                }
            }
        }
    }

    unsafe fn draw_focus_tab(
        &self,
        ctx: &ID2D1DeviceContext,
        dw: &IDWriteFactory,
        body: D2D_RECT_F,
        state: &IslandState,
        hits: &mut Vec<HitRegion>,
        brush: &ID2D1SolidColorBrush,
    ) {
        let f = &state.focus;
        self.draw_text(ctx, "Timer Fokus", &self.fmt_heading, D2D_RECT_F { right: body.right - 120.0, bottom: body.top + 22.0, ..body }, brush, TEXT_PRIMARY);
        let (phase_lbl, phase_col) = match f.phase {
            FocusPhase::Idle => ("Siap", TEXT_SECONDARY),
            FocusPhase::Running => ("Berjalan", ACCENT_EMERALD),
            FocusPhase::Paused => ("Dijeda", ACCENT_AMBER),
            FocusPhase::Finished => ("Selesai", ACCENT_EMERALD),
        };
        self.draw_text(ctx, phase_lbl, &self.fmt_meta_right, D2D_RECT_F { left: body.right - 120.0, bottom: body.top + 22.0, ..body }, brush, phase_col);

        // Left hero countdown + progress bar.
        let left_w = 186.0;
        let time_r = D2D_RECT_F { left: body.left, top: body.top + 36.0, right: body.left + left_w, bottom: body.top + 96.0 };
        self.draw_tabular_text(ctx, dw, &f.format_mmss(), &self.fmt_temp_xl, time_r, brush, if f.phase == FocusPhase::Running { ACCENT_EMERALD } else { TEXT_PRIMARY });
        self.draw_text(ctx, &format!("Target {} menit", f.preset_minutes), &self.fmt_meta, D2D_RECT_F { left: body.left, top: body.top + 96.0, right: body.left + left_w, bottom: body.top + 114.0 }, brush, TEXT_SECONDARY);

        let bar_r = D2D_RECT_F { left: body.left, top: body.top + 124.0, right: body.left + left_w - 8.0, bottom: body.top + 130.0 };
        let ratio = if f.total_secs > 0 {
            (1.0 - f.remaining_secs as f32 / f.total_secs as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        brush.SetColor(&color(SURFACE_ELEVATED, self.elevated_alpha));
        ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: bar_r, radiusX: 3.0, radiusY: 3.0 }, brush);
        if ratio > 0.01 {
            brush.SetColor(&color(ACCENT_EMERALD, 1.0));
            ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { right: bar_r.left + (bar_r.right - bar_r.left) * ratio, ..bar_r }, radiusX: 3.0, radiusY: 3.0 }, brush);
        }

        // Right side: 2x2 preset chips + Mulai/Jeda & Reset.
        let rx = body.left + left_w + 18.0;
        let rw = body.right - rx;
        let gap = 8.0;
        let chip_w = (rw - gap) * 0.5;
        let chip_h = 30.0;
        let presets = [15u32, 25, 45, 50];
        for (i, mins) in presets.into_iter().enumerate() {
            let col = (i % 2) as f32;
            let row = (i / 2) as f32;
            let cr = D2D_RECT_F {
                left: rx + col * (chip_w + gap),
                top: body.top + 38.0 + row * (chip_h + gap),
                right: rx + col * (chip_w + gap) + chip_w,
                bottom: body.top + 38.0 + row * (chip_h + gap) + chip_h,
            };
            let active = f.preset_minutes == mins;
            let rr = D2D1_ROUNDED_RECT { rect: cr, radiusX: 8.0, radiusY: 8.0 };
            brush.SetColor(&color(if active { SURFACE_ACCENT_TINT } else { SURFACE_ELEVATED }, if active { 1.0 } else { self.elevated_alpha }));
            ctx.FillRoundedRectangle(&rr, brush);
            brush.SetColor(&color(if active { ACCENT_EMERALD } else { BORDER_HAIRLINE }, 0.9));
            ctx.DrawRoundedRectangle(&rr, brush, 1.0, None);
            self.draw_tabular_text(ctx, dw, &format!("{mins}m"), &self.fmt_meta_center, cr, brush, if active { ACCENT_EMERALD } else { TEXT_PRIMARY });
            hits.push(HitRegion { rect: cr, action: UiAction::FocusSetPreset(mins) });
        }

        let btn_y = body.top + 112.0;
        let btn_h = 32.0;
        let start_lbl = match f.phase {
            FocusPhase::Idle | FocusPhase::Finished => "Mulai",
            FocusPhase::Running => "Jeda",
            FocusPhase::Paused => "Lanjut",
        };
        let start_r = D2D_RECT_F { left: rx, top: btn_y, right: rx + rw * 0.58, bottom: btn_y + btn_h };
        let reset_r = D2D_RECT_F { left: start_r.right + gap, top: btn_y, right: rx + rw, bottom: btn_y + btn_h };
        self.draw_button(ctx, start_r, start_lbl, true, false, brush);
        self.draw_button(ctx, reset_r, "Reset", false, false, brush);
        hits.push(HitRegion { rect: start_r, action: UiAction::FocusStartPause });
        hits.push(HitRegion { rect: reset_r, action: UiAction::FocusReset });
    }

    unsafe fn draw_weather_tab(
        &self,
        ctx: &ID2D1DeviceContext,
        dw: &IDWriteFactory,
        body: D2D_RECT_F,
        state: &IslandState,
        hits: &mut Vec<HitRegion>,
        brush: &ID2D1SolidColorBrush,
    ) {
        self.draw_text(ctx, &state.config.prayer.city_name, &self.fmt_body_med, D2D_RECT_F { right: body.right - 90.0, bottom: body.top + 22.0, ..body }, brush, TEXT_SECONDARY);
        let ref_btn = D2D_RECT_F { left: body.right - 84.0, top: body.top, right: body.right, bottom: body.top + 22.0 };
        self.draw_button(ctx, ref_btn, "Muat Ulang", false, false, brush);
        hits.push(HitRegion { rect: ref_btn, action: UiAction::RefreshWeather });

        match &state.weather {
            WeatherState::Loading => {
                self.draw_text(ctx, "Mengambil data cuaca dari Open-Meteo...", &self.fmt_body, D2D_RECT_F { top: body.top + 36.0, ..body }, brush, TEXT_SECONDARY);
            }
            WeatherState::Error(err) => {
                self.draw_text(ctx, &format!("Cuaca gagal dimuat: {err}"), &self.fmt_meta_wrap, D2D_RECT_F { top: body.top + 36.0, ..body }, brush, TEXT_ERROR);
            }
            WeatherState::Ready(w) => {
                let sky_bg = if self.elevated_alpha < 0.99 { SURFACE_GLASS_TINT } else { SURFACE_BASE };
                draw_weather_icon(ctx, w.icon, body.left + 26.0, body.top + 60.0, 22.0, sky_bg, brush);
                self.draw_tabular_text(ctx, dw, &format!("{:.0}°", w.temp_c), &self.fmt_temp_xl, D2D_RECT_F { left: body.left + 62.0, top: body.top + 32.0, right: body.left + 160.0, bottom: body.top + 86.0 }, brush, TEXT_PRIMARY);
                self.draw_text(ctx, &w.condition_label, &self.fmt_body_med, D2D_RECT_F { left: body.left + 162.0, top: body.top + 34.0, right: body.right, bottom: body.top + 56.0 }, brush, TEXT_PRIMARY);
                self.draw_tabular_text(ctx, dw, &format!("Terasa {:.0}°  ·  Lembap {}%  ·  Angin {:.0} km/j", w.feels_like_c, w.humidity_pct, w.wind_kmh), &self.fmt_meta, D2D_RECT_F { left: body.left + 162.0, top: body.top + 56.0, right: body.right, bottom: body.top + 78.0 }, brush, TEXT_SECONDARY);

                // 3-day forecast cards.
                let gap = 8.0;
                let n = w.forecast.len().max(1);
                let cw = (body.right - body.left - gap * (n as f32 - 1.0)) / n as f32;
                let fy = body.top + 96.0;
                for (i, d) in w.forecast.iter().enumerate() {
                    let cx = body.left + i as f32 * (cw + gap);
                    let cr = D2D_RECT_F { left: cx, top: fy, right: cx + cw, bottom: body.bottom - 2.0 };
                    brush.SetColor(&color(SURFACE_ELEVATED, self.elevated_alpha));
                    ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: cr, radiusX: 10.0, radiusY: 10.0 }, brush);
                    let day_lbl = if i == 0 { "Hari ini".to_string() } else { id_weekday_short(d.date.weekday()).to_string() };
                    self.draw_text(ctx, &day_lbl, &self.fmt_tiny_left, D2D_RECT_F { left: cr.left + 10.0, top: cr.top + 8.0, right: cr.right - 10.0, bottom: cr.top + 24.0 }, brush, TEXT_SECONDARY);
                    draw_weather_icon(ctx, d.icon, cr.left + 20.0, cr.top + 38.0, 9.0, SURFACE_ELEVATED, brush);
                    self.draw_tabular_text(ctx, dw, &format!("{:.0}° / {:.0}°", d.temp_max, d.temp_min), &self.fmt_meta_right, D2D_RECT_F { left: cr.left + 32.0, top: cr.top + 26.0, right: cr.right - 10.0, bottom: cr.bottom - 4.0 }, brush, TEXT_PRIMARY);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_controls_tab(
        &self,
        ctx: &ID2D1DeviceContext,
        dw: &IDWriteFactory,
        body: D2D_RECT_F,
        state: &IslandState,
        hits: &mut Vec<HitRegion>,
        sliders: &mut Vec<SliderTrack>,
        brush: &ID2D1SolidColorBrush,
    ) {
        let cs = &state.controls;
        let gap = 8.0;

        // Row 1: Wi-Fi, Bluetooth, Mode Gelap, Mikrofon.
        let r1_h = 46.0;
        let r1_w = (body.right - body.left - gap * 3.0) / 4.0;
        let mic_sub = if cs.mic_muted {
            "Bisu"
        } else if cs.mic_active {
            cs.mic_app.as_deref().unwrap_or("Aktif")
        } else {
            "Siap"
        };
        let tiles1 = [
            ("Wi-Fi", cs.wifi_label.as_str(), cs.wifi_label != "Terputus", false, UiAction::ControlOpenWifi),
            ("Bluetooth", "Pengaturan", false, false, UiAction::ControlOpenBluetooth),
            ("Mode Gelap", if cs.dark_mode { "Nyala" } else { "Mati" }, cs.dark_mode, false, UiAction::ControlToggleDarkMode),
            ("Mikrofon", mic_sub, cs.mic_active && !cs.mic_muted, cs.mic_muted, UiAction::ControlToggleMicMute),
        ];
        for (i, (title, sub, active, alert_red, act)) in tiles1.into_iter().enumerate() {
            let x = body.left + i as f32 * (r1_w + gap);
            let r = D2D_RECT_F { left: x, top: body.top, right: x + r1_w, bottom: body.top + r1_h };
            self.draw_control_tile(ctx, r, title, sub, active, alert_red, brush);
            hits.push(HitRegion { rect: r, action: act });
        }

        // Row 2: Senyap, Night light, Baterai, Kunci.
        let r2_y = body.top + r1_h + gap;
        let r2_h = 44.0;
        let r2_w = (body.right - body.left - gap * 3.0) / 4.0;
        let bat_sub = match cs.battery_pct {
            Some(p) if cs.battery_charging => format!("{p}% cas"),
            Some(p) => format!("{p}%"),
            None => "AC".to_string(),
        };
        let tiles2 = [
            ("Senyap", if cs.muted { "Aktif" } else { "Suara" }, cs.muted, false, UiAction::ControlToggleMute),
            ("Night light", "Buka", false, false, UiAction::ControlOpenNightLight),
            ("Baterai", bat_sub.as_str(), false, false, UiAction::ControlOpenPower),
            ("Kunci", "Layar", false, false, UiAction::ControlLockScreen),
        ];
        for (i, (title, sub, active, alert_red, act)) in tiles2.into_iter().enumerate() {
            let x = body.left + i as f32 * (r2_w + gap);
            let r = D2D_RECT_F { left: x, top: r2_y, right: x + r2_w, bottom: r2_y + r2_h };
            self.draw_control_tile(ctx, r, title, sub, active, alert_red, brush);
            hits.push(HitRegion { rect: r, action: act });
        }

        // Row 3: Interactive Volume & Brightness capsule sliders.
        let r3_y = r2_y + r2_h + 12.0;
        let r3_h = 38.0;
        let sw = (body.right - body.left - gap) * 0.5;
        let vol_r = D2D_RECT_F { left: body.left, top: r3_y, right: body.left + sw, bottom: r3_y + r3_h };
        let bri_r = D2D_RECT_F { left: vol_r.right + gap, top: r3_y, right: body.right, bottom: r3_y + r3_h };

        let vol_val = if cs.muted { 0 } else { cs.volume_pct };
        self.draw_slider(ctx, dw, vol_r, vol_val as f32 / 100.0, &format!("Volume  {}%", vol_val), brush);
        sliders.push(SliderTrack { rect: vol_r, kind: SliderKind::Volume });

        match cs.brightness_pct {
            Some(bp) => {
                self.draw_slider(ctx, dw, bri_r, bp as f32 / 100.0, &format!("Kecerahan  {bp}%"), brush);
                sliders.push(SliderTrack { rect: bri_r, kind: SliderKind::Brightness });
            }
            None => {
                self.draw_slider(ctx, dw, bri_r, 0.0, "Kecerahan  N/A", brush);
            }
        }
    }

    unsafe fn draw_control_tile(
        &self,
        ctx: &ID2D1DeviceContext,
        rect: D2D_RECT_F,
        title: &str,
        sub: &str,
        active: bool,
        alert_red: bool,
        brush: &ID2D1SolidColorBrush,
    ) {
        let rr = D2D1_ROUNDED_RECT { rect, radiusX: 12.0, radiusY: 12.0 };
        let (fill_hex, fill_alpha, border_hex, title_hex) = if alert_red {
            (SURFACE_MUTED_RED, 0.92, TEXT_ERROR, TEXT_ERROR)
        } else if active {
            (SURFACE_ACCENT_TINT, 1.0, ACCENT_EMERALD, ACCENT_EMERALD)
        } else {
            (SURFACE_ELEVATED, self.elevated_alpha, BORDER_HAIRLINE, TEXT_PRIMARY)
        };
        brush.SetColor(&color(fill_hex, fill_alpha));
        ctx.FillRoundedRectangle(&rr, brush);
        brush.SetColor(&color(border_hex, 0.85));
        ctx.DrawRoundedRectangle(&rr, brush, 1.0, None);
        self.draw_text(ctx, title, &self.fmt_tiny_left, D2D_RECT_F { left: rect.left + 10.0, top: rect.top + 6.0, right: rect.right - 8.0, bottom: rect.top + 22.0 }, brush, title_hex);
        self.draw_text(ctx, sub, &self.fmt_meta, D2D_RECT_F { left: rect.left + 10.0, top: rect.top + 22.0, right: rect.right - 8.0, bottom: rect.bottom - 6.0 }, brush, TEXT_SECONDARY);
    }

    unsafe fn draw_slider(
        &self,
        ctx: &ID2D1DeviceContext,
        dw: &IDWriteFactory,
        rect: D2D_RECT_F,
        fraction: f32,
        label: &str,
        brush: &ID2D1SolidColorBrush,
    ) {
        let rr = D2D1_ROUNDED_RECT { rect, radiusX: 14.0, radiusY: 14.0 };
        brush.SetColor(&color(SURFACE_ELEVATED, self.elevated_alpha));
        ctx.FillRoundedRectangle(&rr, brush);
        let fill_w = (rect.right - rect.left) * fraction.clamp(0.0, 1.0);
        if fill_w > 6.0 {
            let clip_r = D2D_RECT_F { right: rect.left + fill_w, ..rect };
            ctx.PushAxisAlignedClip(&clip_r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            brush.SetColor(&color(ACCENT_EMERALD, 0.35));
            ctx.FillRoundedRectangle(&rr, brush);
            ctx.PopAxisAlignedClip();
        }
        brush.SetColor(&color(BORDER_CONTROL, 0.65));
        ctx.DrawRoundedRectangle(&rr, brush, 1.0, None);
        self.draw_tabular_text(ctx, dw, label, &self.fmt_meta_center, rect, brush, TEXT_PRIMARY);
    }

    unsafe fn draw_notifications_tab(
        &self,
        ctx: &ID2D1DeviceContext,
        body: D2D_RECT_F,
        state: &IslandState,
        hits: &mut Vec<HitRegion>,
        brush: &ID2D1SolidColorBrush,
    ) {
        if state.notification_access != NotificationAccessState::Allowed {
            self.draw_text(ctx, "Izin notifikasi Windows belum aktif.", &self.fmt_heading, D2D_RECT_F { bottom: body.top + 32.0, ..body }, brush, ACCENT_AMBER);
            let msg = match &state.notification_access {
                NotificationAccessState::DeniedNeedsSparsePackage => {
                    "Buka Dashboard > Notifikasi lalu klik Daftar Sekarang untuk mengaktifkan identitas paket."
                }
                NotificationAccessState::DeniedInWindowsPrivacy => {
                    "Sparse Package sudah aktif. Izinkan akses notifikasi Lily-Land melalui Dashboard > Notifikasi > Buka Izin Notifikasi."
                }
                NotificationAccessState::Unavailable(e) => e.as_str(),
                NotificationAccessState::Allowed => "",
            };
            self.draw_text(ctx, msg, &self.fmt_meta_wrap, D2D_RECT_F { top: body.top + 36.0, bottom: body.bottom, ..body }, brush, TEXT_SECONDARY);
            return;
        }
        if state.recent_notifications.is_empty() {
            self.draw_text(ctx, "Belum ada notifikasi baru.", &self.fmt_heading, D2D_RECT_F { bottom: body.top + 34.0, ..body }, brush, TEXT_PRIMARY);
            self.draw_text(ctx, "Notifikasi dari WhatsApp, Discord, dan aplikasi lain akan muncul otomatis.", &self.fmt_meta_wrap, D2D_RECT_F { top: body.top + 36.0, bottom: body.bottom, ..body }, brush, TEXT_SECONDARY);
            return;
        }
        let mut y = body.top;
        for item in state.recent_notifications.iter().take(3) {
            let row = D2D_RECT_F { left: body.left, top: y, right: body.right, bottom: y + 46.0 };
            brush.SetColor(&color(SURFACE_ELEVATED, self.elevated_alpha));
            ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: row, radiusX: 8.0, radiusY: 8.0 }, brush);
            self.draw_text(ctx, &format!("{} ({})", item.title, item.app_name), &self.fmt_body_med, D2D_RECT_F { left: row.left + 10.0, top: row.top + 5.0, right: row.right - 10.0, bottom: row.top + 23.0 }, brush, TEXT_PRIMARY);
            let sub = if state.config.notifications.privacy_hide_body { "Isi pesan disembunyikan".to_string() } else { item.body.clone() };
            self.draw_text(ctx, &sub, &self.fmt_meta, D2D_RECT_F { left: row.left + 10.0, top: row.top + 23.0, right: row.right - 10.0, bottom: row.bottom - 5.0 }, brush, TEXT_SECONDARY);
            hits.push(HitRegion {
                rect: row,
                action: UiAction::ClickNotification { id: item.id, app_id: item.app_id.clone(), app_name: item.app_name.clone() },
            });
            y += 52.0;
        }
    }

    unsafe fn draw_button(
        &self,
        ctx: &ID2D1DeviceContext,
        rect: D2D_RECT_F,
        label: &str,
        primary: bool,
        focused: bool,
        brush: &ID2D1SolidColorBrush,
    ) {
        let rr = D2D1_ROUNDED_RECT { rect, radiusX: 8.0, radiusY: 8.0 };
        brush.SetColor(&color(if primary { ACCENT_EMERALD } else { SURFACE_ELEVATED }, if primary { 1.0 } else { self.elevated_alpha }));
        ctx.FillRoundedRectangle(&rr, brush);
        if focused {
            brush.SetColor(&color(ACCENT_EMERALD, 1.0));
            ctx.DrawRoundedRectangle(&rr, brush, 2.0, None);
        } else if !primary {
            brush.SetColor(&color(BORDER_CONTROL, 1.0));
            ctx.DrawRoundedRectangle(&rr, brush, 1.0, None);
        }
        self.draw_text(ctx, label, &self.fmt_meta_center, rect, brush, if primary { TEXT_ON_ACCENT } else { TEXT_PRIMARY });
    }

    unsafe fn draw_text(
        &self,
        ctx: &ID2D1DeviceContext,
        text: &str,
        fmt: &IDWriteTextFormat,
        rect: D2D_RECT_F,
        brush: &ID2D1SolidColorBrush,
        hex: u32,
    ) {
        let w: Vec<u16> = text.encode_utf16().collect();
        brush.SetColor(&color(hex, 1.0));
        ctx.DrawText(&w, fmt, &rect, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, Default::default());
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_tabular_text(
        &self,
        ctx: &ID2D1DeviceContext,
        dw: &IDWriteFactory,
        text: &str,
        fmt: &IDWriteTextFormat,
        rect: D2D_RECT_F,
        brush: &ID2D1SolidColorBrush,
        hex: u32,
    ) {
        let w: Vec<u16> = text.encode_utf16().collect();
        if let Ok(layout) = dw.CreateTextLayout(&w, fmt, (rect.right - rect.left).max(1.0), (rect.bottom - rect.top).max(1.0)) {
            if let Some(typo) = &self.tabular_typo {
                let _ = layout.SetTypography(typo, windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_RANGE { startPosition: 0, length: w.len() as u32 });
            }
            brush.SetColor(&color(hex, 1.0));
            ctx.DrawTextLayout(D2D_POINT_2F { x: rect.left, y: rect.top }, &layout, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        } else {
            self.draw_text(ctx, text, fmt, rect, brush, hex);
        }
    }
}

unsafe fn draw_tab_icon(
    ctx: &ID2D1DeviceContext,
    tab: ExpandedTab,
    cx: f32,
    cy: f32,
    brush: &ID2D1SolidColorBrush,
    hex: u32,
) {
    brush.SetColor(&color(hex, 1.0));
    match tab {
        ExpandedTab::Music => {
            ctx.DrawLine(D2D_POINT_2F { x: cx - 3.0, y: cy + 3.0 }, D2D_POINT_2F { x: cx - 3.0, y: cy - 4.5 }, brush, 1.4, None);
            ctx.DrawLine(D2D_POINT_2F { x: cx - 3.0, y: cy - 4.5 }, D2D_POINT_2F { x: cx + 4.0, y: cy - 3.0 }, brush, 1.4, None);
            ctx.DrawLine(D2D_POINT_2F { x: cx + 4.0, y: cy - 3.0 }, D2D_POINT_2F { x: cx + 4.0, y: cy + 3.5 }, brush, 1.4, None);
            ctx.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx - 4.2, y: cy + 3.8 }, radiusX: 1.8, radiusY: 1.6 }, brush);
            ctx.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx + 2.8, y: cy + 4.3 }, radiusX: 1.8, radiusY: 1.6 }, brush);
        }
        ExpandedTab::Calendar => {
            ctx.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: cx - 5.5, top: cy - 5.0, right: cx + 5.5, bottom: cy + 5.5 }, radiusX: 2.0, radiusY: 2.0 }, brush, 1.3, None);
            ctx.DrawLine(D2D_POINT_2F { x: cx - 5.5, y: cy - 1.5 }, D2D_POINT_2F { x: cx + 5.5, y: cy - 1.5 }, brush, 1.2, None);
        }
        ExpandedTab::Prayer => {
            ctx.DrawEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: 5.5, radiusY: 5.5 }, brush, 1.3, None);
            ctx.DrawLine(D2D_POINT_2F { x: cx, y: cy }, D2D_POINT_2F { x: cx, y: cy - 3.2 }, brush, 1.3, None);
            ctx.DrawLine(D2D_POINT_2F { x: cx, y: cy }, D2D_POINT_2F { x: cx + 2.6, y: cy + 1.2 }, brush, 1.3, None);
        }
        ExpandedTab::Focus => {
            // Stopwatch icon.
            ctx.DrawLine(D2D_POINT_2F { x: cx - 2.2, y: cy - 6.0 }, D2D_POINT_2F { x: cx + 2.2, y: cy - 6.0 }, brush, 1.3, None);
            ctx.DrawEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy + 0.5 }, radiusX: 4.8, radiusY: 4.8 }, brush, 1.3, None);
            ctx.DrawLine(D2D_POINT_2F { x: cx, y: cy + 0.5 }, D2D_POINT_2F { x: cx + 2.1, y: cy - 1.6 }, brush, 1.3, None);
        }
        ExpandedTab::Weather => {
            ctx.DrawEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx - 1.0, y: cy - 1.0 }, radiusX: 3.4, radiusY: 3.4 }, brush, 1.3, None);
            ctx.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: cx - 4.5, top: cy + 0.5, right: cx + 5.5, bottom: cy + 5.0 }, radiusX: 2.2, radiusY: 2.2 }, brush, 1.2, None);
        }
        ExpandedTab::Notifications => {
            ctx.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: cx - 4.5, top: cy - 5.0, right: cx + 4.5, bottom: cy + 3.0 }, radiusX: 4.0, radiusY: 4.0 }, brush, 1.3, None);
            ctx.DrawLine(D2D_POINT_2F { x: cx - 6.0, y: cy + 3.0 }, D2D_POINT_2F { x: cx + 6.0, y: cy + 3.0 }, brush, 1.3, None);
            ctx.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy + 5.0 }, radiusX: 1.4, radiusY: 1.4 }, brush);
        }
        ExpandedTab::Controls => {
            ctx.DrawLine(D2D_POINT_2F { x: cx - 5.5, y: cy - 3.0 }, D2D_POINT_2F { x: cx + 5.5, y: cy - 3.0 }, brush, 1.3, None);
            ctx.DrawLine(D2D_POINT_2F { x: cx - 5.5, y: cy + 3.0 }, D2D_POINT_2F { x: cx + 5.5, y: cy + 3.0 }, brush, 1.3, None);
            ctx.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx + 2.0, y: cy - 3.0 }, radiusX: 2.0, radiusY: 2.0 }, brush);
            ctx.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx - 2.0, y: cy + 3.0 }, radiusX: 2.0, radiusY: 2.0 }, brush);
        }
    }
}

unsafe fn draw_gear_icon(ctx: &ID2D1DeviceContext, cx: f32, cy: f32, brush: &ID2D1SolidColorBrush, hex: u32) {
    brush.SetColor(&color(hex, 1.0));
    ctx.DrawEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: 4.8, radiusY: 4.8 }, brush, 1.4, None);
    ctx.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: 1.8, radiusY: 1.8 }, brush);
}

unsafe fn draw_mic_icon(
    ctx: &ID2D1DeviceContext,
    cx: f32,
    cy: f32,
    s: f32,
    muted: bool,
    brush: &ID2D1SolidColorBrush,
    hex: u32,
) {
    brush.SetColor(&color(hex, 1.0));
    // Capsule body
    ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: cx - 2.6 * s,
                top: cy - 6.2 * s,
                right: cx + 2.6 * s,
                bottom: cy + 1.0 * s,
            },
            radiusX: 2.6 * s,
            radiusY: 2.6 * s,
        },
        brush,
    );
    // U-cradle arc around bottom
    ctx.DrawLine(
        D2D_POINT_2F { x: cx - 4.8 * s, y: cy - 1.2 * s },
        D2D_POINT_2F { x: cx - 4.8 * s, y: cy + 0.6 * s },
        brush,
        1.4 * s,
        None,
    );
    ctx.DrawLine(
        D2D_POINT_2F { x: cx + 4.8 * s, y: cy - 1.2 * s },
        D2D_POINT_2F { x: cx + 4.8 * s, y: cy + 0.6 * s },
        brush,
        1.4 * s,
        None,
    );
    ctx.DrawLine(
        D2D_POINT_2F { x: cx - 4.8 * s, y: cy + 0.6 * s },
        D2D_POINT_2F { x: cx - 2.6 * s, y: cy + 3.2 * s },
        brush,
        1.4 * s,
        None,
    );
    ctx.DrawLine(
        D2D_POINT_2F { x: cx + 4.8 * s, y: cy + 0.6 * s },
        D2D_POINT_2F { x: cx + 2.6 * s, y: cy + 3.2 * s },
        brush,
        1.4 * s,
        None,
    );
    ctx.DrawLine(
        D2D_POINT_2F { x: cx - 2.6 * s, y: cy + 3.2 * s },
        D2D_POINT_2F { x: cx + 2.6 * s, y: cy + 3.2 * s },
        brush,
        1.4 * s,
        None,
    );
    // Stem + base
    ctx.DrawLine(
        D2D_POINT_2F { x: cx, y: cy + 3.2 * s },
        D2D_POINT_2F { x: cx, y: cy + 6.2 * s },
        brush,
        1.4 * s,
        None,
    );
    ctx.DrawLine(
        D2D_POINT_2F { x: cx - 2.8 * s, y: cy + 6.2 * s },
        D2D_POINT_2F { x: cx + 2.8 * s, y: cy + 6.2 * s },
        brush,
        1.4 * s,
        None,
    );
    if muted {
        ctx.DrawLine(
            D2D_POINT_2F { x: cx - 6.0 * s, y: cy - 6.0 * s },
            D2D_POINT_2F { x: cx + 6.0 * s, y: cy + 6.0 * s },
            brush,
            1.7 * s,
            None,
        );
    }
}

unsafe fn draw_weather_icon(
    ctx: &ID2D1DeviceContext,
    icon: WeatherIcon,
    cx: f32,
    cy: f32,
    r: f32,
    cutout_hex: u32,
    brush: &ID2D1SolidColorBrush,
) {
    match icon {
        WeatherIcon::ClearDay => {
            brush.SetColor(&color(ACCENT_AMBER, 1.0));
            ctx.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: r * 0.55, radiusY: r * 0.55 }, brush);
            ctx.DrawEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: r * 0.85, radiusY: r * 0.85 }, brush, 1.2, None);
        }
        WeatherIcon::ClearNight => {
            brush.SetColor(&color(TEXT_PRIMARY, 1.0));
            ctx.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: r * 0.6, radiusY: r * 0.6 }, brush);
            brush.SetColor(&color(cutout_hex, 1.0));
            ctx.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx + r * 0.25, y: cy - r * 0.2 }, radiusX: r * 0.5, radiusY: r * 0.5 }, brush);
        }
        WeatherIcon::PartlyCloudy => {
            brush.SetColor(&color(ACCENT_AMBER, 1.0));
            ctx.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx - r * 0.25, y: cy - r * 0.25 }, radiusX: r * 0.42, radiusY: r * 0.42 }, brush);
            brush.SetColor(&color(TEXT_PRIMARY, 0.92));
            ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: cx - r * 0.65, top: cy - r * 0.05, right: cx + r * 0.75, bottom: cy + r * 0.55 }, radiusX: r * 0.3, radiusY: r * 0.3 }, brush);
        }
        WeatherIcon::Cloudy | WeatherIcon::Fog => {
            brush.SetColor(&color(TEXT_SECONDARY, 1.0));
            ctx.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx - r * 0.12, y: cy - r * 0.18 }, radiusX: r * 0.38, radiusY: r * 0.34 }, brush);
            ctx.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx + r * 0.25, y: cy - r * 0.06 }, radiusX: r * 0.26, radiusY: r * 0.24 }, brush);
            ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: cx - r * 0.72, top: cy - r * 0.12, right: cx + r * 0.72, bottom: cy + r * 0.42 }, radiusX: r * 0.27, radiusY: r * 0.27 }, brush);
        }
        WeatherIcon::Rain | WeatherIcon::Storm => {
            brush.SetColor(&color(TEXT_SECONDARY, 1.0));
            ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: cx - r * 0.75, top: cy - r * 0.45, right: cx + r * 0.75, bottom: cy + r * 0.15 }, radiusX: r * 0.3, radiusY: r * 0.3 }, brush);
            brush.SetColor(&color(if icon == WeatherIcon::Storm { ACCENT_AMBER } else { ACCENT_EMERALD }, 1.0));
            ctx.DrawLine(D2D_POINT_2F { x: cx - r * 0.3, y: cy + r * 0.3 }, D2D_POINT_2F { x: cx - r * 0.45, y: cy + r * 0.7 }, brush, 1.5, None);
            ctx.DrawLine(D2D_POINT_2F { x: cx + r * 0.2, y: cy + r * 0.3 }, D2D_POINT_2F { x: cx + r * 0.05, y: cy + r * 0.7 }, brush, 1.5, None);
        }
    }
}

unsafe fn draw_flush_notch(
    ctx: &ID2D1DeviceContext,
    factory: &ID2D1Factory1,
    rect: D2D_RECT_F,
    radius: f32,
    brush: &ID2D1SolidColorBrush,
    border_hex: u32,
    border_alpha: f32,
    inset_stroke: bool,
) {
    let r = radius.min((rect.right - rect.left) * 0.5).min((rect.bottom - rect.top) * 0.85);
    if let Ok(fill_geo) = factory.CreatePathGeometry() {
        if let Ok(sink) = fill_geo.Open() {
            sink.BeginFigure(D2D_POINT_2F { x: rect.left, y: rect.top }, D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLine(D2D_POINT_2F { x: rect.right, y: rect.top });
            sink.AddLine(D2D_POINT_2F { x: rect.right, y: rect.bottom - r });
            sink.AddArc(&D2D1_ARC_SEGMENT { point: D2D_POINT_2F { x: rect.right - r, y: rect.bottom }, size: D2D_SIZE_F { width: r, height: r }, rotationAngle: 0.0, sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE, arcSize: D2D1_ARC_SIZE_SMALL });
            sink.AddLine(D2D_POINT_2F { x: rect.left + r, y: rect.bottom });
            sink.AddArc(&D2D1_ARC_SEGMENT { point: D2D_POINT_2F { x: rect.left, y: rect.bottom - r }, size: D2D_SIZE_F { width: r, height: r }, rotationAngle: 0.0, sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE, arcSize: D2D1_ARC_SIZE_SMALL });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            if sink.Close().is_ok() {
                ctx.FillGeometry(&fill_geo, brush, None);
            }
        }
    }
    let sr_off = if inset_stroke { 0.5 } else { 0.0 };
    let sl = rect.left + sr_off;
    let sr = rect.right - sr_off;
    let sb = rect.bottom - sr_off;
    let srad = (r - sr_off).max(1.0);
    if let Ok(stroke_geo) = factory.CreatePathGeometry() {
        if let Ok(sink) = stroke_geo.Open() {
            sink.BeginFigure(D2D_POINT_2F { x: sr, y: rect.top }, D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddLine(D2D_POINT_2F { x: sr, y: sb - srad });
            sink.AddArc(&D2D1_ARC_SEGMENT { point: D2D_POINT_2F { x: sr - srad, y: sb }, size: D2D_SIZE_F { width: srad, height: srad }, rotationAngle: 0.0, sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE, arcSize: D2D1_ARC_SIZE_SMALL });
            sink.AddLine(D2D_POINT_2F { x: sl + srad, y: sb });
            sink.AddArc(&D2D1_ARC_SEGMENT { point: D2D_POINT_2F { x: sl, y: sb - srad }, size: D2D_SIZE_F { width: srad, height: srad }, rotationAngle: 0.0, sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE, arcSize: D2D1_ARC_SIZE_SMALL });
            sink.AddLine(D2D_POINT_2F { x: sl, y: rect.top });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            if sink.Close().is_ok() {
                brush.SetColor(&color(border_hex, border_alpha));
                ctx.DrawGeometry(&stroke_geo, brush, 1.0, None);
            }
        }
    }
}

fn cubic_bezier_pt(
    p0: D2D_POINT_2F,
    p1: D2D_POINT_2F,
    p2: D2D_POINT_2F,
    p3: D2D_POINT_2F,
    t: f32,
) -> D2D_POINT_2F {
    let u = 1.0 - t;
    let uu = u * u;
    let tt = t * t;
    let w0 = uu * u;
    let w1 = 3.0 * uu * t;
    let w2 = 3.0 * u * tt;
    let w3 = tt * t;
    D2D_POINT_2F {
        x: w0 * p0.x + w1 * p1.x + w2 * p2.x + w3 * p3.x,
        y: w0 * p0.y + w1 * p1.y + w2 * p2.y + w3 * p3.y,
    }
}

pub(super) fn inset(r: D2D_RECT_F, dx: f32, dy: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: r.left + dx, top: r.top + dy, right: r.right - dx, bottom: r.bottom - dy }
}

fn format_mmss(ms: u64) -> String {
    let total_secs = ms / 1000;
    format!("{}:{:02}", total_secs / 60, total_secs % 60)
}

fn format_short_id_date(dt: chrono::DateTime<Local>) -> String {
    format!("{} {} {}", id_weekday_short(dt.weekday()), dt.day(), id_month_short(dt.month()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relative_luminance(hex: u32) -> f64 {
        let chan = |shift: u32| {
            let c = ((hex >> shift) & 0xFF) as f64 / 255.0;
            if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * chan(16) + 0.7152 * chan(8) + 0.0722 * chan(0)
    }

    fn contrast_ratio(fg: u32, bg: u32) -> f64 {
        let l1 = relative_luminance(fg);
        let l2 = relative_luminance(bg);
        let (hi, lo) = if l1 > l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn wcag_aa_contrast_verified_for_all_palette_pairs() {
        assert!(contrast_ratio(TEXT_PRIMARY, SURFACE_BASE) >= 4.5);
        assert!(contrast_ratio(TEXT_SECONDARY, SURFACE_BASE) >= 4.5);
        assert!(contrast_ratio(TEXT_MUTED, SURFACE_BASE) >= 4.5);
        assert!(contrast_ratio(ACCENT_EMERALD, SURFACE_BASE) >= 4.5);
        assert!(contrast_ratio(ACCENT_EMERALD, SURFACE_ACCENT_TINT) >= 4.5);
        assert!(contrast_ratio(TEXT_ON_ACCENT, ACCENT_EMERALD) >= 4.5);
        assert!(contrast_ratio(ACCENT_AMBER, SURFACE_BASE) >= 4.5);
        assert!(contrast_ratio(TEXT_ERROR, SURFACE_BASE) >= 4.5);
        assert!(contrast_ratio(TEXT_ERROR, SURFACE_MUTED_RED) >= 4.5);
        assert!(contrast_ratio(BORDER_CONTROL, SURFACE_BASE) >= 3.0);
        assert!(contrast_ratio(TEXT_PRIMARY, SURFACE_ELEVATED) >= 4.5);
        assert!(contrast_ratio(TEXT_SECONDARY, SURFACE_ELEVATED) >= 4.5);
        assert!(contrast_ratio(TEXT_PRIMARY, SURFACE_ACTIVE_PILL) >= 4.5);
        assert!(contrast_ratio(TEXT_PRIMARY, SKY_BG) >= 4.5);
        assert!(contrast_ratio(TEXT_MUTED, SKY_BG) >= 4.5);
        assert!(contrast_ratio(ACCENT_EMERALD, SKY_BG) >= 4.5);
    }

    #[test]
    fn wcag_aa_contrast_verified_for_glass_over_pure_white() {
        let blend = |fg_hex: u32, bg_hex: u32, alpha: f64| -> u32 {
            let chan = |shift: u32| -> u32 {
                let f = ((fg_hex >> shift) & 0xFF) as f64;
                let b = ((bg_hex >> shift) & 0xFF) as f64;
                (f * alpha + b * (1.0 - alpha)).round().clamp(0.0, 255.0) as u32
            };
            (chan(16) << 16) | (chan(8) << 8) | chan(0)
        };
        let worst_bg = blend(SURFACE_GLASS_TINT, 0xFFFFFF, SURFACE_GLASS_ALPHA as f64);
        assert!(contrast_ratio(TEXT_PRIMARY, worst_bg) >= 4.5);
        assert!(contrast_ratio(TEXT_SECONDARY, worst_bg) >= 4.5);
        assert!(contrast_ratio(TEXT_MUTED, worst_bg) >= 4.5);
        assert!(contrast_ratio(ACCENT_EMERALD, worst_bg) >= 4.5);
        assert!(contrast_ratio(ACCENT_AMBER, worst_bg) >= 4.5);
        assert!(contrast_ratio(TEXT_ERROR, worst_bg) >= 4.5);
    }
}
