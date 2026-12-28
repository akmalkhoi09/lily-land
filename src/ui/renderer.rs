use crate::config::IslandStyle;
use crate::events::{AlbumArt, ExpandedTab, PlaybackStatus, UiAction};
use crate::services::lyrics::{active_line_index, LyricsState};
use crate::services::notifications::NotificationAccessState;
use crate::services::prayer::{format_countdown, PrayerName};
use crate::state::{IslandMode, IslandState, PrayerLoadState};
use chrono::{Datelike, Local, Weekday};
use std::time::Instant;
use windows::core::PCWSTR;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT,
    D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1DeviceContext, ID2D1Factory1, ID2D1RenderTarget, D2D1_ARC_SEGMENT,
    D2D1_ARC_SIZE_SMALL, D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT, D2D1_SWEEP_DIRECTION_CLOCKWISE,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteTextFormat, DWRITE_FONT_FEATURE, DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_READING_DIRECTION_LEFT_TO_RIGHT,
    DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

// Palette from DESIGN.md (WCAG 2.x verified by unit test below).
pub const SURFACE_BASE: u32 = 0x0A0A0C;
pub const SURFACE_ELEVATED: u32 = 0x16161A;
pub const BORDER_HAIRLINE: u32 = 0x2A2A32;
pub const BORDER_CONTROL: u32 = 0x6E6E7A;
pub const TEXT_PRIMARY: u32 = 0xF5F5F7;
pub const TEXT_SECONDARY: u32 = 0xA8A8B3;
pub const TEXT_MUTED: u32 = 0x8E8E9A;
pub const ACCENT_EMERALD: u32 = 0x34D399;
pub const TEXT_ON_ACCENT: u32 = 0x0A0A0C;
pub const ACCENT_AMBER: u32 = 0xFBBF24;
pub const TEXT_ERROR: u32 = 0xFCA5A5;

