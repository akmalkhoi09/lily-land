use crate::config::{config_path, sync_windows_autostart, AppConfig};
use crate::events::AppEvent;
use crate::services::notifications::NotificationAccessState;
use crate::services::prayer::myquran::{self, CityOption};
use std::cell::RefCell;
use std::sync::mpsc::Sender;
use std::thread;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateFontW, DeleteObject, HFONT, CLEARTYPE_QUALITY, DEFAULT_CHARSET, FF_DONTCARE, FW_NORMAL, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, DEFAULT_PITCH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{BST_CHECKED, BST_UNCHECKED};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetWindowTextLengthW, GetWindowTextW, IsDialogMessageW,
    MessageBoxW, RegisterClassW, SendMessageW, SetWindowTextW, ShowWindow, BM_GETCHECK,
    BM_SETCHECK, BN_CLICKED, CS_HREDRAW, CS_VREDRAW, ES_AUTOHSCROLL,
    ES_NUMBER, LBS_NOTIFY, LB_ADDSTRING, LB_GETCURSEL, LB_RESETCONTENT, LB_SETCURSEL,
    MB_ICONERROR, MB_ICONINFORMATION, MB_OK, SW_SHOW, WM_APP, WM_CLOSE, WM_COMMAND, WM_DESTROY,
    WM_SETFONT, WNDCLASSW, WS_BORDER, WS_CAPTION, WS_CHILD, WS_EX_DLGMODALFRAME, WS_SYSMENU,
    WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

const WM_CITY_RESULTS: u32 = WM_APP + 50;
const ID_CITY_QUERY: usize = 201;
const ID_CITY_SEARCH: usize = 202;
const ID_CITY_LIST: usize = 203;
const ID_COUNTDOWN: usize = 204;
const ID_CHIME: usize = 205;
const ID_PRAYER_FS: usize = 206;
const ID_MEDIA_ENABLED: usize = 207;
const ID_LYRICS_ENABLED: usize = 208;
const ID_MEDIA_IGNORE: usize = 209;
const ID_NOTIF_ENABLED: usize = 210;
const ID_NOTIF_PRIVACY: usize = 211;
const ID_NOTIF_IGNORE: usize = 212;
const ID_OPEN_PACKAGING: usize = 213;
const ID_AUTOSTART: usize = 214;
const ID_SAVE: usize = 215;
const ID_CLOSE: usize = 216;
const ID_CITY_SELECTED: usize = 217;

struct SettingsState {
    hwnd: HWND,
    font: HFONT,
    config: AppConfig,
    app_tx: Sender<AppEvent>,
    cities: Vec<CityOption>,
    h_city_query: HWND,
    h_city_selected: HWND,
    h_city_list: HWND,
    h_countdown: HWND,
    h_chime: HWND,
    h_prayer_fs: HWND,
    h_media_en: HWND,
    h_lyrics_en: HWND,
    h_media_ignore: HWND,
    h_notif_en: HWND,
    h_notif_privacy: HWND,
    h_notif_ignore: HWND,
    h_autostart: HWND,
}

