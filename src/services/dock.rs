use crate::events::AppEvent;
use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppWindow {
    pub hwnd: isize,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningApp {
    pub exe_path: String,
    pub label: String,
    pub windows: Vec<AppWindow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockIconBgra {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

pub fn app_label_from_path(exe_path: &str) -> String {
    let base = exe_path.rsplit(['\\', '/']).next().unwrap_or(exe_path).trim();
    let stem = if base.as_bytes().len() >= 4 && base.as_bytes()[base.len() - 4..].eq_ignore_ascii_case(b".exe") {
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
        "lily-land" => "Lily-Land".to_string(),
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
    raw_windows: Vec<(String, isize, String)>,
) -> Vec<RunningApp> {
    let mut by_key: Vec<(String, RunningApp)> = Vec::new();
    for (exe_path, hwnd, raw_title) in raw_windows {
        let key = exe_key(&exe_path);
        let fallback_label = app_label_from_path(&exe_path);
        let trimmed = raw_title.trim();
        let title = if trimmed.is_empty() {
            fallback_label.clone()
        } else {
            trimmed.to_string()
        };
        if let Some((_, app)) = by_key.iter_mut().find(|(k, _)| *k == key) {
            if !app.windows.iter().any(|w| w.hwnd == hwnd) {
                app.windows.push(AppWindow { hwnd, title });
            }
        } else {
            by_key.push((
                key,
                RunningApp {
                    exe_path,
                    label: fallback_label,
                    windows: vec![AppWindow { hwnd, title }],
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

/// Compute the primary-monitor work area excluding the Windows taskbar rect.
pub fn compute_restored_work_area(
    screen_w: i32,
    screen_h: i32,
    tb_rect: [i32; 4],
) -> [i32; 4] {
    let [l, t, r, b] = tb_rect;
    let tb_w = (r - l).max(0);
    let tb_h = (b - t).max(0);
    if tb_w == 0 || tb_h == 0 || screen_w <= 0 || screen_h <= 0 {
        return [0, 0, screen_w, screen_h];
    }
    if tb_w >= tb_h {
        // Horizontal taskbar: bottom or top.
        if t > screen_h / 2 && t < screen_h {
            [0, 0, screen_w, t]
        } else if t <= 0 && b > 0 && b < screen_h / 2 {
            [0, b, screen_w, screen_h]
        } else {
            [0, 0, screen_w, screen_h]
        }
    } else {
        // Vertical taskbar: left or right.
        if l <= 0 && r > 0 && r < screen_w / 2 {
            [r, 0, screen_w, screen_h]
        } else if l > screen_w / 2 && l < screen_w {
            [0, 0, l, screen_h]
        } else {
            [0, 0, screen_w, screen_h]
        }
    }
}

pub fn parse_watchdog_args<I: IntoIterator<Item = String>>(
    args: I,
) -> Option<(u32, Option<[i32; 4]>)> {
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        if arg == "--watchdog" {
            let pid = it.next()?.parse::<u32>().ok()?;
            let l = it.next().and_then(|s| s.parse::<i32>().ok());
            let t = it.next().and_then(|s| s.parse::<i32>().ok());
            let r = it.next().and_then(|s| s.parse::<i32>().ok());
            let b = it.next().and_then(|s| s.parse::<i32>().ok());
            let wa = match (l, t, r, b) {
                (Some(l), Some(t), Some(r), Some(b)) => Some([l, t, r, b]),
                _ => None,
            };
            return Some((pid, wa));
        }
    }
    None
}

#[cfg(windows)]
pub fn run_taskbar_watchdog(parent_pid: u32, saved_work_area: Option<[i32; 4]>) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE,
    };

    unsafe {
        if let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, parent_pid) {
            if !handle.is_invalid() && !handle.0.is_null() {
                let _ = WaitForSingleObject(handle, INFINITE);
                let _ = CloseHandle(handle);
            }
        }
    }
    set_windows_taskbar_hidden(false);
    if let Some(wa) = saved_work_area {
        apply_work_area(wa, true);
    } else {
        restore_work_area_from_taskbar();
    }
}

#[cfg(not(windows))]
pub fn run_taskbar_watchdog(_parent_pid: u32, _saved_work_area: Option<[i32; 4]>) {}

pub struct TaskbarGuard {
    hidden: bool,
    saved_work_area: Option<[i32; 4]>,
    watchdog: Option<std::process::Child>,
}

impl Default for TaskbarGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl TaskbarGuard {
    pub fn new() -> Self {
        Self {
            hidden: false,
            saved_work_area: None,
            watchdog: None,
        }
    }

    fn stop_watchdog(&mut self) {
        if let Some(mut child) = self.watchdog.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn start_watchdog(&mut self) {
        self.stop_watchdog();
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let mut cmd = std::process::Command::new(exe);
        cmd.arg("--watchdog").arg(std::process::id().to_string());
        if let Some(wa) = self.saved_work_area {
            cmd.arg(wa[0].to_string())
                .arg(wa[1].to_string())
                .arg(wa[2].to_string())
                .arg(wa[3].to_string());
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        self.watchdog = cmd.spawn().ok();
    }

    pub fn sync(&mut self, want_hidden: bool) {
        if want_hidden != self.hidden {
            if want_hidden {
                self.saved_work_area = capture_restore_work_area();
                set_windows_taskbar_hidden(true);
                expand_work_area_full_screen();
                self.start_watchdog();
            } else {
                set_windows_taskbar_hidden(false);
                if let Some(wa) = self.saved_work_area.take() {
                    apply_work_area(wa, true);
                } else {
                    restore_work_area_from_taskbar();
                }
                self.stop_watchdog();
            }
            self.hidden = want_hidden;
        }
    }

    pub fn reapply_if_hidden(&mut self) {
        if self.hidden {
            set_windows_taskbar_hidden(true);
            expand_work_area_full_screen();
            let watchdog_dead = match self.watchdog.as_mut() {
                None => true,
                Some(child) => child.try_wait().ok().flatten().is_some(),
            };
            if watchdog_dead {
                self.start_watchdog();
            }
        }
    }

    pub fn restore(&mut self) {
        set_windows_taskbar_hidden(false);
        if let Some(wa) = self.saved_work_area.take() {
            apply_work_area(wa, true);
        } else {
            restore_work_area_from_taskbar();
        }
        self.stop_watchdog();
        self.hidden = false;
    }
}

impl Drop for TaskbarGuard {
    fn drop(&mut self) {
        if self.hidden {
            set_windows_taskbar_hidden(false);
            if let Some(wa) = self.saved_work_area.take() {
                apply_work_area(wa, true);
            } else {
                restore_work_area_from_taskbar();
            }
            self.hidden = false;
        }
        self.stop_watchdog();
    }
}

#[cfg(windows)]
fn get_primary_work_area() -> Option<[i32; 4]> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };

    let mut rc = RECT::default();
    unsafe {
        if SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut rc as *mut _ as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
        {
            Some([rc.left, rc.top, rc.right, rc.bottom])
        } else {
            None
        }
    }
}

#[cfg(windows)]
fn apply_work_area(wa: [i32; 4], broadcast: bool) {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPIF_SENDCHANGE, SPI_SETWORKAREA,
        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };

    let mut rc = RECT {
        left: wa[0],
        top: wa[1],
        right: wa[2],
        bottom: wa[3],
    };
    let flags = if broadcast {
        SPIF_SENDCHANGE
    } else {
        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)
    };
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_SETWORKAREA,
            0,
            Some(&mut rc as *mut _ as *mut _),
            flags,
        );
    }
}

#[cfg(not(windows))]
fn apply_work_area(_wa: [i32; 4], _broadcast: bool) {}

#[cfg(windows)]
fn get_taskbar_rect() -> Option<[i32; 4]> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowRect};

    let cls: Vec<u16> = "Shell_TrayWnd\0".encode_utf16().collect();
    unsafe {
        let hwnd = FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR::null()).ok()?;
        if hwnd.0.is_null() {
            return None;
        }
        let mut rc = RECT::default();
        GetWindowRect(hwnd, &mut rc).ok()?;
        Some([rc.left, rc.top, rc.right, rc.bottom])
    }
}

