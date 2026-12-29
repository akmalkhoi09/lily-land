use crate::config::DockConfig;
use crate::services::dock::{app_label_from_path, exe_key, AppWindow, RunningApp};
use crate::state::spring::Spring;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

pub const DOCK_ICON_BASE: f32 = 44.0;
pub const DOCK_ICON_MAX: f32 = 62.0;
pub const DOCK_ICON_GAP: f32 = 8.0;
pub const DOCK_DIVIDER_GAP: f32 = 16.0;
pub const DOCK_BAR_H: f32 = 60.0;
pub const DOCK_PAD_X: f32 = 12.0;
pub const DOCK_BOTTOM_MARGIN: f32 = 8.0;
pub const DOCK_STATUS_GAP: f32 = 10.0;
pub const DOCK_WIN_HEIGHT: i32 = 124;
pub const START_MENU_KEY: &str = "__lily_start_menu__";

pub fn status_pill_width(has_battery: bool) -> f32 {
    if has_battery { 268.0 } else { 216.0 }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockItem {
    pub exe_path: String,
    pub exe_key: String,
    pub label: String,
    pub pinned: bool,
    pub windows: Vec<AppWindow>,
    pub is_foreground: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct DockItemLayout {
    pub index: usize,
    pub cx: f32,
    pub size: f32,
    pub icon_rect: D2D_RECT_F,
    pub hit_rect: D2D_RECT_F,
}

pub struct DockState {
    pub items: Vec<DockItem>,
    pub pinned_count: usize,
    pub foreground_hwnd: Option<isize>,
    pub hover_x: Option<f32>,
    pub hovered_index: Option<usize>,
    pub hover_scales: Vec<f32>,
    pub reveal_spring: Spring,
    pub edge_revealed: bool,
    pub fullscreen_hidden: bool,
}

impl Default for DockState {
    fn default() -> Self {
        Self::new()
    }
}

impl DockState {
    pub fn new() -> Self {
        let mut reveal_spring = Spring::new(1.0);
        reveal_spring.stiffness = 340.0;
        reveal_spring.damping = 28.0;
        Self {
            items: Vec::new(),
            pinned_count: 0,
            foreground_hwnd: None,
            hover_x: None,
            hovered_index: None,
            hover_scales: Vec::new(),
            reveal_spring,
            edge_revealed: false,
            fullscreen_hidden: false,
        }
    }

    pub fn sync_items(
        &mut self,
        pinned_apps: &[String],
        running: &[RunningApp],
        foreground_exe: Option<&str>,
        foreground_hwnd: Option<isize>,
    ) {
        let mut items: Vec<DockItem> = Vec::with_capacity(1 + pinned_apps.len() + running.len());
        let mut matched_keys: Vec<String> = vec![START_MENU_KEY.to_string()];
        let fg_key = foreground_exe.map(exe_key);

        items.push(DockItem {
            exe_path: START_MENU_KEY.to_string(),
            exe_key: START_MENU_KEY.to_string(),
            label: "Start".to_string(),
            pinned: true,
            windows: Vec::new(),
            is_foreground: false,
        });

        for path in pinned_apps {
            let key = exe_key(path);
            if key.is_empty() || key == START_MENU_KEY || items.iter().any(|it| it.exe_key == key) {
                continue;
            }
            let running_match = running.iter().find(|r| exe_key(&r.exe_path) == key);
            let (label, windows) = match running_match {
                Some(r) => (r.label.clone(), r.windows.clone()),
                None => (app_label_from_path(path), Vec::new()),
            };
            let is_fg = fg_key.as_deref() == Some(key.as_str());
            matched_keys.push(key.clone());
            items.push(DockItem {
                exe_path: path.clone(),
                exe_key: key,
                label,
                pinned: true,
                windows,
                is_foreground: is_fg,
            });
        }
        let pinned_count = items.len();

        for r in running {
            let key = exe_key(&r.exe_path);
            if matched_keys.contains(&key) {
                continue;
            }
            let is_fg = fg_key.as_deref() == Some(key.as_str());
            items.push(DockItem {
                exe_path: r.exe_path.clone(),
                exe_key: key,
                label: r.label.clone(),
                pinned: false,
                windows: r.windows.clone(),
                is_foreground: is_fg,
            });
        }

        self.pinned_count = pinned_count;
        self.foreground_hwnd = foreground_hwnd;
        self.items = items;
        self.hover_scales.resize(self.items.len(), 0.0);
        if self.hovered_index.is_some_and(|i| i >= self.items.len()) {
            self.hovered_index = None;
        }
    }

    pub fn should_hide_for_auto_hide(&self, config: &DockConfig, slim_context: bool) -> bool {
        config.auto_hide_on_maximized && slim_context && !self.edge_revealed
    }

    pub fn sync_reveal_target(&mut self, config: &DockConfig, slim_context: bool) {
        let target = if self.fullscreen_hidden || self.should_hide_for_auto_hide(config, slim_context)
        {
            0.0
        } else {
            1.0
        };
        self.reveal_spring.set_target(target);
    }

    pub fn target_magnify_factor(dist_px: f32) -> f32 {
        let radius = (DOCK_ICON_BASE + DOCK_ICON_GAP) * 2.15;
        if dist_px.abs() >= radius {
            return 0.0;
        }
        let t = dist_px / radius;
        (-t * t * 3.0).exp().clamp(0.0, 1.0)
    }

    pub fn step_animations(&mut self, dt: f32, reduced_motion: bool, magnify: bool) -> bool {
        let dt_c = dt.clamp(0.0, 0.05);
        self.reveal_spring.step(dt_c, reduced_motion);

        let n = self.items.len();
        self.hover_scales.resize(n, 0.0);
        let base_stride = DOCK_ICON_BASE + DOCK_ICON_GAP;
        let total_base_w = if n == 0 {
            0.0
        } else {
            n as f32 * DOCK_ICON_BASE + (n - 1) as f32 * DOCK_ICON_GAP
        };
        let has_divider = self.pinned_count > 0 && self.pinned_count < n;
        let approx_w = total_base_w + if has_divider { DOCK_DIVIDER_GAP } else { 0.0 };

        let mut scales_moving = false;
        let lerp_alpha = if reduced_motion {
            1.0
        } else {
            (1.0 - (-dt_c * 18.0).exp()).clamp(0.0, 1.0)
        };
        for i in 0..n {
            let target = if magnify {
                if let Some(hx) = self.hover_x {
                    // Use un-magnified center distance so the bell curve stays steady while growing.
                    let div_off = if has_divider && i >= self.pinned_count {
                        DOCK_DIVIDER_GAP
                    } else {
                        0.0
                    };
                    let cx_norm = -approx_w * 0.5 + i as f32 * base_stride + DOCK_ICON_BASE * 0.5 + div_off;
                    Self::target_magnify_factor(hx - cx_norm)
                } else {
                    0.0
                }
            } else {
                0.0
            };
            let cur = self.hover_scales[i];
            let next = cur + (target - cur) * lerp_alpha;
            if (next - target).abs() > 0.004 {
                scales_moving = true;
                self.hover_scales[i] = next;
            } else {
                self.hover_scales[i] = target;
            }
        }
        !self.reveal_spring.is_settled() || scales_moving
    }

    pub fn compute_layout(
        &self,
        win_w: f32,
        magnify: bool,
        status_w: f32,
    ) -> (D2D_RECT_F, D2D_RECT_F, Option<f32>, Vec<DockItemLayout>) {
        let n = self.items.len();
        let has_divider = self.pinned_count > 0 && self.pinned_count < n;

        let mut sizes = Vec::with_capacity(n);
        let mut content_w = 0.0f32;
        for i in 0..n {
            let f = if magnify {
                self.hover_scales.get(i).copied().unwrap_or(0.0)
            } else {
                0.0
            };
            let sz = DOCK_ICON_BASE + (DOCK_ICON_MAX - DOCK_ICON_BASE) * f;
            sizes.push(sz);
            content_w += sz;
            if i + 1 < n {
                content_w += DOCK_ICON_GAP;
            }
        }
        if has_divider {
            content_w += DOCK_DIVIDER_GAP;
        }

        let slide_px = (1.0 - self.reveal_spring.value.clamp(0.0, 1.0)) * (DOCK_BAR_H + 22.0);
        let max_bar_w = (win_w - status_w - DOCK_STATUS_GAP - 16.0).max(88.0);
        let max_content_w = (max_bar_w - DOCK_PAD_X * 2.0).max(40.0);
        let fit = if content_w > max_content_w {
            max_content_w / content_w
        } else {
            1.0
        };
        let icon_gap = DOCK_ICON_GAP * fit;
        let div_gap = DOCK_DIVIDER_GAP * fit;
        if fit < 1.0 {
            for sz in &mut sizes {
                *sz *= fit;
            }
            content_w *= fit;
        }
        let bar_w = (content_w + DOCK_PAD_X * 2.0).max(88.0).min(max_bar_w);
        let total_w = bar_w + DOCK_STATUS_GAP + status_w;
        let bar_left = (win_w - total_w) * 0.5;
        let bar_bottom = DOCK_WIN_HEIGHT as f32 - DOCK_BOTTOM_MARGIN + slide_px;
        let bar_top = bar_bottom - DOCK_BAR_H;
        let bar_rect = D2D_RECT_F {
            left: bar_left,
            top: bar_top,
            right: bar_left + bar_w,
            bottom: bar_bottom,
        };
        let status_rect = D2D_RECT_F {
            left: bar_rect.right + DOCK_STATUS_GAP,
            top: bar_top,
            right: bar_rect.right + DOCK_STATUS_GAP + status_w,
            bottom: bar_bottom,
        };

        let mut x = bar_left + (bar_w - content_w) * 0.5;
        let mut divider_x = None;
        let mut layouts = Vec::with_capacity(n);
        let icon_base_bottom = bar_bottom - 10.0;

        for (i, &sz) in sizes.iter().enumerate() {
            if has_divider && i == self.pinned_count {
                divider_x = Some(x + div_gap * 0.5 - icon_gap * 0.5);
                x += div_gap;
            }
            let lift = (sz - DOCK_ICON_BASE * fit).max(0.0) * 0.25;
            let bottom = icon_base_bottom - lift;
            let top = bottom - sz;
            let icon_rect = D2D_RECT_F {
                left: x,
                top,
                right: x + sz,
                bottom,
            };
            let hit_rect = D2D_RECT_F {
                left: x - icon_gap * 0.5,
                top: top - 4.0,
                right: x + sz + icon_gap * 0.5,
                bottom: bar_bottom,
            };
            layouts.push(DockItemLayout {
                index: i,
                cx: x + sz * 0.5,
                size: sz,
                icon_rect,
                hit_rect,
            });
            x += sz + icon_gap;
        }

        (bar_rect, status_rect, divider_x, layouts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_app(path: &str, label: &str, hwnds: Vec<isize>) -> RunningApp {
        let windows = hwnds
            .iter()
            .map(|&h| AppWindow {
                hwnd: h,
                title: format!("{label} #{h}"),
            })
            .collect();
        RunningApp {
            exe_path: path.to_string(),
            label: label.to_string(),
            windows,
        }
    }

    #[test]
    fn pinned_and_running_apps_merge_without_duplicates_and_keep_order() {
        let mut ds = DockState::new();
        let pinned = vec![
            "C:\\Windows\\explorer.exe".to_string(),
            "C:\\Apps\\chrome.exe".to_string(),
        ];
        let running = vec![
            run_app("C:\\APPS\\CHROME.EXE", "Chrome", vec![10, 11]),
            run_app("C:\\Apps\\discord.exe", "Discord", vec![20]),
        ];
        ds.sync_items(&pinned, &running, Some("c:\\apps\\discord.exe"), Some(20));
        assert_eq!(ds.pinned_count, 3);
        assert_eq!(ds.foreground_hwnd, Some(20));
        assert_eq!(ds.items.len(), 4);
        assert_eq!(ds.items[0].exe_key, START_MENU_KEY);
        assert!(ds.items[1].windows.is_empty());
        assert_eq!(ds.items[2].windows.len(), 2);
        assert_eq!(ds.items[2].windows[1].title, "Chrome #11");
        assert!(ds.items[2].pinned);
        assert!(!ds.items[3].pinned);
        assert!(ds.items[3].is_foreground);
    }

    #[test]
    fn status_pill_sits_right_of_dock_bar_and_fits_window() {
        let mut ds = DockState::new();
        let pinned = vec![
            "C:\\Windows\\explorer.exe".to_string(),
            "C:\\Apps\\chrome.exe".to_string(),
        ];
        ds.sync_items(&pinned, &[], None, None);
        let sw = status_pill_width(true);
        let (bar, status, _, layouts) = ds.compute_layout(1440.0, false, sw);
        assert!((status.left - (bar.right + DOCK_STATUS_GAP)).abs() < 1e-3);
        assert!((status.right - status.left - sw).abs() < 1e-3);
        assert_eq!(status.top, bar.top);
        assert_eq!(status.bottom, bar.bottom);
        assert!(status.right <= 1440.0);
        assert_eq!(layouts.len(), 3);
        assert!(layouts[0].icon_rect.left >= bar.left);
        assert!(layouts[2].icon_rect.right <= bar.right);
    }

    #[test]
    fn magnification_peaks_at_hovered_icon_and_tapers_symmetrically() {
        let center = DockState::target_magnify_factor(0.0);
        let near = DockState::target_magnify_factor(52.0);
        let neg_near = DockState::target_magnify_factor(-52.0);
        let far = DockState::target_magnify_factor(200.0);
        assert!((center - 1.0).abs() < 1e-5);
        assert!(near > 0.2 && near < center);
        assert!((near - neg_near).abs() < 1e-5);
        assert_eq!(far, 0.0);
    }

    #[test]
    fn auto_hide_reveals_on_edge_and_stays_hidden_in_fullscreen() {
        let mut ds = DockState::new();
        let cfg = DockConfig::default();
        assert!(ds.should_hide_for_auto_hide(&cfg, true));
        assert!(!ds.should_hide_for_auto_hide(&cfg, false));

        ds.edge_revealed = true;
        assert!(!ds.should_hide_for_auto_hide(&cfg, true));

        ds.fullscreen_hidden = true;
        ds.sync_reveal_target(&cfg, false);
        assert_eq!(ds.reveal_spring.target, 0.0);
    }

    #[test]
    fn compute_layout_scales_down_when_many_apps_overflow() {
        let mut ds = DockState::new();
        let pinned: Vec<String> = (0..12)
            .map(|i| format!("C:\\Apps\\pin{i}.exe"))
            .collect();
        let running: Vec<RunningApp> = (0..12)
            .map(|i| run_app(&format!("C:\\Apps\\run{i}.exe"), "App", vec![100 + i]))
            .collect();
        ds.sync_items(&pinned, &running, None, None);
        let status_w = 268.0;
        let (bar_rect, status_rect, _, layouts) = ds.compute_layout(1280.0, true, status_w);
        assert_eq!(layouts.len(), 25);
        assert!(bar_rect.right + DOCK_STATUS_GAP <= status_rect.left + 0.01);
        for l in &layouts {
            assert!(l.icon_rect.left >= bar_rect.left - 0.01);
            assert!(l.icon_rect.right <= bar_rect.right + 0.01);
        }
    }
}
