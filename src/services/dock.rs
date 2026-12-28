use crate::events::AppEvent;
use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningApp {
    pub exe_path: String,
    pub label: String,
    pub hwnds: Vec<isize>,
    pub primary_hwnd: isize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockIconBgra {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

pub fn app_label_from_path(exe_path: &str) -> String {
    let base = exe_path.rsplit(['\\', '/']).next().unwrap_or(exe_path).trim();
    let stem = if base.len() >= 4 && base[base.len() - 4..].eq_ignore_ascii_case(".exe") {
        &base[..base.len() - 4]
    } else {
        base
    };
    let low = stem.to_ascii_lowercase();
    match low.as_str() {
        "explorer" => "File Explorer".to_string(),
        "chrome" => "Chrome".to_string(),
        "msedge" => "Edge".to_string(),
        "firefox" => "Firefox".to_string(),
        "brave" => "Brave".to_string(),
        "code" => "VS Code".to_string(),
        "wt" | "windowsterminal" => "Terminal".to_string(),
        "powershell" | "pwsh" => "PowerShell".to_string(),
        "cmd" => "Command Prompt".to_string(),
        "notepad" => "Notepad".to_string(),
        "spotify" => "Spotify".to_string(),
        "discord" => "Discord".to_string(),
        "whatsapp" | "whatsapp.root" => "WhatsApp".to_string(),
        "telegram" => "Telegram".to_string(),
        "zoom" => "Zoom".to_string(),
        "slack" => "Slack".to_string(),
        "obs64" | "obs32" => "OBS".to_string(),
        _ => {
            let mut chars = stem.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => "Aplikasi".to_string(),
            }
        }
    }
}

pub fn exe_key(path: &str) -> String {
    path.trim().to_ascii_lowercase()
}

pub fn default_pinned_apps() -> Vec<String> {
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| "C:\\Program Files".to_string());
    let pf86 =
        std::env::var("ProgramFiles(x86)").unwrap_or_else(|_| "C:\\Program Files (x86)".to_string());

    let candidates = [
        "C:\\Windows\\explorer.exe".to_string(),
        format!("{pf}\\Google\\Chrome\\Application\\chrome.exe"),
        format!("{local}\\Google\\Chrome\\Application\\chrome.exe"),
        format!("{pf86}\\Microsoft\\Edge\\Application\\msedge.exe"),
        format!("{local}\\Microsoft\\WindowsApps\\wt.exe"),
        format!("{local}\\Programs\\Microsoft VS Code\\Code.exe"),
        "C:\\Windows\\System32\\notepad.exe".to_string(),
    ];

    let mut seen_labels = Vec::new();
    let mut out = Vec::new();
    for path in candidates {
        if !Path::new(&path).exists() {
            continue;
        }
        let lbl = app_label_from_path(&path);
        if seen_labels.contains(&lbl) {
            continue;
        }
        seen_labels.push(lbl);
        out.push(path);
    }
    out
}

/// Merge newly scanned windows while preserving existing app slot order.
pub fn merge_running_apps(
    prev_order: &mut Vec<String>,
    raw_windows: Vec<(String, isize)>,
) -> Vec<RunningApp> {
    let mut by_key: Vec<(String, RunningApp)> = Vec::new();
    for (exe_path, hwnd) in raw_windows {
        let key = exe_key(&exe_path);
        if let Some((_, app)) = by_key.iter_mut().find(|(k, _)| *k == key) {
            if !app.hwnds.contains(&hwnd) {
                app.hwnds.push(hwnd);
            }
        } else {
            let label = app_label_from_path(&exe_path);
            by_key.push((
                key,
                RunningApp {
                    exe_path,
                    label,
                    hwnds: vec![hwnd],
                    primary_hwnd: hwnd,
                },
            ));
        }
    }

    prev_order.retain(|k| by_key.iter().any(|(bk, _)| bk == k));
    for (k, _) in &by_key {
        if !prev_order.contains(k) {
            prev_order.push(k.clone());
        }
    }

    let mut ordered = Vec::with_capacity(by_key.len());
    for k in prev_order.iter() {
        if let Some(pos) = by_key.iter().position(|(bk, _)| bk == k) {
            ordered.push(by_key.remove(pos).1);
        }
    }
    ordered
}

pub struct TaskbarGuard {
    hidden: bool,
}