#[cfg(windows)]
fn capture_restore_work_area() -> Option<[i32; 4]> {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    let orig = get_primary_work_area()?;
    if orig[3] >= sh && orig[1] <= 0 && orig[0] <= 0 && orig[2] >= sw {
        // Previous hard kill may have left work area expanded; derive from taskbar rect.
        if let Some(tb) = get_taskbar_rect() {
            return Some(compute_restored_work_area(sw, sh, tb));
        }
    }
    Some(orig)
}

#[cfg(not(windows))]
fn capture_restore_work_area() -> Option<[i32; 4]> {
    None
}

#[cfg(windows)]
fn expand_work_area_full_screen() {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    if sw > 0 && sh > 0 {
        // Skip SPIF_SENDCHANGE on expand so Windows 11 Explorer does not immediately reclaim taskbar height.
        apply_work_area([0, 0, sw, sh], false);
    }
}

#[cfg(not(windows))]
fn expand_work_area_full_screen() {}

#[cfg(windows)]
fn restore_work_area_from_taskbar() {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    let Some(cur) = get_primary_work_area() else {
        return;
    };
    if cur[3] >= sh && cur[1] <= 0 && cur[0] <= 0 && cur[2] >= sw {
        if let Some(tb) = get_taskbar_rect() {
            let target = compute_restored_work_area(sw, sh, tb);
            if target != cur {
                apply_work_area(target, true);
            }
        }
    }
}