fn color(hex: u32, alpha: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((hex >> 16) & 0xFF) as f32 / 255.0,
        g: ((hex >> 8) & 0xFF) as f32 / 255.0,
        b: (hex & 0xFF) as f32 / 255.0,
        a: alpha,
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[derive(Debug, Clone)]
pub struct HitRegion {
    pub rect: D2D_RECT_F,
    pub action: UiAction,
    pub is_interactive: bool,
}

#[derive(Debug, Clone)]
pub struct RenderFrameOutput {
    pub pill_rect: D2D_RECT_F,
    pub corner_radius: f32,
    pub hits: Vec<HitRegion>,
}

pub struct IslandRenderer {
    fmt_clock: IDWriteTextFormat,
    fmt_body: IDWriteTextFormat,
    fmt_body_med: IDWriteTextFormat,
    fmt_heading: IDWriteTextFormat,
    fmt_meta: IDWriteTextFormat,
    fmt_meta_wrap: IDWriteTextFormat,
    fmt_meta_center: IDWriteTextFormat,
    fmt_meta_right: IDWriteTextFormat,
    art_key: String,
    art_bitmap: Option<ID2D1Bitmap>,
    started_at: Instant,
}

impl IslandRenderer {
    pub fn new(dw: &IDWriteFactory) -> windows::core::Result<Self> {
        let make_fmt = |size: f32,
                        weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
                        align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
                        wrap: bool|
         -> windows::core::Result<IDWriteTextFormat> {
            let family = wide("Segoe UI Variable");
            let locale = wide("id-ID");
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
                let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = fmt.SetWordWrapping(if wrap {
                    DWRITE_WORD_WRAPPING_WRAP
                } else {
                    DWRITE_WORD_WRAPPING_NO_WRAP
                });
                let _ = fmt.SetReadingDirection(DWRITE_READING_DIRECTION_LEFT_TO_RIGHT);
                Ok(fmt)
            }
        };

        Ok(Self {
            fmt_clock: make_fmt(
                12.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                false,
            )?,
            fmt_body: make_fmt(
                12.0,
                DWRITE_FONT_WEIGHT_REGULAR,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                false,
            )?,
            fmt_body_med: make_fmt(
                12.5,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                false,
            )?,
            fmt_heading: make_fmt(
                14.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                false,
            )?,
            fmt_meta: make_fmt(
                11.0,
                DWRITE_FONT_WEIGHT_REGULAR,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                false,
            )?,
            fmt_meta_wrap: {
                let f = make_fmt(
                    11.0,
                    DWRITE_FONT_WEIGHT_REGULAR,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                    true,
                )?;
                unsafe {
                    let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
                }
                f
            },
            fmt_meta_center: make_fmt(
                11.5,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                false,
            )?,
            fmt_meta_right: make_fmt(
                11.5,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
                false,
            )?,
            art_key: String::new(),
            art_bitmap: None,
            started_at: Instant::now(),
        })
    }

    pub fn invalidate_gpu(&mut self) {
        self.art_key.clear();
        self.art_bitmap = None;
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
            ID2D1RenderTarget::CreateBitmap(
                ctx,
                size,
                Some(art.bgra.as_ptr() as *const _),
                art.width * 4,
                &props,
            )
            .ok()?
        };
        self.art_key = key.to_string();
        self.art_bitmap = Some(bmp.clone());
        Some(bmp)
    }

    pub fn render(
        &mut self,
        ctx: &ID2D1DeviceContext,
        d2d_factory: &ID2D1Factory1,
        dw: &IDWriteFactory,
        win_w: f32,
        state: &IslandState,
        now: Instant,
        reduced_motion: bool,
    ) -> RenderFrameOutput {
        let now_local = Local::now();
        let now_dt = now_local.naive_local();
        let is_notch = state.config.island.style == IslandStyle::FlushNotch;
        let flush_top = is_notch || state.current_mode == IslandMode::Slim;
        let pill_w = state.width_spring.value.max(72.0).min(win_w - 8.0);
        let pill_h = state.height_spring.value.max(8.0);
        let radius = state.radius_spring.value.min(pill_h * 0.5).max(4.0);

        let left = (win_w - pill_w) * 0.5;
        let top = if flush_top { 0.0 } else { 2.0 };
        let pill_rect = D2D_RECT_F {
            left,
            top,
            right: left + pill_w,
            bottom: top + pill_h,
        };

        let mut hits: Vec<HitRegion> = Vec::new();
        let art_bmp = state
            .media
            .as_ref()
            .and_then(|m| self.ensure_art_bitmap(ctx, &m.track_key(), m.art.as_ref()));

        unsafe {
            let brush = ID2D1RenderTarget::CreateSolidColorBrush(
                ctx,
                &color(SURFACE_BASE, 0.96),
                None,
            )
            .expect("solid brush");

            let border_hex = if state.current_mode == IslandMode::PrayerAlert {
                ACCENT_AMBER
            } else {
                BORDER_HAIRLINE
            };

            if flush_top {
                draw_flush_notch(ctx, d2d_factory, pill_rect, radius, &brush, border_hex);
            } else {
                let rr = D2D1_ROUNDED_RECT {
                    rect: pill_rect,
                    radiusX: radius,
                    radiusY: radius,
                };
                ctx.FillRoundedRectangle(&rr, &brush);
                brush.SetColor(&color(border_hex, 1.0));
                ctx.DrawRoundedRectangle(&rr, &brush, 1.0, None);
            }

            match state.current_mode {
                IslandMode::Slim => {
                    let bar_w = 28.0;
                    let bar_h = 2.5;
                    let cx = (pill_rect.left + pill_rect.right) * 0.5;
                    let cy = (pill_rect.top + pill_rect.bottom) * 0.5;
                    let ind_hex = if state.has_live_indicator(now_dt) {
                        ACCENT_EMERALD
                    } else {
                        BORDER_CONTROL
                    };
                    brush.SetColor(&color(ind_hex, 1.0));
                    ctx.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: cx - bar_w * 0.5,
                                top: cy - bar_h * 0.5,
                                right: cx + bar_w * 0.5,
                                bottom: cy + bar_h * 0.5,
                            },
                            radiusX: 1.25,
                            radiusY: 1.25,
                        },
                        &brush,
                    );
                    hits.push(HitRegion {
                        rect: pill_rect,
                        action: UiAction::ToggleExpand,
                        is_interactive: true,
                    });
                }
                IslandMode::Standby => {
                    let clock = if state.config.island.show_date_in_standby {
                        format!("{}  {}", format_short_id_date(now_local), now_local.format("%H:%M"))
                    } else {
                        now_local.format("%H:%M").to_string()
                    };
                    let live = state.has_live_indicator(now_dt);
                    if live {
                        brush.SetColor(&color(ACCENT_EMERALD, 1.0));
                        ctx.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: D2D_POINT_2F {
                                    x: pill_rect.left + 18.0,
                                    y: (pill_rect.top + pill_rect.bottom) * 0.5,
                                },
                                radiusX: 3.5,
                                radiusY: 3.5,
                            },
                            &brush,
                        );
                    }
                    let text_rect = D2D_RECT_F {
                        left: pill_rect.left + if live { 22.0 } else { 8.0 },
                        top: pill_rect.top,
                        right: pill_rect.right - 8.0,
                        bottom: pill_rect.bottom,
                    };
                    self.draw_tabular_text(
                        ctx,
                        dw,
                        &clock,
                        &self.fmt_clock,
                        text_rect,
                        &brush,
                        TEXT_PRIMARY,
                    );
                    hits.push(HitRegion {
                        rect: pill_rect,
                        action: UiAction::ToggleExpand,
                        is_interactive: true,
                    });
                }
                IslandMode::Preview => {
                    let label = if let Some(m) = &state.media {
                        if !m.title.trim().is_empty() {
                            format!("{} - {}", m.title, m.artist)
                        } else {
                            "Tidak ada media".to_string()
                        }
                    } else if let Some(ps) = state.prayer_status(now_dt) {
                        format!(
                            "{} {} ({})",
                            ps.next_name.label(),
                            ps.next_time.format("%H:%M"),
                            format_countdown(ps.remaining_secs)
                        )
                    } else {
                        now_local.format("%H:%M").to_string()
                    };
                    let inner = inset(pill_rect, 14.0, 0.0);
                    self.draw_text(ctx, &label, &self.fmt_body_med, inner, &brush, TEXT_PRIMARY);
                    hits.push(HitRegion {
                        rect: pill_rect,
                        action: UiAction::ToggleExpand,
                        is_interactive: true,
                    });
                }
                IslandMode::CompactMusic => {
                    self.draw_compact_music(
                        ctx,
                        pill_rect,
                        state,
                        art_bmp.as_ref(),
                        now,
                        reduced_motion,
                        &brush,
                    );
                    hits.push(HitRegion {
                        rect: pill_rect,
                        action: UiAction::ToggleExpand,
                        is_interactive: true,
                    });
                }
                IslandMode::SplitMusicPrayer => {
                    let ps = state.prayer_status(now_dt);
                    let playing = state.is_media_playing();
                    if playing && ps.is_some() {
                        let split_x = pill_rect.right - 122.0;
                        let left_rect = D2D_RECT_F {
                            right: split_x - 6.0,
                            ..pill_rect
                        };
                        let right_rect = D2D_RECT_F {
                            left: split_x + 4.0,
                            top: pill_rect.top + 5.0,
                            right: pill_rect.right - 6.0,
                            bottom: pill_rect.bottom - 5.0,
                        };
                        self.draw_compact_music(
                            ctx,
                            left_rect,
                            state,
                            art_bmp.as_ref(),
                            now,
                            reduced_motion,
                            &brush,
                        );
                        brush.SetColor(&color(SURFACE_ELEVATED, 1.0));
                        ctx.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: right_rect,
                                radiusX: 14.0,
                                radiusY: 14.0,
                            },
                            &brush,
                        );
                        if let Some(ps) = ps {
                            let badge = format!(
                                "{} {}",
                                ps.next_name.label(),
                                format_countdown(ps.remaining_secs)
                            );
                            self.draw_tabular_text(
                                ctx,
                                dw,
                                &badge,
                                &self.fmt_meta_center,
                                right_rect,
                                &brush,
                                ACCENT_AMBER,
                            );
                        }
                        hits.push(HitRegion {
                            rect: right_rect,
                            action: UiAction::SwapSplitFocus,
                            is_interactive: true,
                        });
                        hits.push(HitRegion {
                            rect: left_rect,
                            action: UiAction::ToggleExpand,
                            is_interactive: true,
                        });
                    } else if let Some(ps) = ps {
                        let label = format!(
                            "Menuju {} {} ({})",
                            ps.next_name.label(),
                            ps.next_time.format("%H:%M"),
                            format_countdown(ps.remaining_secs)
                        );
                        self.draw_tabular_text(
                            ctx,
                            dw,
                            &label,
                            &self.fmt_clock,
                            inset(pill_rect, 14.0, 0.0),
                            &brush,
                            ACCENT_AMBER,
                        );
                        hits.push(HitRegion {
                            rect: pill_rect,
                            action: UiAction::ToggleExpand,
                            is_interactive: true,
                        });
                    }
                }
                IslandMode::PrayerAlert => {
                    if let Some(alert) = &state.prayer_alert {
                        let heading = format!(
                            "Waktu {} telah masuk ({})",
                            alert.name.label(),
                            alert.time.format("%H:%M")
                        );
                        brush.SetColor(&color(ACCENT_AMBER, 1.0));
                        ctx.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: D2D_POINT_2F {
                                    x: pill_rect.left + 22.0,
                                    y: (pill_rect.top + pill_rect.bottom) * 0.5,
                                },
                                radiusX: 5.0,
                                radiusY: 5.0,
                            },
                            &brush,
                        );
                        self.draw_text(
                            ctx,
                            &heading,
                            &self.fmt_heading,
                            D2D_RECT_F {
                                left: pill_rect.left + 36.0,
                                top: pill_rect.top + 8.0,
                                right: pill_rect.right - 78.0,
                                bottom: pill_rect.top + 32.0,
                            },
                            &brush,
                            TEXT_PRIMARY,
                        );
                        self.draw_text(
                            ctx,
                            &state.config.prayer.city_name,
                            &self.fmt_meta,
                            D2D_RECT_F {
                                left: pill_rect.left + 36.0,
                                top: pill_rect.top + 30.0,
                                right: pill_rect.right - 78.0,
                                bottom: pill_rect.bottom - 8.0,
                            },
                            &brush,
                            TEXT_SECONDARY,
                        );
                        let btn = D2D_RECT_F {
                            left: pill_rect.right - 72.0,
                            top: pill_rect.top + 15.0,
                            right: pill_rect.right - 14.0,
                            bottom: pill_rect.bottom - 15.0,
                        };
                        self.draw_button(
                            ctx,
                            btn,
                            "Tutup",
                            true,
                            state.focused_control_index == Some(0),
                            &brush,
                        );
                        hits.push(HitRegion {
                            rect: btn,
                            action: UiAction::DismissPrayerAlert,
                            is_interactive: true,
                        });
                    }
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
                        let click_area = D2D_RECT_F {
                            right: pill_rect.right - 64.0,
                            ..pill_rect
                        };
                        self.draw_text(
                            ctx,
                            &toast.item.title,
                            &self.fmt_body_med,
                            D2D_RECT_F {
                                left: pill_rect.left + 16.0,
                                top: pill_rect.top + 10.0,
                                right: click_area.right,
                                bottom: pill_rect.top + 32.0,
                            },
                            &brush,
                            TEXT_PRIMARY,
                        );
                        self.draw_text(
                            ctx,
                            &body_text,
                            &self.fmt_meta,
                            D2D_RECT_F {
                                left: pill_rect.left + 16.0,
                                top: pill_rect.top + 32.0,
                                right: click_area.right,
                                bottom: pill_rect.bottom - 10.0,
                            },
                            &brush,
                            TEXT_SECONDARY,
                        );
                        hits.push(HitRegion {
                            rect: click_area,
                            action: UiAction::ClickNotification {
                                id: toast.item.id,
                                app_id: toast.item.app_id.clone(),
                                app_name: toast.item.app_name.clone(),
                            },
                            is_interactive: true,
                        });
                        let btn = D2D_RECT_F {
                            left: pill_rect.right - 58.0,
                            top: pill_rect.top + 19.0,
                            right: pill_rect.right - 14.0,
                            bottom: pill_rect.bottom - 19.0,
                        };
                        self.draw_button(
                            ctx,
                            btn,
                            "X",
                            false,
                            state.focused_control_index == Some(0),
                            &brush,
                        );
                        hits.push(HitRegion {
                            rect: btn,
                            action: UiAction::DismissNotification(toast.item.id),
                            is_interactive: true,
                        });
                    }
                }
                IslandMode::Expanded(tab) => {
                    self.draw_expanded(
                        ctx,
                        dw,
                        pill_rect,
                        state,
                        tab,
                        art_bmp.as_ref(),
                        now,
                        now_dt,
                        &mut hits,
                        &brush,
                    );
                }
            }
        }

        RenderFrameOutput {
            pill_rect,
            corner_radius: radius,
            hits,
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
        brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    ) {
        let art_size = 24.0;
        let art_rect = D2D_RECT_F {
            left: rect.left + 10.0,
            top: (rect.top + rect.bottom - art_size) * 0.5,
            right: rect.left + 10.0 + art_size,
            bottom: (rect.top + rect.bottom + art_size) * 0.5,
        };
        if let Some(bmp) = art_bmp {
            ID2D1RenderTarget::DrawBitmap(ctx, bmp, Some(&art_rect), 1.0, Default::default(), None);
        } else {
            brush.SetColor(&color(SURFACE_ELEVATED, 1.0));
            ctx.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: art_rect,
                    radiusX: 6.0,
                    radiusY: 6.0,
                },
                brush,
            );
            brush.SetColor(&color(ACCENT_EMERALD, 1.0));
            ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: (art_rect.left + art_rect.right) * 0.5,
                        y: (art_rect.top + art_rect.bottom) * 0.5,
                    },
                    radiusX: 4.0,
                    radiusY: 4.0,
                },
                brush,
            );
        }

        let display_line = if let Some(m) = &state.media {
            let pos = m.current_position_ms(now);
            match &state.lyrics {
                LyricsState::Synced(track) => active_line_index(&track.synced, pos)
                    .map(|i| track.synced[i].text.clone())
                    .unwrap_or_else(|| format!("{} - {}", m.title, m.artist)),
                _ => {
                    if m.artist.trim().is_empty() {
                        m.title.clone()
                    } else {
                        format!("{} - {}", m.title, m.artist)
                    }
                }
            }
        } else {
            "Tidak ada media".to_string()
        };

        let text_rect = D2D_RECT_F {
            left: art_rect.right + 10.0,
            top: rect.top,
            right: rect.right - 34.0,
            bottom: rect.bottom,
        };
        self.draw_text(ctx, &display_line, &self.fmt_body_med, text_rect, brush, TEXT_PRIMARY);

        // 4-bar equalizer (freezes when paused or reduced motion).
        let eq_x = rect.right - 26.0;
        let eq_cy = (rect.top + rect.bottom) * 0.5;
        let phase = if reduced_motion || !state.is_media_playing() {
            0.4
        } else {
            now.saturating_duration_since(self.started_at).as_secs_f32() * 7.5
        };
        brush.SetColor(&color(ACCENT_EMERALD, 1.0));
        for i in 0..4 {
            let h = if state.is_media_playing() && !reduced_motion {
                4.0 + ((phase + i as f32 * 1.3).sin().abs() * 10.0)
            } else {
                5.0 + (i % 2) as f32 * 3.0
            };
            let bx = eq_x + i as f32 * 4.5;
            ctx.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: bx,
                        top: eq_cy - h * 0.5,
                        right: bx + 2.5,
                        bottom: eq_cy + h * 0.5,
                    },
                    radiusX: 1.2,
                    radiusY: 1.2,
                },
                brush,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_expanded(
        &self,
        ctx: &ID2D1DeviceContext,
        dw: &IDWriteFactory,
        pill_rect: D2D_RECT_F,
        state: &IslandState,
        tab: ExpandedTab,
        art_bmp: Option<&ID2D1Bitmap>,
        now: Instant,
        now_dt: chrono::NaiveDateTime,
        hits: &mut Vec<HitRegion>,
        brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    ) {
        let pad = 16.0;
        let header_y = pill_rect.top + 14.0;
        let tab_h = 28.0;
        let mut x = pill_rect.left + pad;

        for (i, t) in ExpandedTab::ALL.iter().enumerate() {
            let btn_w = 68.0;
            let r = D2D_RECT_F {
                left: x,
                top: header_y,
                right: x + btn_w,
                bottom: header_y + tab_h,
            };
            let active = *t == tab;
            let focused = state.focused_control_index == Some(i);
            self.draw_tab_button(ctx, r, t.label(), active, focused, brush);
            hits.push(HitRegion {
                rect: r,
                action: UiAction::SwitchTab(*t),
                is_interactive: true,
            });
            x += btn_w + 6.0;
        }

        let close_btn = D2D_RECT_F {
            left: pill_rect.right - pad - 28.0,
            top: header_y,
            right: pill_rect.right - pad,
            bottom: header_y + tab_h,
        };
        let settings_btn = D2D_RECT_F {
            left: close_btn.left - 6.0 - 80.0,
            top: header_y,
            right: close_btn.left - 6.0,
            bottom: header_y + tab_h,
        };
        self.draw_button(
            ctx,
            settings_btn,
            "Pengaturan",
            false,
            state.focused_control_index == Some(3),
            brush,
        );
        hits.push(HitRegion {
            rect: settings_btn,
            action: UiAction::OpenSettings,
            is_interactive: true,
        });
        self.draw_button(
            ctx,
            close_btn,
            "X",
            false,
            state.focused_control_index == Some(4),
            brush,
        );
        hits.push(HitRegion {
            rect: close_btn,
            action: UiAction::Collapse,
            is_interactive: true,
        });
        // Clicking the empty header bar collapses the expanded Island.
        hits.push(HitRegion {
            rect: D2D_RECT_F {
                left: pill_rect.left,
                top: pill_rect.top,
                right: pill_rect.right,
                bottom: header_y + tab_h + 6.0,
            },
            action: UiAction::Collapse,
            is_interactive: false,
        });

        let body = D2D_RECT_F {
            left: pill_rect.left + pad,
            top: header_y + tab_h + 12.0,
            right: pill_rect.right - pad,
            bottom: pill_rect.bottom - pad,
        };

        match tab {
            ExpandedTab::Music => self.draw_music_tab(ctx, dw, body, state, art_bmp, now, hits, brush),
            ExpandedTab::Prayer => self.draw_prayer_tab(ctx, dw, body, state, now_dt, brush),
            ExpandedTab::Notifications => self.draw_notifications_tab(ctx, body, state, hits, brush),
        }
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
        brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    ) {
        let Some(m) = &state.media else {
            self.draw_text(
                ctx,
                "Tidak ada media yang diputar.",
                &self.fmt_heading,
                D2D_RECT_F {
                    bottom: body.top + 36.0,
                    ..body
                },
                brush,
                TEXT_PRIMARY,
            );
            self.draw_text(
                ctx,
                "Putar lagu di Spotify, Apple Music, atau browser untuk melihat kontrol dan lirik.",
                &self.fmt_meta,
                D2D_RECT_F {
                    top: body.top + 34.0,
                    bottom: body.top + 64.0,
                    ..body
                },
                brush,
                TEXT_SECONDARY,
            );
            return;
        };

        let art_sz = 54.0;
        let art_rect = D2D_RECT_F {
            left: body.left,
            top: body.top,
            right: body.left + art_sz,
            bottom: body.top + art_sz,
        };
        if let Some(bmp) = art_bmp {
            ID2D1RenderTarget::DrawBitmap(ctx, bmp, Some(&art_rect), 1.0, Default::default(), None);
        } else {
            brush.SetColor(&color(SURFACE_ELEVATED, 1.0));
            ctx.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: art_rect,
                    radiusX: 10.0,
                    radiusY: 10.0,
                },
                brush,
            );
        }

        let info_left = art_rect.right + 12.0;
        self.draw_text(
            ctx,
            &m.title,
            &self.fmt_heading,
            D2D_RECT_F {
                left: info_left,
                top: body.top + 2.0,
                right: body.right - 120.0,
                bottom: body.top + 24.0,
            },
            brush,
            TEXT_PRIMARY,
        );
        self.draw_text(
            ctx,
            &m.artist,
            &self.fmt_meta,
            D2D_RECT_F {
                left: info_left,
                top: body.top + 24.0,
                right: body.right - 120.0,
                bottom: body.top + 42.0,
            },
            brush,
            TEXT_SECONDARY,
        );

        // Transport controls (Prev / Play-Pause / Next).
        let ctrl_y = body.top + 12.0;
        let btn_prev = D2D_RECT_F {
            left: body.right - 114.0,
            top: ctrl_y,
            right: body.right - 82.0,
            bottom: ctrl_y + 28.0,
        };
        let btn_pp = D2D_RECT_F {
            left: body.right - 76.0,
            top: ctrl_y,
            right: body.right - 38.0,
            bottom: ctrl_y + 28.0,
        };
        let btn_next = D2D_RECT_F {
            left: body.right - 32.0,
            top: ctrl_y,
            right: body.right,
            bottom: ctrl_y + 28.0,
        };
        let pp_label = if m.status == PlaybackStatus::Playing {
            "||"
        } else {
            ">"
        };
        self.draw_button(ctx, btn_prev, "<<", false, state.focused_control_index == Some(5), brush);
        self.draw_button(ctx, btn_pp, pp_label, true, state.focused_control_index == Some(6), brush);
        self.draw_button(ctx, btn_next, ">>", false, state.focused_control_index == Some(7), brush);
        hits.push(HitRegion { rect: btn_prev, action: UiAction::MediaPrev, is_interactive: true });
        hits.push(HitRegion { rect: btn_pp, action: UiAction::MediaPlayPause, is_interactive: true });
        hits.push(HitRegion { rect: btn_next, action: UiAction::MediaNext, is_interactive: true });

        // Progress bar.
        let pos_ms = m.current_position_ms(now);
        let ratio = if m.duration_ms > 0 {
            (pos_ms as f32 / m.duration_ms as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let bar_y = art_rect.bottom + 12.0;
        let bar_rect = D2D_RECT_F {
            left: body.left,
            top: bar_y,
            right: body.right,
            bottom: bar_y + 4.0,
        };
        brush.SetColor(&color(SURFACE_ELEVATED, 1.0));
        ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: bar_rect, radiusX: 2.0, radiusY: 2.0 }, brush);
        brush.SetColor(&color(ACCENT_EMERALD, 1.0));
        ctx.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    right: bar_rect.left + (bar_rect.right - bar_rect.left) * ratio,
                    ..bar_rect
                },
                radiusX: 2.0,
                radiusY: 2.0,
            },
            brush,
        );
        let ts_left = format_mmss(pos_ms);
        let ts_right = format_mmss(m.duration_ms);
        self.draw_tabular_text(
            ctx,
            dw,
            &ts_left,
            &self.fmt_meta,
            D2D_RECT_F { left: body.left, top: bar_y + 6.0, right: body.left + 60.0, bottom: bar_y + 20.0 },
            brush,
            TEXT_MUTED,
        );
        self.draw_tabular_text(
            ctx,
            dw,
            &ts_right,
            &self.fmt_meta_right,
            D2D_RECT_F { left: body.right - 60.0, top: bar_y + 6.0, right: body.right, bottom: bar_y + 20.0 },
            brush,
            TEXT_MUTED,
        );

        // Synced lyrics pane.
        let lyrics_top = bar_y + 26.0;
        match &state.lyrics {
            LyricsState::Loading => {
                self.draw_text(
                    ctx,
                    "Mencari lirik di LRCLIB...",
                    &self.fmt_meta,
                    D2D_RECT_F { top: lyrics_top, ..body },
                    brush,
                    TEXT_SECONDARY,
                );
            }
            LyricsState::Synced(track) => {
                let active = active_line_index(&track.synced, pos_ms).unwrap_or(0);
                let start = active.saturating_sub(1);
                let mut ly = lyrics_top;
                for i in start..(start + 3).min(track.synced.len()) {
                    let is_cur = i == active;
                    let fmt = if is_cur { &self.fmt_body_med } else { &self.fmt_meta };
                    let col = if is_cur { TEXT_PRIMARY } else { TEXT_SECONDARY };
                    self.draw_text(
                        ctx,
                        &track.synced[i].text,
                        fmt,
                        D2D_RECT_F { top: ly, bottom: ly + 22.0, ..body },
                        brush,
                        col,
                    );
                    ly += 22.0;
                }
            }
            LyricsState::Plain(text) => {
                let snippet: String = text.lines().take(3).collect::<Vec<_>>().join(" / ");
                self.draw_text(
                    ctx,
                    &snippet,
                    &self.fmt_meta,
                    D2D_RECT_F { top: lyrics_top, ..body },
                    brush,
                    TEXT_SECONDARY,
                );
            }
            LyricsState::NotFound => {
                self.draw_text(
                    ctx,
                    "Lirik tidak ditemukan untuk lagu ini.",
                    &self.fmt_meta,
                    D2D_RECT_F { top: lyrics_top, ..body },
                    brush,
                    TEXT_MUTED,
                );
            }
            LyricsState::Error(err) => {
                self.draw_text(
                    ctx,
                    &format!("Lirik gagal dimuat: {err}"),
                    &self.fmt_meta,
                    D2D_RECT_F { top: lyrics_top, ..body },
                    brush,
                    TEXT_ERROR,
                );
            }
            LyricsState::Idle => {}
        }
    }

    unsafe fn draw_prayer_tab(
        &self,
        ctx: &ID2D1DeviceContext,
        dw: &IDWriteFactory,
        body: D2D_RECT_F,
        state: &IslandState,
        now_dt: chrono::NaiveDateTime,
        brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    ) {
        match &state.prayer {
            PrayerLoadState::Loading => {
                self.draw_text(ctx, "Memuat jadwal sholat...", &self.fmt_body, body, brush, TEXT_SECONDARY);
            }
            PrayerLoadState::Error(err) => {
                self.draw_text(ctx, &format!("Jadwal gagal dimuat: {err}"), &self.fmt_body, body, brush, TEXT_ERROR);
            }
            PrayerLoadState::Ready { today, source, warning, .. } => {
                let next = state.prayer_status(now_dt).map(|s| s.next_name);
                let header = format!("{}", state.config.prayer.city_name);
                self.draw_text(
                    ctx,
                    &header,
                    &self.fmt_heading,
                    D2D_RECT_F { right: body.right - 120.0, bottom: body.top + 24.0, ..body },
                    brush,
                    TEXT_PRIMARY,
                );
                self.draw_text(
                    ctx,
                    source.label(),
                    &self.fmt_meta_right,
                    D2D_RECT_F { left: body.right - 120.0, bottom: body.top + 24.0, ..body },
                    brush,
                    TEXT_MUTED,
                );

                let row_h = 24.0;
                let mut y = body.top + 30.0;
                for (name, time) in today.times {
                    let is_next = next == Some(name);
                    let row = D2D_RECT_F { top: y, bottom: y + row_h, ..body };
                    if is_next {
                        brush.SetColor(&color(SURFACE_ELEVATED, 1.0));
                        ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: row, radiusX: 6.0, radiusY: 6.0 }, brush);
                    }
                    let label_col = if is_next { ACCENT_EMERALD } else { TEXT_PRIMARY };
                    let suffix = if is_next { " (berikutnya)" } else { "" };
                    let label = format!("{}{}", name.label(), suffix);
                    self.draw_text(
                        ctx,
                        &label,
                        if is_next { &self.fmt_body_med } else { &self.fmt_body },
                        inset(row, 10.0, 0.0),
                        brush,
                        label_col,
                    );
                    self.draw_tabular_text(
                        ctx,
                        dw,
                        &time.format("%H:%M").to_string(),
                        &self.fmt_meta_right,
                        inset(row, 10.0, 0.0),
                        brush,
                        if is_next { ACCENT_EMERALD } else { TEXT_SECONDARY },
                    );
                    y += row_h + 2.0;
                }
                if let Some(w) = warning {
                    let _ = PrayerName::Subuh;
                    self.draw_text(
                        ctx,
                        &format!("Catatan offline: {w}"),
                        &self.fmt_meta,
                        D2D_RECT_F { top: y, bottom: body.bottom, ..body },
                        brush,
                        TEXT_MUTED,
                    );
                }
            }
        }
    }

    unsafe fn draw_notifications_tab(
        &self,
        ctx: &ID2D1DeviceContext,
        body: D2D_RECT_F,
        state: &IslandState,
        hits: &mut Vec<HitRegion>,
        brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    ) {
        if state.notification_access != NotificationAccessState::Allowed {
            self.draw_text(
                ctx,
                "Izin notifikasi Windows belum aktif.",
                &self.fmt_heading,
                D2D_RECT_F { bottom: body.top + 32.0, ..body },
                brush,
                ACCENT_AMBER,
            );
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
            self.draw_text(
                ctx,
                msg,
                &self.fmt_meta_wrap,
                D2D_RECT_F { top: body.top + 36.0, bottom: body.bottom, ..body },
                brush,
                TEXT_SECONDARY,
            );
            return;
        }

        if state.recent_notifications.is_empty() {
            self.draw_text(
                ctx,
                "Belum ada notifikasi baru.",
                &self.fmt_heading,
                D2D_RECT_F { bottom: body.top + 34.0, ..body },
                brush,
                TEXT_PRIMARY,
            );
            self.draw_text(
                ctx,
                "Notifikasi dari WhatsApp, Discord, dan aplikasi lain akan muncul otomatis.",
                &self.fmt_meta_wrap,
                D2D_RECT_F { top: body.top + 36.0, bottom: body.bottom, ..body },
                brush,
                TEXT_SECONDARY,
            );
            return;
        }

        let mut y = body.top;
        for (idx, item) in state.recent_notifications.iter().take(3).enumerate() {
            let row = D2D_RECT_F {
                left: body.left,
                top: y,
                right: body.right,
                bottom: y + 48.0,
            };
            brush.SetColor(&color(SURFACE_ELEVATED, 1.0));
            ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: row, radiusX: 8.0, radiusY: 8.0 }, brush);
            if state.focused_control_index == Some(5 + idx) {
                brush.SetColor(&color(ACCENT_EMERALD, 1.0));
                ctx.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: row, radiusX: 8.0, radiusY: 8.0 }, brush, 2.0, None);
            }
            self.draw_text(
                ctx,
                &format!("{} ({})", item.title, item.app_name),
                &self.fmt_body_med,
                D2D_RECT_F { left: row.left + 10.0, top: row.top + 6.0, right: row.right - 10.0, bottom: row.top + 24.0 },
                brush,
                TEXT_PRIMARY,
            );
            let sub = if state.config.notifications.privacy_hide_body {
                "Isi pesan disembunyikan".to_string()
            } else {
                item.body.clone()
            };
            self.draw_text(
                ctx,
                &sub,
                &self.fmt_meta,
                D2D_RECT_F { left: row.left + 10.0, top: row.top + 24.0, right: row.right - 10.0, bottom: row.bottom - 6.0 },
                brush,
                TEXT_SECONDARY,
            );
            hits.push(HitRegion {
                rect: row,
                action: UiAction::ClickNotification {
                    id: item.id,
                    app_id: item.app_id.clone(),
                    app_name: item.app_name.clone(),
                },
                is_interactive: true,
            });
            y += 54.0;
        }
    }

    unsafe fn draw_tab_button(
        &self,
        ctx: &ID2D1DeviceContext,
        rect: D2D_RECT_F,
        label: &str,
        active: bool,
        focused: bool,
        brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    ) {
        let rr = D2D1_ROUNDED_RECT {
            rect,
            radiusX: 8.0,
            radiusY: 8.0,
        };
        if active {
            brush.SetColor(&color(SURFACE_ELEVATED, 1.0));
            ctx.FillRoundedRectangle(&rr, brush);
            brush.SetColor(&color(ACCENT_EMERALD, 1.0));
            ctx.DrawLine(
                D2D_POINT_2F { x: rect.left + 14.0, y: rect.bottom - 2.0 },
                D2D_POINT_2F { x: rect.right - 14.0, y: rect.bottom - 2.0 },
                brush,
                2.0,
                None,
            );
        }
        if focused {
            brush.SetColor(&color(ACCENT_EMERALD, 1.0));
            ctx.DrawRoundedRectangle(&rr, brush, 2.0, None);
        }
        self.draw_text(
            ctx,
            label,
            &self.fmt_meta_center,
            rect,
            brush,
            if active { TEXT_PRIMARY } else { TEXT_SECONDARY },
        );
    }

    unsafe fn draw_button(
        &self,
        ctx: &ID2D1DeviceContext,
        rect: D2D_RECT_F,
        label: &str,
        primary: bool,
        focused: bool,
        brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    ) {
        let rr = D2D1_ROUNDED_RECT {
            rect,
            radiusX: 8.0,
            radiusY: 8.0,
        };
        brush.SetColor(&color(
            if primary { ACCENT_EMERALD } else { SURFACE_ELEVATED },
            1.0,
        ));
        ctx.FillRoundedRectangle(&rr, brush);
        if focused {
            brush.SetColor(&color(ACCENT_EMERALD, 1.0));
            ctx.DrawRoundedRectangle(&rr, brush, 2.0, None);
        } else if !primary {
            brush.SetColor(&color(BORDER_CONTROL, 1.0));
            ctx.DrawRoundedRectangle(&rr, brush, 1.0, None);
        }
        self.draw_text(
            ctx,
            label,
            &self.fmt_meta_center,
            rect,
            brush,
            if primary { TEXT_ON_ACCENT } else { TEXT_PRIMARY },
        );
    }

    unsafe fn draw_text(
        &self,
        ctx: &ID2D1DeviceContext,
        text: &str,
        fmt: &IDWriteTextFormat,
        rect: D2D_RECT_F,
        brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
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
        brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
        hex: u32,
    ) {
        let w: Vec<u16> = text.encode_utf16().collect();
        let width = (rect.right - rect.left).max(1.0);
        let height = (rect.bottom - rect.top).max(1.0);
        if let Ok(layout) = dw.CreateTextLayout(&w, fmt, width, height) {
            if let Ok(typo) = dw.CreateTypography() {
                let _ = typo.AddFontFeature(DWRITE_FONT_FEATURE {
                    nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
                    parameter: 1,
                });
                let _ = layout.SetTypography(
                    &typo,
                    windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_RANGE {
                        startPosition: 0,
                        length: w.len() as u32,
                    },
                );
            }
            brush.SetColor(&color(hex, 1.0));
            ctx.DrawTextLayout(
                D2D_POINT_2F { x: rect.left, y: rect.top },
                &layout,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        } else {
            self.draw_text(ctx, text, fmt, rect, brush, hex);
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

fn format_mmss(ms: u64) -> String {
    let total_secs = ms / 1000;
    format!("{}:{:02}", total_secs / 60, total_secs % 60)
}

fn format_short_id_date(dt: chrono::DateTime<Local>) -> String {
    let day = match dt.weekday() {
        Weekday::Mon => "Sen",
        Weekday::Tue => "Sel",
        Weekday::Wed => "Rab",
        Weekday::Thu => "Kam",
        Weekday::Fri => "Jum",
        Weekday::Sat => "Sab",
        Weekday::Sun => "Min",
    };
    let month = match dt.month() {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "Mei",
        6 => "Jun",
        7 => "Jul",
        8 => "Agu",
        9 => "Sep",
        10 => "Okt",
        11 => "Nov",
        _ => "Des",
    };
    format!("{day}, {} {month}", dt.day())
}

unsafe fn draw_flush_notch(
    ctx: &ID2D1DeviceContext,
    factory: &ID2D1Factory1,
    rect: D2D_RECT_F,
    radius: f32,
    brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    border_hex: u32,
) {
    let r = radius
        .min((rect.right - rect.left) * 0.5)
        .min((rect.bottom - rect.top) * 0.85);
    if let Ok(fill_geo) = factory.CreatePathGeometry() {
        if let Ok(sink) = fill_geo.Open() {
            sink.BeginFigure(
                D2D_POINT_2F { x: rect.left, y: rect.top },
                D2D1_FIGURE_BEGIN_FILLED,
            );
            sink.AddLine(D2D_POINT_2F { x: rect.right, y: rect.top });
            sink.AddLine(D2D_POINT_2F { x: rect.right, y: rect.bottom - r });
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: D2D_POINT_2F { x: rect.right - r, y: rect.bottom },
                size: D2D_SIZE_F { width: r, height: r },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: D2D1_ARC_SIZE_SMALL,
            });
            sink.AddLine(D2D_POINT_2F { x: rect.left + r, y: rect.bottom });
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: D2D_POINT_2F { x: rect.left, y: rect.bottom - r },
                size: D2D_SIZE_F { width: r, height: r },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: D2D1_ARC_SIZE_SMALL,
            });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            if sink.Close().is_ok() {
                ctx.FillGeometry(&fill_geo, brush, None);
            }
        }
    }
    if let Ok(stroke_geo) = factory.CreatePathGeometry() {
        if let Ok(sink) = stroke_geo.Open() {
            sink.BeginFigure(
                D2D_POINT_2F { x: rect.right, y: rect.top },
                D2D1_FIGURE_BEGIN_HOLLOW,
            );
            sink.AddLine(D2D_POINT_2F { x: rect.right, y: rect.bottom - r });
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: D2D_POINT_2F { x: rect.right - r, y: rect.bottom },
                size: D2D_SIZE_F { width: r, height: r },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: D2D1_ARC_SIZE_SMALL,
            });
            sink.AddLine(D2D_POINT_2F { x: rect.left + r, y: rect.bottom });
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: D2D_POINT_2F { x: rect.left, y: rect.bottom - r },
                size: D2D_SIZE_F { width: r, height: r },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: D2D1_ARC_SIZE_SMALL,
            });
            sink.AddLine(D2D_POINT_2F { x: rect.left, y: rect.top });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            if sink.Close().is_ok() {
                brush.SetColor(&color(border_hex, 1.0));
                ctx.DrawGeometry(&stroke_geo, brush, 1.0, None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relative_luminance(hex: u32) -> f64 {
        let chan = |shift: u32| {
            let c = ((hex >> shift) & 0xFF) as f64 / 255.0;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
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
        assert!(contrast_ratio(TEXT_ON_ACCENT, ACCENT_EMERALD) >= 4.5);
        assert!(contrast_ratio(ACCENT_AMBER, SURFACE_BASE) >= 4.5);
        assert!(contrast_ratio(TEXT_ERROR, SURFACE_BASE) >= 4.5);
        assert!(contrast_ratio(BORDER_CONTROL, SURFACE_BASE) >= 3.0);
        assert!(contrast_ratio(TEXT_PRIMARY, SURFACE_ELEVATED) >= 4.5);
        assert!(contrast_ratio(TEXT_SECONDARY, SURFACE_ELEVATED) >= 4.5);
    }
}
