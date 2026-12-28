use crate::config::is_app_ignored;
use crate::events::{AppEvent, NotificationCommand, NotificationItem};
use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, RwLock};
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotificationAccessState {
    Allowed,
    DeniedNeedsSparsePackage,
    DeniedInWindowsPrivacy,
    Unavailable(String),
}

pub struct NotificationService {
    cmd_tx: Sender<NotificationCommand>,
    ignored_apps: Arc<RwLock<Vec<String>>>,
}

impl NotificationService {
    pub fn spawn(ignored_apps: Vec<String>, app_tx: Sender<AppEvent>) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let ignored = Arc::new(RwLock::new(ignored_apps));
        let ignored_worker = Arc::clone(&ignored);
        thread::spawn(move || run_notification_worker(ignored_worker, cmd_rx, app_tx));
        Self {
            cmd_tx,
            ignored_apps: ignored,
        }
    }

    pub fn update_ignored_apps(&self, apps: Vec<String>) {
        if let Ok(mut guard) = self.ignored_apps.write() {
            *guard = apps;
        }
    }

    pub fn send(&self, cmd: NotificationCommand) {
        let _ = self.cmd_tx.send(cmd);
    }
}

#[cfg(windows)]
pub fn has_package_identity() -> bool {
    use windows::Win32::Foundation::APPMODEL_ERROR_NO_PACKAGE;
    use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;

    let mut len = 0u32;
    let err = unsafe { GetCurrentPackageFullName(&mut len, windows::core::PWSTR::null()) };
    err != APPMODEL_ERROR_NO_PACKAGE
}

#[cfg(not(windows))]
pub fn has_package_identity() -> bool {
    false
}

