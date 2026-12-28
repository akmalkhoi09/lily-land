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
                            .filter(|s| !s.trim().is_empty())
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

        match cmd_rx.recv_timeout(Duration::from_millis(800)) {
            Ok(cmd) => {
                let mut pending = Some(cmd);
                while let Some(c) = pending.take().or_else(|| cmd_rx.try_recv().ok()) {
                    match c {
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
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

pub(crate) fn extract_focus_tokens(app_id: &str, app_name: &str) -> (Option<String>, Option<String>) {
    fn is_generic(tok: &str) -> bool {
        tok.len() < 3 || matches!(tok, "app" | "exe" | "applicationframehost")
    }
    let id_token = app_id
        .split(['\\', '/', '!'])
        .filter_map(|seg| {
            let trimmed = seg.trim();
            if trimmed.is_empty() {
                return None;
            }
            let lower = trimmed.to_ascii_lowercase();
            let base = lower.strip_suffix(".exe").unwrap_or(&lower);
            // For package AUMIDs like `5319275A.WhatsAppDesktop_xxx`, pick the largest non-generic part.
            base.split('.').rfind(|p| !is_generic(p)).map(|p| {
                p.split('_').next().unwrap_or(p).to_string()
            })
        })
        .filter(|t| !is_generic(t))
        .next_back();
    let name_clean = app_name.trim().to_ascii_lowercase();
    let name_token = if is_generic(&name_clean) {
        None
    } else {
        Some(name_clean)
    };
    (id_token, name_token)
}

#[cfg(windows)]
fn focus_app_window(app_id: &str, app_name: &str) {
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
        IsWindowVisible, SetForegroundWindow, ShowWindow, SW_RESTORE,
    };

    struct SearchCtx {
        self_pid: u32,
        needle_id: Option<String>,
        needle_name: Option<String>,
        found: Option<HWND>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut SearchCtx);
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == ctx.self_pid {
            return BOOL(1);
        }
        let mut cls_buf = [0u16; 64];
        let clen = GetClassNameW(hwnd, &mut cls_buf);
        if clen > 0 {
            let cls = String::from_utf16_lossy(&cls_buf[..clen as usize]);
            if matches!(cls.as_str(), "LilyLandIsland" | "LilyLandDashboard" | "LilyLandDock") {
                return BOOL(1);
            }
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

        let proc_name = crate::services::process_exe_basename(pid)
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();

        let matched = ctx
            .needle_name
            .as_deref()
            .is_some_and(|n| title.contains(n) || proc_name.contains(n))
            || ctx
                .needle_id
                .as_deref()
                .is_some_and(|id| proc_name.contains(id));
        if matched {
            ctx.found = Some(hwnd);
            return BOOL(0);
        }
        BOOL(1)
    }

    let (needle_id, needle_name) = extract_focus_tokens(app_id, app_name);
    if needle_id.is_none() && needle_name.is_none() {
        return;
    }

    let mut ctx = SearchCtx {
        self_pid: unsafe { GetCurrentProcessId() },
        needle_id,
        needle_name,
        found: None,
    };

    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut _ as isize));
        if let Some(hwnd) = ctx.found {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_focus_tokens_skips_exe_and_app_noise() {
        assert_eq!(
            extract_focus_tokens("C:\\Users\\a\\Discord.exe", "Discord"),
            (Some("discord".to_string()), Some("discord".to_string()))
        );
        assert_eq!(
            extract_focus_tokens("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App", "WhatsApp"),
            (Some("whatsappdesktop".to_string()), Some("whatsapp".to_string()))
        );
        assert_eq!(extract_focus_tokens("Spotify.exe", ""), (Some("spotify".to_string()), None));
        assert_eq!(extract_focus_tokens("App", "ex"), (None, None));
    }
}

#[cfg(not(windows))]
fn run_notification_worker(
    _ignored_apps: Arc<RwLock<Vec<String>>>,
    _cmd_rx: Receiver<NotificationCommand>,
    _app_tx: Sender<AppEvent>,
) {
}