impl Default for TaskbarGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl TaskbarGuard {
    pub fn new() -> Self {
        Self { hidden: false }
    }

    pub fn sync(&mut self, want_hidden: bool) {
        if want_hidden != self.hidden {
            set_windows_taskbar_hidden(want_hidden);
            self.hidden = want_hidden;
        }
    }

    pub fn reapply_if_hidden(&self) {
        if self.hidden {
            set_windows_taskbar_hidden(true);
        }
    }

    pub fn restore(&mut self) {
        set_windows_taskbar_hidden(false);
        self.hidden = false;
    }
}

impl Drop for TaskbarGuard {
    fn drop(&mut self) {
        if self.hidden {
            restore_windows_taskbar();
            self.hidden = false;
        }
    }
}

#[cfg(windows)]
pub fn set_windows_taskbar_hidden(hidden: bool) {
    use windows::core::PCWSTR;
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, ShowWindow, SW_HIDE, SW_SHOW};

    let cls: Vec<u16> = "Shell_TrayWnd\0".encode_utf16().collect();
    unsafe {
        if let Ok(hwnd) = FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR::null()) {
            if !hwnd.0.is_null() {
                let _ = ShowWindow(hwnd, if hidden { SW_HIDE } else { SW_SHOW });
            }
        }
    }
}

#[cfg(not(windows))]
pub fn set_windows_taskbar_hidden(_hidden: bool) {}

pub fn restore_windows_taskbar() {
    set_windows_taskbar_hidden(false);
}

#[cfg(windows)]
pub fn launch_app(exe_path: &str) {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOW;

    let op: Vec<u16> = "open\0".encode_utf16().collect();
    let target: Vec<u16> = exe_path.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = ShellExecuteW(
            HWND::default(),
            PCWSTR(op.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOW,
        );
    }
}

#[cfg(not(windows))]
pub fn launch_app(_exe_path: &str) {}

#[cfg(windows)]
pub fn activate_or_minimize_app(hwnds: &[isize], is_foreground: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        IsIconic, IsWindow, SetForegroundWindow, ShowWindow, SW_MINIMIZE, SW_RESTORE,
    };

    let Some(&first) = hwnds.first() else {
        return;
    };
    let hwnd = HWND(first as *mut _);
    unsafe {
        if !IsWindow(hwnd).as_bool() {
            return;
        }
        if is_foreground && hwnds.len() == 1 {
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
            return;
        }
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

#[cfg(not(windows))]
pub fn activate_or_minimize_app(_hwnds: &[isize], _is_foreground: bool) {}

#[cfg(windows)]
pub fn close_app_windows(hwnds: &[isize]) {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};

    unsafe {
        for &raw in hwnds {
            let _ = PostMessageW(HWND(raw as *mut _), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

#[cfg(not(windows))]
pub fn close_app_windows(_hwnds: &[isize]) {}

pub struct DockService {
    _cmd_tx: Sender<()>,
}

impl DockService {
    pub fn spawn(app_tx: Sender<AppEvent>) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        thread::spawn(move || {
            let mut prev_order: Vec<String> = Vec::new();
            let mut last_sig = String::new();
            loop {
                let (raw, fg_exe) = scan_running_windows();
                let apps = merge_running_apps(&mut prev_order, raw);
                let mut sig = fg_exe.clone().unwrap_or_default();
                for a in &apps {
                    sig.push('|');
                    sig.push_str(&exe_key(&a.exe_path));
                    sig.push(':');
                    sig.push_str(&a.hwnds.len().to_string());
                }
                if sig != last_sig {
                    last_sig = sig;
                    if app_tx
                        .send(AppEvent::DockAppsUpdated {
                            apps,
                            foreground_exe: fg_exe,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
                match cmd_rx.recv_timeout(Duration::from_millis(600)) {
                    Err(RecvTimeoutError::Disconnected) => break,
                    _ => {}
                }
            }
        });
        Self { _cmd_tx: cmd_tx }
    }
}

#[cfg(windows)]
fn scan_running_windows() -> (Vec<(String, isize)>, Option<String>) {
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetForegroundWindow, GetWindow, GetWindowLongW,
        GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible, GWL_EXSTYLE, GW_OWNER,
        WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    };

    struct Ctx {
        self_pid: u32,
        out: Vec<(String, isize)>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut Ctx);
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let is_app_win = (ex_style & WS_EX_APPWINDOW.0) != 0;
        if (ex_style & WS_EX_TOOLWINDOW.0) != 0 && !is_app_win {
            return BOOL(1);
        }
        if !is_app_win && !GetWindow(hwnd, GW_OWNER).map(|h| h.0.is_null()).unwrap_or(true) {
            return BOOL(1);
        }
        if GetWindowTextLengthW(hwnd) <= 0 {
            return BOOL(1);
        }
        let mut cloaked: u32 = 0;
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut _ as *mut _,
            std::mem::size_of::<u32>() as u32,
        )
        .is_ok()
            && cloaked != 0
        {
            return BOOL(1);
        }

        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == ctx.self_pid {
            return BOOL(1);
        }
        let mut cls_buf = [0u16; 64];
        let clen = GetClassNameW(hwnd, &mut cls_buf);
        if clen > 0 {
            let cls = String::from_utf16_lossy(&cls_buf[..clen as usize]);
            if matches!(
                cls.as_str(),
                "Progman"
                    | "WorkerW"
                    | "Shell_TrayWnd"
                    | "Shell_SecondaryTrayWnd"
                    | "LilyLandIsland"
                    | "LilyLandDashboard"
                    | "LilyLandDock"
                    | "Windows.UI.Core.CoreWindow"
            ) {
                return BOOL(1);
            }
        }
        if let Some(exe) = crate::services::process_exe_full_path(pid) {
            ctx.out.push((exe, hwnd.0 as isize));
        }
        BOOL(1)
    }

    let mut ctx = Ctx {
        self_pid: unsafe { GetCurrentProcessId() },
        out: Vec::new(),
    };
    let fg_exe = unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut _ as isize));
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            None
        } else {
            let mut pid = 0u32;
            GetWindowThreadProcessId(fg, Some(&mut pid));
            if pid == 0 || pid == ctx.self_pid {
                None
            } else {
                crate::services::process_exe_full_path(pid).map(|p| exe_key(&p))
            }
        }
    };
    (ctx.out, fg_exe)
}