#[cfg(windows)]
fn run_notification_worker(
    ignored_apps: Arc<RwLock<Vec<String>>>,
    cmd_rx: Receiver<NotificationCommand>,
    app_tx: Sender<AppEvent>,
) {
    use chrono::Local;
    use windows::UI::Notifications::Management::{
        UserNotificationListener, UserNotificationListenerAccessStatus,
    };
    use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds};
    use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }

    let request_listener = || -> (Option<UserNotificationListener>, NotificationAccessState) {
        if !has_package_identity() {
            return (None, NotificationAccessState::DeniedNeedsSparsePackage);
        }
        let listener = match UserNotificationListener::Current() {
            Ok(l) => l,
            Err(e) => {
                return (
                    None,
                    NotificationAccessState::Unavailable(format!(
                        "Listener notifikasi gagal dimuat: {e}"
                    )),
                )
            }
        };
        match listener.RequestAccessAsync().and_then(|op| op.get()) {
            Ok(UserNotificationListenerAccessStatus::Allowed) => {
                (Some(listener), NotificationAccessState::Allowed)
            }
            Ok(_) => (None, NotificationAccessState::DeniedInWindowsPrivacy),
            Err(e) => (
                None,
                NotificationAccessState::Unavailable(format!("Izin notifikasi ditolak: {e}")),
            ),
        }
    };

    let (mut listener, mut access) = request_listener();
    let _ = app_tx.send(AppEvent::NotificationAccessChanged(access.clone()));

    let mut seen_ids: HashSet<u32> = HashSet::new();
    let mut primed = false;

    loop {
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                NotificationCommand::Dismiss(id) => {
                    if let Some(l) = &listener {
                        let _ = l.RemoveNotification(id);
                    }
                }
                NotificationCommand::FocusApp { app_id, app_name } => {
                    focus_app_window(&app_id, &app_name);
                }
                NotificationCommand::RefreshAccess => {
                    let (new_l, new_a) = request_listener();
                    listener = new_l;
                    if new_a != access {
                        access = new_a;
                        let _ = app_tx.send(AppEvent::NotificationAccessChanged(access.clone()));
                    }
                    seen_ids.clear();
                    primed = false;
                }
            }
        }

        if let Some(l) = &listener {
            if let Ok(op) = l.GetNotificationsAsync(NotificationKinds::Toast) {
                if let Ok(list) = op.get() {
                    let count = list.Size().unwrap_or(0);
                    let mut live_ids = HashSet::with_capacity(count as usize);
                    for i in 0..count {
                        let Ok(notif) = list.GetAt(i) else { continue };
                        let Ok(id) = notif.Id() else { continue };
                        live_ids.insert(id);
                        if seen_ids.contains(&id) {
                            continue;
                        }
                        seen_ids.insert(id);
                        if !primed {
                            continue;
                        }

                        let app_info = notif.AppInfo().ok();
                        let app_id = app_info
                            .as_ref()
                            .and_then(|a| a.AppUserModelId().ok())
                            .map(|s| s.to_string_lossy())
                            .unwrap_or_default();
                        let app_name = app_info
                            .as_ref()
                            .and_then(|a| a.DisplayInfo().ok())
                            .and_then(|d| d.DisplayName().ok())
                            .map(|s| s.to_string_lossy())
                            .unwrap_or_else(|| app_id.clone());

                        let ignored = ignored_apps
                            .read()
                            .map(|list| is_app_ignored(&list, &app_id, &app_name))
                            .unwrap_or(false);
                        if ignored {
                            continue;
                        }

                        let mut lines: Vec<String> = Vec::new();
                        if let Ok(visual) = notif.Notification().and_then(|n| n.Visual()) {
                            if let Ok(template) = KnownNotificationBindings::ToastGeneric() {
                                if let Ok(binding) = visual.GetBinding(&template) {
                                    if let Ok(elements) = binding.GetTextElements() {
                                        for j in 0..elements.Size().unwrap_or(0) {
                                            if let Ok(el) = elements.GetAt(j) {
                                                if let Ok(txt) = el.Text() {
                                                    let s = txt.to_string_lossy();
                                                    if !s.trim().is_empty() {
                                                        lines.push(s);
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        let title = lines
                            .first()
                            .cloned()
                            .unwrap_or_else(|| app_name.clone());
                        let body = if lines.len() > 1 {
                            lines[1..].join(" ")
                        } else {
                            String::new()
                        };

                        if app_tx
                            .send(AppEvent::NotificationReceived(NotificationItem {
                                id,
                                app_id,
                                app_name,
                                title,
                                body,
                                received_at: Local::now().naive_local(),
                            }))
                            .is_err()
                        {
                            return;
                        }
                    }
                    seen_ids.retain(|id| live_ids.contains(id));
                    primed = true;
                }
            }
        }

        thread::sleep(Duration::from_millis(800));
    }
}

#[cfg(windows)]
fn focus_app_window(app_id: &str, app_name: &str) {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
        SetForegroundWindow, ShowWindow, SW_RESTORE,
    };

    struct SearchCtx {
        needle_id: String,
        needle_name: String,
        found: Option<HWND>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut SearchCtx);
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut title_buf = [0u16; 256];
        let tlen = GetWindowTextW(hwnd, &mut title_buf);
        let title = if tlen > 0 {
            String::from_utf16_lossy(&title_buf[..tlen as usize]).to_ascii_lowercase()
        } else {
            String::new()
        };
        if title.is_empty() {
            return BOOL(1);
        }

        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let proc_name = if pid != 0 {
            if let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                let mut buf = [0u16; 512];
                let mut size = buf.len() as u32;
                let ok = QueryFullProcessImageNameW(
                    handle,
                    PROCESS_NAME_WIN32,
                    PWSTR(buf.as_mut_ptr()),
                    &mut size,
                )
                .is_ok();
                let _ = windows::Win32::Foundation::CloseHandle(handle);
                if ok {
                    let full = String::from_utf16_lossy(&buf[..size as usize]).to_ascii_lowercase();
                    full.rsplit('\\').next().unwrap_or("").to_string()
                } else {
                    String::new()
                }
            } else {
                String::new()
            }
        } else {
            String::new()
        };

        let matched = (!ctx.needle_name.is_empty()
            && (title.contains(&ctx.needle_name) || proc_name.contains(&ctx.needle_name)))
            || (!ctx.needle_id.is_empty() && proc_name.contains(&ctx.needle_id));
        if matched {
            ctx.found = Some(hwnd);
            return BOOL(0);
        }
        BOOL(1)
    }

    let id_token = app_id
        .rsplit(['.', '\\', '!'])
        .next()
        .unwrap_or(app_id)
        .trim()
        .to_ascii_lowercase();
    let name_token = app_name.trim().to_ascii_lowercase();

    let mut ctx = SearchCtx {
        needle_id: id_token,
        needle_name: name_token,
        found: None,
    };

    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut _ as isize));
        if let Some(hwnd) = ctx.found {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

#[cfg(not(windows))]
fn run_notification_worker(
    _ignored_apps: Arc<RwLock<Vec<String>>>,
    _cmd_rx: Receiver<NotificationCommand>,
    _app_tx: Sender<AppEvent>,
) {
}