thread_local! {
    static SETTINGS_STATE: RefCell<Option<SettingsState>> = const { RefCell::new(None) };
    static CLASS_REGISTERED: RefCell<bool> = const { RefCell::new(false) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn active_settings_hwnd() -> Option<HWND> {
    SETTINGS_STATE.with(|cell| cell.borrow().as_ref().map(|s| s.hwnd))
}

pub fn handle_settings_dialog_message(msg: &windows::Win32::UI::WindowsAndMessaging::MSG) -> bool {
    if let Some(hwnd) = active_settings_hwnd() {
        unsafe { IsDialogMessageW(hwnd, msg).as_bool() }
    } else {
        false
    }
}

pub fn open_settings_window(
    config: AppConfig,
    notif_access: &NotificationAccessState,
    app_tx: Sender<AppEvent>,
) {
    if let Some(existing) = active_settings_hwnd() {
        unsafe {
            let _ = ShowWindow(existing, SW_SHOW);
            let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(existing);
        }
        return;
    }

    let hinstance = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let class_name = wide("LilyLandSettings");

    CLASS_REGISTERED.with(|reg| {
        if !*reg.borrow() {
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(settings_wnd_proc),
                hInstance: hinstance.into(),
                lpszClassName: PCWSTR(class_name.as_ptr()),
                hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH(
                    (windows::Win32::Graphics::Gdi::COLOR_WINDOW.0 + 1) as *mut _,
                ),
                ..Default::default()
            };
            unsafe {
                let _ = RegisterClassW(&wc);
            }
            *reg.borrow_mut() = true;
        }
    });

    let title = wide("Pengaturan Lily-Land");
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_DLGMODALFRAME,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
            240,
            160,
            480,
            560,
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

    let font_name = wide("Segoe UI");
    let font = unsafe {
        CreateFontW(
            -13,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            PCWSTR(font_name.as_ptr()),
        )
    };

    let make = |class: &str, text: &str, style: u32, x: i32, y: i32, w: i32, h: i32, id: usize| {
        let c = wide(class);
        let t = wide(text);
        unsafe {
            let ctrl = CreateWindowExW(
                Default::default(),
                PCWSTR(c.as_ptr()),
                PCWSTR(t.as_ptr()),
                windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(style),
                x,
                y,
                w,
                h,
                hwnd,
                windows::Win32::UI::WindowsAndMessaging::HMENU(id as *mut _),
                hinstance,
                None,
            )
            .unwrap_or_default();
            SendMessageW(ctrl, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
            ctrl
        }
    };

    let base = WS_CHILD.0 | WS_VISIBLE.0;
    let tab = base | WS_TABSTOP.0;
    let mut y = 14;

    make("STATIC", "Jadwal Sholat (MyQuran API + fallback offline Kemenag)", base, 16, y, 430, 18, 0);
    y += 22;
    let h_city_selected = make(
        "STATIC",
        &format!("Kota aktif: {} (ID {})", config.prayer.city_name, config.prayer.city_id),
        base,
        16,
        y,
        430,
        18,
        ID_CITY_SELECTED,
    );
    y += 22;
    let h_city_query = make("EDIT", "", tab | WS_BORDER.0 | ES_AUTOHSCROLL as u32, 16, y, 330, 24, ID_CITY_QUERY);
    make("BUTTON", "Cari Kota", tab, 354, y, 90, 24, ID_CITY_SEARCH);
    y += 30;
    let h_city_list = make("LISTBOX", "", tab | WS_BORDER.0 | WS_VSCROLL.0 | LBS_NOTIFY as u32, 16, y, 428, 72, ID_CITY_LIST);
    y += 78;
    make("STATIC", "Countdown sebelum sholat (menit):", base, 16, y + 3, 250, 18, 0);
    let h_countdown = make(
        "EDIT",
        &config.prayer.countdown_minutes.to_string(),
        tab | WS_BORDER.0 | ES_NUMBER as u32,
        280,
        y,
        64,
        22,
        ID_COUNTDOWN,
    );
    y += 28;
    let h_chime = make("BUTTON", "Bunyi notif lembut saat masuk waktu sholat", tab | 0x0003, 16, y, 420, 20, ID_CHIME);
    set_check(h_chime, config.prayer.chime_enabled);
    y += 24;
    let h_prayer_fs = make("BUTTON", "Tampilkan pengingat sholat walau fullscreen", tab | 0x0003, 16, y, 420, 20, ID_PRAYER_FS);
    set_check(h_prayer_fs, config.island.prayer_override_fullscreen);
    y += 32;

    make("STATIC", "Musik & Lirik (SMTC + LRCLIB)", base, 16, y, 420, 18, 0);
    y += 22;
    let h_media_en = make("BUTTON", "Aktifkan tampilan musik", tab | 0x0003, 16, y, 200, 20, ID_MEDIA_ENABLED);
    set_check(h_media_en, config.media.enabled);
    let h_lyrics_en = make("BUTTON", "Aktifkan lirik sinkron", tab | 0x0003, 224, y, 200, 20, ID_LYRICS_ENABLED);
    set_check(h_lyrics_en, config.media.lyrics_enabled);
    y += 24;
    make("STATIC", "Abaikan app media (pisahkan koma):", base, 16, y + 3, 220, 18, 0);
    let h_media_ignore = make(
        "EDIT",
        &config.media.ignored_apps.join(", "),
        tab | WS_BORDER.0 | ES_AUTOHSCROLL as u32,
        240,
        y,
        204,
        22,
        ID_MEDIA_IGNORE,
    );
    y += 32;

    make(
        "STATIC",
        &format!("Notifikasi Windows (Status: {})", notif_access.short_label()),
        base,
        16,
        y,
        300,
        18,
        0,
    );
    make("BUTTON", "Folder Paket", tab, 344, y - 2, 100, 22, ID_OPEN_PACKAGING);
    y += 24;
    let h_notif_en = make("BUTTON", "Tampilkan notifikasi", tab | 0x0003, 16, y, 180, 20, ID_NOTIF_ENABLED);
    set_check(h_notif_en, config.notifications.enabled);
    let h_notif_privacy = make("BUTTON", "Sembunyikan isi pesan", tab | 0x0003, 210, y, 220, 20, ID_NOTIF_PRIVACY);
    set_check(h_notif_privacy, config.notifications.privacy_hide_body);
    y += 24;
    make("STATIC", "Abaikan app notif (pisahkan koma):", base, 16, y + 3, 220, 18, 0);
    let h_notif_ignore = make(
        "EDIT",
        &config.notifications.ignored_apps.join(", "),
        tab | WS_BORDER.0 | ES_AUTOHSCROLL as u32,
        240,
        y,
        204,
        22,
        ID_NOTIF_IGNORE,
    );
    y += 34;

    let h_autostart = make("BUTTON", "Jalankan otomatis saat Windows mulai", tab | 0x0003, 16, y, 420, 20, ID_AUTOSTART);
    set_check(h_autostart, config.general.auto_start);
    y += 36;

    make("BUTTON", "Simpan & Terapkan", tab, 224, y, 134, 28, ID_SAVE);
    make("BUTTON", "Tutup", tab, 366, y, 78, 28, ID_CLOSE);

    SETTINGS_STATE.with(|cell| {
        *cell.borrow_mut() = Some(SettingsState {
            hwnd,
            font,
            config,
            app_tx,
            cities: Vec::new(),
            h_city_query,
            h_city_selected,
            h_city_list,
            h_countdown,
            h_chime,
            h_prayer_fs,
            h_media_en,
            h_lyrics_en,
            h_media_ignore,
            h_notif_en,
            h_notif_privacy,
            h_notif_ignore,
            h_autostart,
        });
    });
}

fn set_check(hwnd: HWND, checked: bool) {
    unsafe {
        SendMessageW(
            hwnd,
            BM_SETCHECK,
            WPARAM(if checked { BST_CHECKED.0 } else { BST_UNCHECKED.0 } as usize),
            LPARAM(0),
        );
    }
}

fn get_check(hwnd: HWND) -> bool {
    unsafe { SendMessageW(hwnd, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 == BST_CHECKED.0 as isize }
}

fn get_text(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 1];
        let copied = GetWindowTextW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..copied.max(0) as usize])
    }
}