#[cfg(not(windows))]
fn scan_running_windows() -> (Vec<(String, isize)>, Option<String>) {
    (Vec::new(), None)
}

#[cfg(windows)]
pub fn extract_app_icon(exe_path: &str, sample_hwnd: Option<isize>) -> Option<DockIconBgra> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };
    use windows::Win32::UI::Shell::ExtractIconExW;
    use windows::Win32::UI::WindowsAndMessaging::{
        DestroyIcon, GetClassLongPtrW, GetIconInfo, SendMessageTimeoutW, GCLP_HICON, HICON,
        ICONINFO, ICON_BIG, SMTO_ABORTIFHUNG, WM_GETICON,
    };

    unsafe {
        let mut owned_icon: Option<HICON> = None;
        let mut icon = HICON::default();

        if let Some(raw) = sample_hwnd {
            let hwnd = HWND(raw as *mut _);
            let mut res: usize = 0;
            let _ = SendMessageTimeoutW(
                hwnd,
                WM_GETICON,
                WPARAM(ICON_BIG as usize),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                100,
                Some(&mut res),
            );
            if res != 0 {
                icon = HICON(res as *mut _);
            } else {
                let cls_icon = GetClassLongPtrW(hwnd, GCLP_HICON);
                if cls_icon != 0 {
                    icon = HICON(cls_icon as *mut _);
                }
            }
        }

        if icon.0.is_null() {
            let wide: Vec<u16> = exe_path.encode_utf16().chain(std::iter::once(0)).collect();
            let mut large = HICON::default();
            let count = ExtractIconExW(PCWSTR(wide.as_ptr()), 0, Some(&mut large), None, 1);
            if count > 0 && !large.0.is_null() {
                icon = large;
                owned_icon = Some(large);
            }
        }

        if icon.0.is_null() {
            return None;
        }

        let out = (|| -> Option<DockIconBgra> {
            let mut info = ICONINFO::default();
            GetIconInfo(icon, &mut info).ok()?;
            let res = (|| -> Option<DockIconBgra> {
                if info.hbmColor.0.is_null() {
                    return None;
                }
                let mut bm = BITMAP::default();
                if GetObjectW(
                    info.hbmColor,
                    std::mem::size_of::<BITMAP>() as i32,
                    Some(&mut bm as *mut _ as *mut _),
                ) == 0
                {
                    return None;
                }
                let w = bm.bmWidth.max(0) as u32;
                let h = bm.bmHeight.max(0) as u32;
                if w == 0 || h == 0 || w > 256 || h > 256 {
                    return None;
                }

                let mut bi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: w as i32,
                        biHeight: -(h as i32), // top-down DIB
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let byte_len = (w * h * 4) as usize;
                let mut bgra = vec![0u8; byte_len];
                let hdc = GetDC(HWND::default());
                let lines = GetDIBits(
                    hdc,
                    info.hbmColor,
                    0,
                    h,
                    Some(bgra.as_mut_ptr() as *mut _),
                    &mut bi,
                    DIB_RGB_COLORS,
                );
                if lines == 0 {
                    let _ = ReleaseDC(HWND::default(), hdc);
                    return None;
                }

                // Legacy 24-bit icons have all alpha bytes zero; derive alpha from hbmMask.
                let has_alpha = bgra.chunks_exact(4).any(|px| px[3] != 0);
                if !has_alpha && !info.hbmMask.0.is_null() {
                    let mut mask_bgra = vec![0u8; byte_len];
                    let mlines = GetDIBits(
                        hdc,
                        info.hbmMask,
                        0,
                        h,
                        Some(mask_bgra.as_mut_ptr() as *mut _),
                        &mut bi,
                        DIB_RGB_COLORS,
                    );
                    if mlines != 0 {
                        for (px, mpx) in bgra.chunks_exact_mut(4).zip(mask_bgra.chunks_exact(4)) {
                            px[3] = if mpx[0] > 127 { 0 } else { 255 };
                        }
                    } else {
                        for px in bgra.chunks_exact_mut(4) {
                            px[3] = 255;
                        }
                    }
                }
                let _ = ReleaseDC(HWND::default(), hdc);

                // Premultiply RGB by alpha for DXGI/Direct2D PBGRA.
                for px in bgra.chunks_exact_mut(4) {
                    let a = px[3] as u32;
                    px[0] = ((px[0] as u32 * a + 127) / 255) as u8;
                    px[1] = ((px[1] as u32 * a + 127) / 255) as u8;
                    px[2] = ((px[2] as u32 * a + 127) / 255) as u8;
                }

                Some(DockIconBgra {
                    width: w,
                    height: h,
                    bgra,
                })
            })();
            if !info.hbmColor.0.is_null() {
                let _ = DeleteObject(info.hbmColor);
            }
            if !info.hbmMask.0.is_null() {
                let _ = DeleteObject(info.hbmMask);
            }
            res
        })();

        if let Some(owned) = owned_icon {
            let _ = DestroyIcon(owned);
        }
        out
    }
}