#[cfg(not(windows))]
fn restore_work_area_from_taskbar() {}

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
    restore_work_area_from_taskbar();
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
pub fn focus_window(hwnd_raw: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        IsIconic, IsWindow, SetForegroundWindow, ShowWindow, SW_RESTORE,
    };

    let hwnd = HWND(hwnd_raw as *mut _);
    unsafe {
        if !IsWindow(hwnd).as_bool() {
            return;
        }
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

#[cfg(not(windows))]
pub fn focus_window(_hwnd_raw: isize) {}

#[cfg(windows)]
pub fn activate_or_minimize_app(hwnd_raw: isize, is_foreground: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{IsWindow, ShowWindow, SW_MINIMIZE};

    let hwnd = HWND(hwnd_raw as *mut _);
    unsafe {
        if !IsWindow(hwnd).as_bool() {
            return;
        }
        if is_foreground {
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
            return;
        }
    }
    focus_window(hwnd_raw);
}

#[cfg(not(windows))]
pub fn activate_or_minimize_app(_hwnd_raw: isize, _is_foreground: bool) {}

#[cfg(windows)]
pub fn close_app_windows(windows: &[AppWindow]) {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};

    unsafe {
        for w in windows {
            let _ = PostMessageW(HWND(w.hwnd as *mut _), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

#[cfg(not(windows))]
pub fn close_app_windows(_windows: &[AppWindow]) {}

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
                let (raw, fg_exe, fg_hwnd) = scan_running_windows();
                let apps = merge_running_apps(&mut prev_order, raw);
                let mut sig = format!(
                    "{}#{}",
                    fg_exe.as_deref().unwrap_or(""),
                    fg_hwnd.unwrap_or(0)
                );
                for a in &apps {
                    sig.push('|');
                    sig.push_str(&exe_key(&a.exe_path));
                    for w in &a.windows {
                        sig.push(':');
                        sig.push_str(&w.hwnd.to_string());
                        sig.push('=');
                        sig.push_str(&w.title);
                    }
                }
                if sig != last_sig {
                    last_sig = sig;
                    if app_tx
                        .send(AppEvent::DockAppsUpdated {
                            apps,
                            foreground_exe: fg_exe,
                            foreground_hwnd: fg_hwnd,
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

fn allow_window_class(cls: &str, is_self_pid: bool) -> bool {
    if is_self_pid {
        return cls == "LilyLandDashboard";
    }
    !matches!(
        cls,
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "LilyLandIsland"
            | "LilyLandDock"
            | "ControlCenterWindow"
            | "TopLevelWindowForOverflowXamlIsland"
            | "Windows.UI.Core.CoreWindow"
    )
}

#[cfg(windows)]
fn scan_running_windows() -> (Vec<(String, isize, String)>, Option<String>, Option<isize>) {
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetForegroundWindow, GetWindow, GetWindowLongW,
        GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
        GWL_EXSTYLE, GW_OWNER, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    };

    struct Ctx {
        self_pid: u32,
        out: Vec<(String, isize, String)>,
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
        if pid == 0 {
            return BOOL(1);
        }
        let mut cls_buf = [0u16; 64];
        let clen = GetClassNameW(hwnd, &mut cls_buf);
        let cls = if clen > 0 {
            String::from_utf16_lossy(&cls_buf[..clen as usize])
        } else {
            String::new()
        };
        if !allow_window_class(&cls, pid == ctx.self_pid) {
            return BOOL(1);
        }
        let mut title_buf = [0u16; 128];
        let tlen = GetWindowTextW(hwnd, &mut title_buf);
        let title = if tlen > 0 {
            String::from_utf16_lossy(&title_buf[..tlen as usize])
        } else {
            String::new()
        };
        if let Some(exe) = crate::services::process_exe_full_path(pid) {
            ctx.out.push((exe, hwnd.0 as isize, title));
        }
        BOOL(1)
    }

    let mut ctx = Ctx {
        self_pid: unsafe { GetCurrentProcessId() },
        out: Vec::new(),
    };
    let (fg_exe, fg_hwnd) = unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut _ as isize));
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            (None, None)
        } else {
            let mut pid = 0u32;
            GetWindowThreadProcessId(fg, Some(&mut pid));
            if pid == 0 {
                (None, None)
            } else if pid == ctx.self_pid {
                let mut cls_buf = [0u16; 64];
                let clen = GetClassNameW(fg, &mut cls_buf);
                let cls = if clen > 0 {
                    String::from_utf16_lossy(&cls_buf[..clen as usize])
                } else {
                    String::new()
                };
                if cls == "LilyLandDashboard" {
                    (
                        crate::services::process_exe_full_path(pid).map(|p| exe_key(&p)),
                        Some(fg.0 as isize),
                    )
                } else {
                    (None, None)
                }
            } else {
                (
                    crate::services::process_exe_full_path(pid).map(|p| exe_key(&p)),
                    Some(fg.0 as isize),
                )
            }
        }
    };
    (ctx.out, fg_exe, fg_hwnd)
}

#[cfg(not(windows))]
fn scan_running_windows() -> (Vec<(String, isize, String)>, Option<String>, Option<isize>) {
    (Vec::new(), None, None)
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
        assert_eq!(app_label_from_path("日本語"), "日本語");
        assert_eq!(app_label_from_path("éaé"), "Éaé");
        assert_eq!(app_label_from_path("C:\\Apps\\café.exe"), "Café");
        assert_eq!(app_label_from_path("C:\\Program Files\\Lily-Land\\lily-land.exe"), "Lily-Land");
    }

    #[test]
    fn allow_window_class_permits_dashboard_only_for_self_pid() {
        assert!(allow_window_class("LilyLandDashboard", true));
        assert!(!allow_window_class("LilyLandIsland", true));
        assert!(!allow_window_class("LilyLandDock", true));
        assert!(!allow_window_class("", true));
        assert!(allow_window_class("Chrome_WidgetWin_1", false));
        assert!(!allow_window_class("Shell_TrayWnd", false));
    }

    #[test]
    fn merge_running_apps_preserves_stable_order_and_titles() {
        let mut order = Vec::new();
        let first = merge_running_apps(
            &mut order,
            vec![
                ("C:\\Apps\\a.exe".to_string(), 1, "  One  ".to_string()),
                ("C:\\Apps\\b.exe".to_string(), 2, "".to_string()),
                ("C:\\APPS\\A.EXE".to_string(), 3, "Two".to_string()),
                ("C:\\Apps\\a.exe".to_string(), 1, "Dup".to_string()),
            ],
        );
        assert_eq!(first.len(), 2);
        assert_eq!(
            first[0].windows,
            vec![
                AppWindow {
                    hwnd: 1,
                    title: "One".to_string()
                },
                AppWindow {
                    hwnd: 3,
                    title: "Two".to_string()
                },
            ]
        );
        assert_eq!(first[1].windows[0].title, "B");

        let second = merge_running_apps(
            &mut order,
            vec![
                ("C:\\Apps\\b.exe".to_string(), 2, "B2".to_string()),
                ("C:\\Apps\\c.exe".to_string(), 4, "C".to_string()),
                ("C:\\Apps\\a.exe".to_string(), 1, "One".to_string()),
            ],
        );
        assert_eq!(
            second.iter().map(|a| a.exe_path.as_str()).collect::<Vec<_>>(),
            vec!["C:\\Apps\\a.exe", "C:\\Apps\\b.exe", "C:\\Apps\\c.exe"]
        );
    }

    #[test]
    fn compute_restored_work_area_handles_all_taskbar_edges() {
        assert_eq!(
            compute_restored_work_area(1920, 1080, [0, 1032, 1920, 1080]),
            [0, 0, 1920, 1032]
        );
        assert_eq!(
            compute_restored_work_area(1920, 1080, [0, 0, 1920, 48]),
            [0, 48, 1920, 1080]
        );
        assert_eq!(
            compute_restored_work_area(1920, 1080, [0, 0, 64, 1080]),
            [64, 0, 1920, 1080]
        );
        assert_eq!(
            compute_restored_work_area(1920, 1080, [1856, 0, 1920, 1080]),
            [0, 0, 1856, 1080]
        );
    }

    #[test]
    fn parse_watchdog_args_handles_pid_and_optional_work_area() {
        assert_eq!(
            parse_watchdog_args(
                ["lily-land.exe", "--watchdog", "4321", "0", "0", "1920", "1032"]
                    .into_iter()
                    .map(String::from)
            ),
            Some((4321, Some([0, 0, 1920, 1032])))
        );
        assert_eq!(
            parse_watchdog_args(["lily-land.exe", "--watchdog", "99"].into_iter().map(String::from)),
            Some((99, None))
        );
        assert_eq!(
            parse_watchdog_args(["lily-land.exe", "--minimized"].into_iter().map(String::from)),
            None
        );
        assert_eq!(
            parse_watchdog_args(["lily-land.exe", "--watchdog", "bad"].into_iter().map(String::from)),
            None
        );
    }
}