fn parse_csv_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn msg_box(hwnd: HWND, title: &str, body: &str, error: bool) {
    let t = wide(title);
    let b = wide(body);
    unsafe {
        let _ = MessageBoxW(
            hwnd,
            PCWSTR(b.as_ptr()),
            PCWSTR(t.as_ptr()),
            MB_OK | if error { MB_ICONERROR } else { MB_ICONINFORMATION },
        );
    }
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let id = wparam.0 & 0xFFFF;
            let code = (wparam.0 >> 16) & 0xFFFF;
            if id == ID_CITY_SEARCH && code == BN_CLICKED as usize {
                let query = SETTINGS_STATE.with(|c| {
                    c.borrow()
                        .as_ref()
                        .map(|s| get_text(s.h_city_query))
                        .unwrap_or_default()
                });
                let hwnd_raw = hwnd.0 as isize;
                thread::spawn(move || {
                    let result = myquran::search_cities(&query);
                    let boxed = Box::new(result);
                    let ptr = Box::into_raw(boxed) as isize;
                    let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                        HWND(hwnd_raw as *mut _),
                        WM_CITY_RESULTS,
                        WPARAM(0),
                        LPARAM(ptr),
                    );
                });
                return LRESULT(0);
            }
            if id == ID_CITY_LIST && code == 1 {
                // LBN_SELCHANGE
                SETTINGS_STATE.with(|c| {
                    if let Some(s) = c.borrow_mut().as_mut() {
                        let idx = SendMessageW(s.h_city_list, LB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
                        if idx >= 0 {
                            if let Some(city) = s.cities.get(idx as usize).cloned() {
                                s.config.prayer.city_id = city.id.clone();
                                s.config.prayer.city_name = city.lokasi.clone();
                                let lbl = wide(&format!(
                                    "Kota aktif: {} (ID {})",
                                    city.lokasi, city.id
                                ));
                                let _ = SetWindowTextW(s.h_city_selected, PCWSTR(lbl.as_ptr()));
                            }
                        }
                    }
                });
                return LRESULT(0);
            }
            if id == ID_OPEN_PACKAGING && code == BN_CLICKED as usize {
                let mut dir = std::env::current_exe()
                    .ok()
                    .and_then(|p| p.parent().map(|d| d.to_path_buf()))
                    .unwrap_or_else(|| std::path::PathBuf::from("."));
                let cand = dir.join("..\\..\\packaging");
                if cand.exists() {
                    dir = cand;
                }
                let op = wide("open");
                let target = wide(&dir.to_string_lossy());
                let _ = ShellExecuteW(
                    hwnd,
                    PCWSTR(op.as_ptr()),
                    PCWSTR(target.as_ptr()),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    SW_SHOW,
                );
                return LRESULT(0);
            }
            if id == ID_SAVE && code == BN_CLICKED as usize {
                SETTINGS_STATE.with(|c| {
                    if let Some(s) = c.borrow_mut().as_mut() {
                        let cd = get_text(s.h_countdown).trim().parse::<u32>().unwrap_or(15).clamp(1, 120);
                        s.config.prayer.countdown_minutes = cd;
                        s.config.prayer.chime_enabled = get_check(s.h_chime);
                        s.config.island.prayer_override_fullscreen = get_check(s.h_prayer_fs);
                        s.config.media.enabled = get_check(s.h_media_en);
                        s.config.media.lyrics_enabled = get_check(s.h_lyrics_en);
                        s.config.media.ignored_apps = parse_csv_list(&get_text(s.h_media_ignore));
                        s.config.notifications.enabled = get_check(s.h_notif_en);
                        s.config.notifications.privacy_hide_body = get_check(s.h_notif_privacy);
                        s.config.notifications.ignored_apps = parse_csv_list(&get_text(s.h_notif_ignore));
                        s.config.general.auto_start = get_check(s.h_autostart);

                        let path = config_path();
                        if let Err(err) = s.config.save(&path) {
                            msg_box(hwnd, "Gagal Menyimpan", &err, true);
                            return;
                        }
                        if let Ok(exe) = std::env::current_exe() {
                            if let Err(err) = sync_windows_autostart(s.config.general.auto_start, &exe) {
                                msg_box(hwnd, "Peringatan Auto-Start", &err, true);
                            }
                        }
                        let _ = s.app_tx.send(AppEvent::ConfigReloaded(s.config.clone(), None));
                        msg_box(hwnd, "Tersimpan", "Pengaturan Lily-Land berhasil diperbarui.", false);
                    }
                });
                return LRESULT(0);
            }
            if (id == ID_CLOSE || id == 2 /* IDCANCEL via Esc */) && code == BN_CLICKED as usize {
                let _ = DestroyWindow(hwnd);
                return LRESULT(0);
            }
            if id == 2 {
                let _ = DestroyWindow(hwnd);
                return LRESULT(0);
            }
        }
        WM_CITY_RESULTS => {
            let ptr = lparam.0 as *mut Result<Vec<CityOption>, String>;
            if !ptr.is_null() {
                let res = *Box::from_raw(ptr);
                SETTINGS_STATE.with(|c| {
                    if let Some(s) = c.borrow_mut().as_mut() {
                        SendMessageW(s.h_city_list, LB_RESETCONTENT, WPARAM(0), LPARAM(0));
                        match res {
                            Ok(cities) => {
                                if cities.is_empty() {
                                    let empty = wide("Tidak ada kota ditemukan");
                                    SendMessageW(
                                        s.h_city_list,
                                        LB_ADDSTRING,
                                        WPARAM(0),
                                        LPARAM(empty.as_ptr() as isize),
                                    );
                                } else {
                                    for city in &cities {
                                        let label = wide(&format!("{} ({})", city.lokasi, city.id));
                                        SendMessageW(
                                            s.h_city_list,
                                            LB_ADDSTRING,
                                            WPARAM(0),
                                            LPARAM(label.as_ptr() as isize),
                                        );
                                    }
                                    SendMessageW(s.h_city_list, LB_SETCURSEL, WPARAM(0), LPARAM(0));
                                }
                                s.cities = cities;
                            }
                            Err(err) => {
                                s.cities.clear();
                                msg_box(hwnd, "Gagal Mencari Kota", &err, true);
                            }
                        }
                    }
                });
            }
            return LRESULT(0);
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            return LRESULT(0);
        }
        WM_DESTROY => {
            SETTINGS_STATE.with(|cell| {
                if let Some(s) = cell.borrow_mut().take() {
                    if !s.font.0.is_null() {
                        let _ = DeleteObject(s.font);
                    }
                }
            });
            return LRESULT(0);
        }
        _ => {}
    }
    windows::Win32::UI::WindowsAndMessaging::DefWindowProcW(hwnd, msg, wparam, lparam)
}