#[cfg(not(windows))]
pub fn extract_app_icon(_exe_path: &str, _sample_hwnd: Option<isize>) -> Option<DockIconBgra> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_label_formats_exe_names_cleanly() {
        assert_eq!(app_label_from_path("C:\\Windows\\explorer.exe"), "File Explorer");
        assert_eq!(app_label_from_path("C:\\Apps\\Code.EXE"), "VS Code");
        assert_eq!(app_label_from_path("C:\\Apps\\myTool.exe"), "MyTool");
    }

    #[test]
    fn merge_running_apps_preserves_stable_order() {
        let mut order = Vec::new();
        let first = merge_running_apps(
            &mut order,
            vec![
                ("C:\\Apps\\a.exe".to_string(), 1),
                ("C:\\Apps\\b.exe".to_string(), 2),
                ("C:\\APPS\\A.EXE".to_string(), 3),
            ],
        );
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].hwnds, vec![1, 3]);
        assert_eq!(first[1].hwnds, vec![2]);

        let second = merge_running_apps(
            &mut order,
            vec![
                ("C:\\Apps\\b.exe".to_string(), 2),
                ("C:\\Apps\\c.exe".to_string(), 4),
                ("C:\\Apps\\a.exe".to_string(), 1),
            ],
        );
        assert_eq!(
            second.iter().map(|a| a.exe_path.as_str()).collect::<Vec<_>>(),
            vec!["C:\\Apps\\a.exe", "C:\\Apps\\b.exe", "C:\\Apps\\c.exe"]
        );
    }
}
