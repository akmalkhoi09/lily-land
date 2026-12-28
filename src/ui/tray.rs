use super::wide;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    PostMessageW, SetForegroundWindow, TrackPopupMenu, HICON, ICONINFO, MF_SEPARATOR, MF_STRING,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_NULL,
};

pub const WM_TRAYICON: u32 = WM_APP + 10;
pub const CMD_TOGGLE_EXPAND: usize = 1001;
pub const CMD_OPEN_SETTINGS: usize = 1002;
pub const CMD_RELOAD_CONFIG: usize = 1003;
pub const CMD_RESTORE_TASKBAR: usize = 1005;
pub const CMD_QUIT: usize = 1004;

pub struct TrayIcon {
    hwnd: HWND,
    icon: HICON,
}

impl TrayIcon {
    pub fn new(hwnd: HWND) -> Self {
        let icon = create_simple_tray_icon();
        let tray = Self { hwnd, icon };
        tray.re_add();
        tray
    }

    pub fn re_add(&self) {
        let mut nid = NOTIFYICONDATAW::default();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = self.hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        nid.uCallbackMessage = WM_TRAYICON;
        nid.hIcon = self.icon;
        let tip = "Lily-Land (Dynamic Island)";
        for (i, ch) in tip.encode_utf16().enumerate().take(nid.szTip.len() - 1) {
            nid.szTip[i] = ch;
        }
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        }
    }

    pub fn show_context_menu(hwnd: HWND) -> Option<usize> {
        unsafe {
            let menu = CreatePopupMenu().ok()?;
            let expand = wide("Perluas Island (Win+Alt+I)");
            let settings = wide("Buka Dashboard...");
            let reload = wide("Reload Konfigurasi");
            let restore_tb = wide("Kembalikan Taskbar Windows");
            let quit = wide("Keluar");

            let _ = AppendMenuW(menu, MF_STRING, CMD_TOGGLE_EXPAND, PCWSTR(expand.as_ptr()));
            let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN_SETTINGS, PCWSTR(settings.as_ptr()));
            let _ = AppendMenuW(menu, MF_STRING, CMD_RELOAD_CONFIG, PCWSTR(reload.as_ptr()));
            let _ = AppendMenuW(menu, MF_STRING, CMD_RESTORE_TASKBAR, PCWSTR(restore_tb.as_ptr()));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT, PCWSTR(quit.as_ptr()));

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
            if cmd.0 > 0 {
                Some(cmd.0 as usize)
            } else {
                None
            }
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        let mut nid = NOTIFYICONDATAW::default();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = self.hwnd;
        nid.uID = 1;
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            if !self.icon.0.is_null() {
                let _ = DestroyIcon(self.icon);
            }
        }
    }
}

pub fn load_app_icon(size_px: i32) -> HICON {
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{LoadImageW, IMAGE_ICON, LR_DEFAULTCOLOR};

    let sz = size_px.max(16);
    unsafe {
        if let Ok(hmod) = GetModuleHandleW(None) {
            // Load without LR_SHARED so callers calling DestroyIcon own the handle safely.
            if let Ok(handle) = LoadImageW(
                hmod,
                PCWSTR(1 as *const u16),
                IMAGE_ICON,
                sz,
                sz,
                LR_DEFAULTCOLOR,
            ) {
                if !handle.0.is_null() {
                    return HICON(handle.0);
                }
            }
        }
    }
    create_fallback_icon()
}

pub fn create_simple_tray_icon() -> HICON {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSMICON};
    let sz = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
    load_app_icon(sz)
}

fn create_fallback_icon() -> HICON {
    use windows::Win32::Graphics::Gdi::{
        CreateBitmap, DeleteObject,
    };
    const W: i32 = 16;
    const H: i32 = 16;
    let mut pixels = vec![0u32; (W * H) as usize];
    for y in 0..H {
        for x in 0..W {
            let dx = x as f32 - 7.5;
            let dy = y as f32 - 7.5;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist <= 7.0 {
                if dist <= 3.0 {
                    // Emerald center (#34D399)
                    pixels[(y * W + x) as usize] = 0xFF34D399;
                } else {
                    // Obsidian disc (#0A0A0C)
                    pixels[(y * W + x) as usize] = 0xFF0A0A0C;
                }
            }
        }
    }
    let mask = vec![0u8; ((W / 8) * H) as usize];
    unsafe {
        let color_bmp = CreateBitmap(W, H, 1, 32, Some(pixels.as_ptr() as *const _));
        let mask_bmp = CreateBitmap(W, H, 1, 1, Some(mask.as_ptr() as *const _));
        let info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bmp,
            hbmColor: color_bmp,
        };
        let icon = CreateIconIndirect(&info).unwrap_or_default();
        let _ = DeleteObject(color_bmp);
        let _ = DeleteObject(mask_bmp);
        icon
    }
}
