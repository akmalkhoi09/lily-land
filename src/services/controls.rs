use crate::events::AppEvent;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlsSnapshot {
    pub wifi_label: String,
    pub wifi_enabled: bool,
    pub bluetooth_enabled: bool,
    pub dark_mode: bool,
    pub muted: bool,
    pub volume_pct: u8,
    pub brightness_pct: Option<u8>,
    pub battery_pct: Option<u8>,
    pub battery_charging: bool,
    pub mic_active: bool,
    pub mic_muted: bool,
    pub mic_app: Option<String>,
}

impl Default for ControlsSnapshot {
    fn default() -> Self {
        Self {
            wifi_label: "Wi-Fi".to_string(),
            wifi_enabled: true,
            bluetooth_enabled: false,
            dark_mode: true,
            muted: false,
            volume_pct: 50,
            brightness_pct: None,
            battery_pct: None,
            battery_charging: false,
            mic_active: false,
            mic_muted: false,
            mic_app: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlCommand {
    Refresh,
    ToggleQuickSettings { anchor_x: i32, dock_top: i32 },
    OpenQuickWifi { anchor_x: i32, dock_top: i32 },
    OpenQuickBluetooth { anchor_x: i32, dock_top: i32 },
    ToggleTrayOverflow { anchor_x: i32, dock_top: i32 },
    SetVolume(u8),
    ToggleMute,
    ToggleMicMute,
    SetBrightness(u8),
    ToggleDarkMode,
    OpenWifi,
    OpenBluetooth,
    OpenNightLight,
    OpenPower,
    LockScreen,
}

pub fn compute_popup_pos(
    anchor_x: i32,
    dock_top: i32,
    popup_w: i32,
    popup_h: i32,
    screen_w: i32,
) -> (i32, i32) {
    let x = (anchor_x - popup_w / 2).clamp(8, (screen_w - popup_w - 8).max(8));
    let y = dock_top - 8 - popup_h;
    (x, y)
}

pub fn friendly_call_app_name(exe_name: &str) -> String {
    let low = exe_name.trim().to_ascii_lowercase();
    if low.contains("zoom") {
        "Zoom".to_string()
    } else if low.contains("whatsapp") {
        "WhatsApp".to_string()
    } else if low.contains("discord") {
        "Discord".to_string()
    } else if low.contains("teams") {
        "Teams".to_string()
    } else if low.contains("skype") {
        "Skype".to_string()
    } else if low.contains("slack") {
        "Slack".to_string()
    } else if low.contains("telegram") {
        "Telegram".to_string()
    } else if low.contains("obs64") || low.contains("obs32") {
        "OBS".to_string()
    } else if low.contains("chrome") {
        "Chrome".to_string()
    } else if low.contains("msedge") {
        "Edge".to_string()
    } else if low.contains("firefox") || low.contains("waterfox") {
        "Browser".to_string()
    } else if low.contains("brave") {
        "Brave".to_string()
    } else {
        let stem = exe_name.rsplit(['\\', '/']).next().unwrap_or(exe_name);
        if stem.as_bytes().len() >= 4
            && stem.as_bytes()[stem.len() - 4..].eq_ignore_ascii_case(b".exe")
        {
            stem[..stem.len() - 4].to_string()
        } else {
            stem.to_string()
        }
    }
}

pub struct ControlsService {
    tx: Sender<ControlCommand>,
}

impl ControlsService {
    pub fn spawn(app_tx: Sender<AppEvent>) -> Self {
        let (tx, rx): (Sender<ControlCommand>, Receiver<ControlCommand>) = mpsc::channel();
        thread::spawn(move || run_controls_worker(rx, app_tx));
        Self { tx }
    }

    pub fn send(&self, cmd: ControlCommand) {
        let _ = self.tx.send(cmd);
    }
}

#[cfg(windows)]
fn run_controls_worker(rx: Receiver<ControlCommand>, app_tx: Sender<AppEvent>) {
    use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }

    let mut enumerator: Option<IMMDeviceEnumerator> =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok() };
    let mut snap = read_full_snapshot(enumerator.as_ref());
    let _ = app_tx.send(AppEvent::ControlsUpdated(snap.clone()));
    let mut tick: u32 = 0;

    loop {
        match rx.recv_timeout(Duration::from_millis(800)) {
            Ok(first_cmd) => {
                // Coalesce queued slider updates so rapid drags do not spawn dozens of PowerShell calls.
                let mut want_refresh = false;
                let mut pending_vol: Option<u8> = None;
                let mut pending_bright: Option<u8> = None;
                let mut pending_popup: Option<ControlCommand> = None;
                let mut other_cmds: Vec<ControlCommand> = Vec::new();
                let mut cur = Some(first_cmd);
                while let Some(cmd) = cur.take().or_else(|| rx.try_recv().ok()) {
                    match cmd {
                        ControlCommand::Refresh => want_refresh = true,
                        ControlCommand::SetVolume(p) => pending_vol = Some(p.min(100)),
                        ControlCommand::SetBrightness(p) => pending_bright = Some(p.min(100)),
                        ControlCommand::ToggleQuickSettings { .. }
                        | ControlCommand::OpenQuickWifi { .. }
                        | ControlCommand::OpenQuickBluetooth { .. }
                        | ControlCommand::ToggleTrayOverflow { .. } => pending_popup = Some(cmd),
                        other => other_cmds.push(other),
                    }
                }

                if enumerator.is_none() {
                    enumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok() };
                }
                if want_refresh {
                    snap = read_full_snapshot(enumerator.as_ref());
                }
                if let Some(p) = pending_vol {
                    if set_system_volume(enumerator.as_ref(), p) {
                        snap.volume_pct = p;
                        snap.muted = p == 0;
                    }
                }
                if let Some(p) = pending_bright {
                    if set_system_brightness(p) {
                        snap.brightness_pct = Some(p);
                    }
                }
                if let Some(popup_cmd) = pending_popup {
                    thread::spawn(move || match popup_cmd {
                        ControlCommand::ToggleQuickSettings { anchor_x, dock_top } => {
                            if conflicting_modifiers_down() {
                                return;
                            }
                            let was_open = is_foreground_class("ControlCenterWindow");
                            send_key_combo(&[
                                windows::Win32::UI::Input::KeyboardAndMouse::VK_LWIN.0,
                                b'A' as u16,
                            ]);
                            if !was_open {
                                reposition_native_popup("ControlCenterWindow", anchor_x, dock_top);
                            }
                        }
                        ControlCommand::OpenQuickWifi { anchor_x, dock_top } => {
                            open_uri("ms-actioncenter:controlcenter/wifi");
                            reposition_native_popup("ControlCenterWindow", anchor_x, dock_top);
                        }
                        ControlCommand::OpenQuickBluetooth { anchor_x, dock_top } => {
                            open_uri("ms-actioncenter:controlcenter/bluetooth");
                            reposition_native_popup("ControlCenterWindow", anchor_x, dock_top);
                        }
                        ControlCommand::ToggleTrayOverflow { anchor_x, dock_top } => {
                            toggle_tray_overflow(anchor_x, dock_top);
                        }
                        _ => {}
                    });
                }
                for cmd in other_cmds {
                    match cmd {
                        ControlCommand::ToggleMute => {
                            let cur_muted = read_system_volume(enumerator.as_ref())
                                .map(|(_, m)| m)
                                .unwrap_or(snap.muted);
                            let next = !cur_muted;
                            if set_system_mute(enumerator.as_ref(), next) {
                                snap.muted = next;
                            }
                        }
                        ControlCommand::ToggleMicMute => {
                            // Read live OS mute state before toggling so external app mutes never invert logic.
                            let (_, cur_muted, _) = read_mic_status(enumerator.as_ref());
                            let next = !cur_muted;
                            if set_system_mic_mute(enumerator.as_ref(), next) {
                                snap.mic_muted = next;
                            }
                        }
                        ControlCommand::ToggleDarkMode => {
                            let cur_dark = read_windows_dark_mode();
                            let next_dark = !cur_dark;
                            if set_windows_dark_mode(next_dark) {
                                snap.dark_mode = next_dark;
                            }
                        }
                        ControlCommand::OpenWifi => open_uri("ms-settings:network-wifi"),
                        ControlCommand::OpenBluetooth => open_uri("ms-settings:bluetooth"),
                        ControlCommand::OpenNightLight => open_uri("ms-settings:nightlight"),
                        ControlCommand::OpenPower => open_uri("ms-settings:powersleep"),
                        ControlCommand::LockScreen => unsafe {
                            let _ = windows::Win32::System::Shutdown::LockWorkStation();
                        },
                        ControlCommand::Refresh
                        | ControlCommand::SetVolume(_)
                        | ControlCommand::SetBrightness(_)
                        | ControlCommand::ToggleQuickSettings { .. }
                        | ControlCommand::OpenQuickWifi { .. }
                        | ControlCommand::OpenQuickBluetooth { .. }
                        | ControlCommand::ToggleTrayOverflow { .. } => {}
                    }
                }
                if app_tx.send(AppEvent::ControlsUpdated(snap.clone())).is_err() {
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                tick = tick.wrapping_add(1);
                if enumerator.is_none() {
                    enumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok() };
                }
                let prev = snap.clone();
                let (mic_active, mic_muted, mic_app) = read_mic_status(enumerator.as_ref());
                snap.mic_active = mic_active;
                snap.mic_muted = mic_muted;
                snap.mic_app = mic_app;
                if tick % 3 == 0 {
                    if let Some((vol, muted)) = read_system_volume(enumerator.as_ref()) {
                        snap.volume_pct = vol;
                        snap.muted = muted;
                    }
                    let (bat_pct, charging) = read_battery_status();
                    snap.battery_pct = bat_pct;
                    snap.battery_charging = charging;
                }
                if tick % 10 == 0 {
                    let (wifi_on, bt_on) = read_radio_states();
                    snap.wifi_enabled = wifi_on;
                    snap.bluetooth_enabled = bt_on;
                    snap.wifi_label = if wifi_on {
                        read_wifi_ssid()
                    } else {
                        "Mati".to_string()
                    };
                }
                if snap != prev {
                    if app_tx.send(AppEvent::ControlsUpdated(snap.clone())).is_err() {
                        break;
                    }
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

#[cfg(windows)]
fn read_full_snapshot(
    enumerator: Option<&windows::Win32::Media::Audio::IMMDeviceEnumerator>,
) -> ControlsSnapshot {
    let (vol, muted) = read_system_volume(enumerator).unwrap_or((50, false));
    let (bat_pct, charging) = read_battery_status();
    let (mic_active, mic_muted, mic_app) = read_mic_status(enumerator);
    let (wifi_enabled, bluetooth_enabled) = read_radio_states();
    ControlsSnapshot {
        wifi_label: if wifi_enabled {
            read_wifi_ssid()
        } else {
            "Mati".to_string()
        },
        wifi_enabled,
        bluetooth_enabled,
        dark_mode: read_windows_dark_mode(),
        muted,
        volume_pct: vol,
        brightness_pct: read_system_brightness(),
        battery_pct: bat_pct,
        battery_charging: charging,
        mic_active,
        mic_muted,
        mic_app,
    }
}

#[cfg(windows)]
fn read_radio_states() -> (bool, bool) {
    use windows::Devices::Radios::{Radio, RadioKind, RadioState};

    let Ok(op) = Radio::GetRadiosAsync() else {
        return (true, false);
    };
    let Ok(radios) = op.get() else {
        return (true, false);
    };
    let mut saw_wifi = false;
    let mut wifi_on = false;
    let mut bt_on = false;
    let count = radios.Size().unwrap_or(0);
    for i in 0..count {
        let Ok(r) = radios.GetAt(i) else { continue };
        let Ok(kind) = r.Kind() else { continue };
        let is_on = r.State().ok() == Some(RadioState::On);
        if kind == RadioKind::WiFi {
            wifi_on = is_on;
            saw_wifi = true;
        } else if kind == RadioKind::Bluetooth {
            bt_on = is_on;
        }
    }
    (if saw_wifi { wifi_on } else { false }, bt_on)
}

#[cfg(windows)]
fn send_key_combo(keys: &[u16]) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY,
    };

    let mut inputs = Vec::with_capacity(keys.len() * 2);
    for &vk in keys {
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(vk),
                    ..Default::default()
                },
            },
        });
    }
    for &vk in keys.iter().rev() {
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(vk),
                    dwFlags: KEYEVENTF_KEYUP,
                    ..Default::default()
                },
            },
        });
    }
    unsafe {
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

#[cfg(windows)]
fn is_foreground_class(target_class: &str) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow};

    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return false;
        }
        let mut buf = [0u16; 128];
        let len = GetClassNameW(fg, &mut buf);
        len > 0 && String::from_utf16_lossy(&buf[..len as usize]) == target_class
    }
}

#[cfg(windows)]
fn conflicting_modifiers_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_CONTROL, VK_MENU, VK_SHIFT,
    };

    unsafe {
        [VK_CONTROL.0, VK_SHIFT.0, VK_MENU.0]
            .iter()
            .any(|&vk| (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0)
    }
}

#[cfg(windows)]
fn move_popup_once(fg: windows::Win32::Foundation::HWND, anchor_x: i32, dock_top: i32) {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, GetWindowRect, SetWindowPos, SM_CXSCREEN, SWP_NOACTIVATE, SWP_NOSIZE,
        SWP_NOZORDER,
    };

    unsafe {
        let sw = GetSystemMetrics(SM_CXSCREEN);
        let mut rc = RECT::default();
        if GetWindowRect(fg, &mut rc).is_ok() {
            let (x, y) = compute_popup_pos(
                anchor_x,
                dock_top,
                rc.right - rc.left,
                rc.bottom - rc.top,
                sw,
            );
            let _ = SetWindowPos(
                fg,
                HWND::default(),
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

#[cfg(windows)]
fn reposition_native_popup(target_class: &str, anchor_x: i32, dock_top: i32) {
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    for _ in 0..24 {
        if is_foreground_class(target_class) {
            let fg = unsafe { GetForegroundWindow() };
            move_popup_once(fg, anchor_x, dock_top);
            // Re-apply once after XAML finishes measuring height.
            thread::sleep(Duration::from_millis(60));
            if unsafe { GetForegroundWindow() } == fg {
                move_popup_once(fg, anchor_x, dock_top);
            }
            return;
        }
        thread::sleep(Duration::from_millis(25));
    }
}

#[cfg(windows)]
fn toggle_tray_overflow(anchor_x: i32, dock_top: i32) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_LWIN, VK_RETURN};
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    if is_foreground_class("TopLevelWindowForOverflowXamlIsland") {
        send_key_combo(&[VK_ESCAPE.0]);
        return;
    }
    if conflicting_modifiers_down() {
        return;
    }
    let prev_fg = unsafe { GetForegroundWindow() };
    send_key_combo(&[VK_LWIN.0, b'B' as u16]);
    let mut focused_shell = false;
    for _ in 0..10 {
        thread::sleep(Duration::from_millis(20));
        let fg = unsafe { GetForegroundWindow() };
        if is_foreground_class("Shell_TrayWnd") || (!fg.0.is_null() && fg != prev_fg) {
            focused_shell = true;
            break;
        }
    }
    if !focused_shell {
        // Never inject raw Enter into the user's active app if Win+B did not shift focus.
        return;
    }
    send_key_combo(&[VK_RETURN.0]);
    reposition_native_popup("TopLevelWindowForOverflowXamlIsland", anchor_x, dock_top);
}

#[cfg(windows)]
pub fn close_native_popup(target_class: &str) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_LWIN};

    if !is_foreground_class(target_class) {
        return;
    }
    if target_class == "ControlCenterWindow" {
        if !conflicting_modifiers_down() {
            send_key_combo(&[VK_LWIN.0, b'A' as u16]);
        }
    } else {
        send_key_combo(&[VK_ESCAPE.0]);
    }
}

#[cfg(not(windows))]
pub fn close_native_popup(_target_class: &str) {}

#[cfg(windows)]
pub fn toggle_start_menu() {
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_LWIN;

    if !conflicting_modifiers_down() {
        send_key_combo(&[VK_LWIN.0]);
    }
}

#[cfg(not(windows))]
pub fn toggle_start_menu() {}

#[cfg(windows)]
pub fn open_win_x_menu() {
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_LWIN;

    if !conflicting_modifiers_down() {
        send_key_combo(&[VK_LWIN.0, b'X' as u16]);
    }
}

#[cfg(not(windows))]
pub fn open_win_x_menu() {}

#[cfg(windows)]
fn device_active_capture_app(device: &windows::Win32::Media::Audio::IMMDevice) -> Option<String> {
    use windows::core::Interface;
    use windows::Win32::Foundation::S_OK;
    use windows::Win32::Media::Audio::{
        AudioSessionStateActive, IAudioSessionControl2, IAudioSessionManager2,
    };
    use windows::Win32::System::Com::CLSCTX_ALL;

    unsafe {
        let mgr: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None).ok()?;
        let sessions = mgr.GetSessionEnumerator().ok()?;
        let count = sessions.GetCount().ok()?;
        for i in 0..count {
            let Ok(ctrl) = sessions.GetSession(i) else {
                continue;
            };
            if ctrl.GetState().ok() != Some(AudioSessionStateActive) {
                continue;
            }
            let Ok(ctrl2): Result<IAudioSessionControl2, _> = ctrl.cast() else {
                continue;
            };
            if ctrl2.IsSystemSoundsSession() == S_OK {
                continue;
            }
            let pid = ctrl2.GetProcessId().unwrap_or(0);
            if pid == 0 {
                continue;
            }
            let app = crate::services::process_exe_basename(pid)
                .map(|exe| friendly_call_app_name(&exe))
                .unwrap_or_else(|| "Panggilan".to_string());
            return Some(app);
        }
    }
    None
}

#[cfg(windows)]
fn read_device_mute(device: &windows::Win32::Media::Audio::IMMDevice) -> Option<bool> {
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::System::Com::CLSCTX_ALL;
    unsafe {
        let vol: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
        Some(vol.GetMute().ok()?.as_bool())
    }
}

#[cfg(windows)]
fn read_mic_status(
    enumerator: Option<&windows::Win32::Media::Audio::IMMDeviceEnumerator>,
) -> (bool, bool, Option<String>) {
    use windows::Win32::Media::Audio::{
        eCapture, eCommunications, eConsole, DEVICE_STATE_ACTIVE,
    };

    let Some(enumerator) = enumerator else {
        return (false, false, None);
    };
    unsafe {
        let mut active_app: Option<String> = None;
        let mut active_muted: Option<bool> = None;

        if let Ok(collection) = enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) {
            let count = collection.GetCount().unwrap_or(0);
            for i in 0..count {
                let Ok(dev) = collection.Item(i) else {
                    continue;
                };
                if let Some(app) = device_active_capture_app(&dev) {
                    active_muted = read_device_mute(&dev);
                    active_app = Some(app);
                    break;
                }
            }
        }

        let muted = active_muted
            .or_else(|| {
                enumerator
                    .GetDefaultAudioEndpoint(eCapture, eCommunications)
                    .ok()
                    .and_then(|d| read_device_mute(&d))
            })
            .or_else(|| {
                enumerator
                    .GetDefaultAudioEndpoint(eCapture, eConsole)
                    .ok()
                    .and_then(|d| read_device_mute(&d))
            })
            .unwrap_or(false);

        (active_app.is_some(), muted, active_app)
    }
}

#[cfg(windows)]
fn set_system_mic_mute(
    enumerator: Option<&windows::Win32::Media::Audio::IMMDeviceEnumerator>,
    muted: bool,
) -> bool {
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        eCapture, eCommunications, eConsole, DEVICE_STATE_ACTIVE,
    };
    use windows::Win32::System::Com::CLSCTX_ALL;

    let Some(enumerator) = enumerator else {
        return false;
    };
    unsafe {
        let mut updated = false;
        for role in [eCommunications, eConsole] {
            if let Ok(dev) = enumerator.GetDefaultAudioEndpoint(eCapture, role) {
                if let Ok(vol) = dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                    if vol.SetMute(muted, std::ptr::null()).is_ok() {
                        updated = true;
                    }
                }
            }
        }
        if let Ok(collection) = enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) {
            let count = collection.GetCount().unwrap_or(0);
            for i in 0..count {
                let Ok(dev) = collection.Item(i) else {
                    continue;
                };
                if device_active_capture_app(&dev).is_some() {
                    if let Ok(vol) = dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                        if vol.SetMute(muted, std::ptr::null()).is_ok() {
                            updated = true;
                        }
                    }
                }
            }
        }
        updated
    }
}

#[cfg(windows)]
fn with_endpoint_volume<T, F>(
    enumerator: Option<&windows::Win32::Media::Audio::IMMDeviceEnumerator>,
    f: F,
) -> Option<T>
where
    F: FnOnce(&windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume) -> windows::core::Result<T>,
{
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

    unsafe {
        let owned: Option<IMMDeviceEnumerator> = if enumerator.is_none() {
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()
        } else {
            None
        };
        let en = enumerator.or(owned.as_ref())?;
        let device = en.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        let vol: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
        f(&vol).ok()
    }
}

#[cfg(windows)]
fn read_system_volume(
    enumerator: Option<&windows::Win32::Media::Audio::IMMDeviceEnumerator>,
) -> Option<(u8, bool)> {
    with_endpoint_volume(enumerator, |v| unsafe {
        let scalar = v.GetMasterVolumeLevelScalar()?;
        let muted = v.GetMute()?.as_bool();
        Ok(((scalar * 100.0).round().clamp(0.0, 100.0) as u8, muted))
    })
}

#[cfg(windows)]
fn set_system_volume(
    enumerator: Option<&windows::Win32::Media::Audio::IMMDeviceEnumerator>,
    pct: u8,
) -> bool {
    let scalar = (pct.min(100) as f32) / 100.0;
    with_endpoint_volume(enumerator, |v| unsafe {
        v.SetMasterVolumeLevelScalar(scalar, std::ptr::null())?;
        let _ = v.SetMute(pct == 0, std::ptr::null());
        Ok(())
    })
    .is_some()
}

#[cfg(windows)]
fn set_system_mute(
    enumerator: Option<&windows::Win32::Media::Audio::IMMDeviceEnumerator>,
    muted: bool,
) -> bool {
    with_endpoint_volume(enumerator, |v| unsafe { v.SetMute(muted, std::ptr::null()) }).is_some()
}

#[cfg(windows)]
fn read_battery_status() -> (Option<u8>, bool) {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut s = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut s) }.is_ok() {
        let pct = if s.BatteryLifePercent <= 100 {
            Some(s.BatteryLifePercent)
        } else {
            None
        };
        let charging = s.ACLineStatus == 1;
        (pct, charging)
    } else {
        (None, false)
    }
}

#[cfg(windows)]
fn read_windows_dark_mode() -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
    };
    let sub: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
        .encode_utf16()
        .collect();
    let name: Vec<u16> = "AppsUseLightTheme\0".encode_utf16().collect();
    let mut hkey = HKEY::default();
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(sub.as_ptr()), 0, KEY_READ, &mut hkey).is_err() {
            return true;
        }
        let mut val: u32 = 1;
        let mut size: u32 = std::mem::size_of::<u32>() as u32;
        let ok = RegQueryValueExW(
            hkey,
            PCWSTR(name.as_ptr()),
            None,
            None,
            Some(&mut val as *mut _ as *mut u8),
            Some(&mut size),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        if ok { val == 0 } else { true }
    }
}

#[cfg(windows)]
fn set_windows_dark_mode(dark: bool) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE,
        REG_DWORD,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
    };
    let sub: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
        .encode_utf16()
        .collect();
    let apps: Vec<u16> = "AppsUseLightTheme\0".encode_utf16().collect();
    let sys: Vec<u16> = "SystemUsesLightTheme\0".encode_utf16().collect();
    let val: u32 = if dark { 0 } else { 1 };
    let bytes = val.to_le_bytes();
    let mut hkey = HKEY::default();
    unsafe {
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub.as_ptr()),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        )
        .is_err()
        {
            return false;
        }
        let r1 = RegSetValueExW(hkey, PCWSTR(apps.as_ptr()), 0, REG_DWORD, Some(&bytes));
        let _ = RegSetValueExW(hkey, PCWSTR(sys.as_ptr()), 0, REG_DWORD, Some(&bytes));
        let _ = RegCloseKey(hkey);
        if r1.is_ok() {
            let msg: Vec<u16> = "ImmersiveColorSet\0".encode_utf16().collect();
            let mut _res = 0usize;
            let _ = SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                WPARAM(0),
                LPARAM(msg.as_ptr() as isize),
                SMTO_ABORTIFHUNG,
                200,
                Some(&mut _res),
            );
        }
        r1.is_ok()
    }
}

#[cfg(windows)]
fn hidden_cmd_output(program: &str, args: &[&str]) -> Option<String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = Command::new(program)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).to_string())
}

#[cfg(windows)]
fn read_wifi_ssid() -> String {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::NetworkManagement::WiFi::{
        wlan_interface_state_connected, wlan_intf_opcode_current_connection, WlanCloseHandle,
        WlanEnumInterfaces, WlanFreeMemory, WlanOpenHandle, WlanQueryInterface,
        WLAN_CONNECTION_ATTRIBUTES, WLAN_INTERFACE_INFO_LIST,
    };

    unsafe {
        let mut neg_ver = 0u32;
        let mut handle = HANDLE::default();
        if WlanOpenHandle(2, None, &mut neg_ver, &mut handle) != 0 {
            return "Wi-Fi".to_string();
        }
        let mut list_ptr: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        let mut result = "Terputus".to_string();
        if WlanEnumInterfaces(handle, None, &mut list_ptr) == 0 && !list_ptr.is_null() {
            let count = (*list_ptr).dwNumberOfItems as usize;
            let first_ptr = (*list_ptr).InterfaceInfo.as_ptr();
            for i in 0..count {
                let info = &*first_ptr.add(i);
                if info.isState != wlan_interface_state_connected {
                    continue;
                }
                let mut data_size = 0u32;
                let mut data_ptr: *mut core::ffi::c_void = std::ptr::null_mut();
                if WlanQueryInterface(
                    handle,
                    &info.InterfaceGuid,
                    wlan_intf_opcode_current_connection,
                    None,
                    &mut data_size,
                    &mut data_ptr,
                    None,
                ) == 0
                    && !data_ptr.is_null()
                    && data_size as usize >= std::mem::size_of::<WLAN_CONNECTION_ATTRIBUTES>()
                {
                    let attrs = &*(data_ptr as *const WLAN_CONNECTION_ATTRIBUTES);
                    let ssid_info = &attrs.wlanAssociationAttributes.dot11Ssid;
                    let len = (ssid_info.uSSIDLength as usize).min(ssid_info.ucSSID.len());
                    let ssid = String::from_utf8_lossy(&ssid_info.ucSSID[..len])
                        .trim()
                        .to_string();
                    if !ssid.is_empty() {
                        result = ssid;
                    } else {
                        let plen = attrs
                            .strProfileName
                            .iter()
                            .position(|&c| c == 0)
                            .unwrap_or(attrs.strProfileName.len());
                        let profile = String::from_utf16_lossy(&attrs.strProfileName[..plen])
                            .trim()
                            .to_string();
                        result = if profile.is_empty() {
                            "Terhubung".to_string()
                        } else {
                            profile
                        };
                    }
                    WlanFreeMemory(data_ptr);
                    break;
                } else if !data_ptr.is_null() {
                    WlanFreeMemory(data_ptr);
                }
            }
            WlanFreeMemory(list_ptr as *const _);
        }
        let _ = WlanCloseHandle(handle, None);
        result
    }
}

#[cfg(windows)]
fn read_system_brightness() -> Option<u8> {
    let out = hidden_cmd_output(
        "powershell",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "(Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightness -ErrorAction SilentlyContinue | Select-Object -First 1).CurrentBrightness",
        ],
    )?;
    out.trim().parse::<u8>().ok().map(|v| v.min(100))
}

#[cfg(windows)]
fn set_system_brightness(pct: u8) -> bool {
    let script = format!(
        "$m = Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightnessMethods -ErrorAction SilentlyContinue | Select-Object -First 1; if (-not $m) {{ exit 1 }}; $m | Invoke-CimMethod -MethodName WmiSetBrightness -Arguments @{{Timeout=1;Brightness={}}}",
        pct.min(100)
    );
    hidden_cmd_output(
        "powershell",
        &["-NoProfile", "-NonInteractive", "-Command", &script],
    )
    .is_some()
}

#[cfg(windows)]
fn open_uri(uri: &str) {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOW;
    let op: Vec<u16> = "open\0".encode_utf16().collect();
    let target: Vec<u16> = uri.encode_utf16().chain(std::iter::once(0)).collect();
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
fn run_controls_worker(_rx: Receiver<ControlCommand>, _app_tx: Sender<AppEvent>) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn friendly_call_app_name_maps_common_apps() {
        assert_eq!(friendly_call_app_name("Zoom.exe"), "Zoom");
        assert_eq!(friendly_call_app_name("WhatsApp.Root.exe"), "WhatsApp");
        assert_eq!(friendly_call_app_name("Discord.exe"), "Discord");
        assert_eq!(friendly_call_app_name("ms-teams.exe"), "Teams");
        assert_eq!(friendly_call_app_name("chrome.exe"), "Chrome");
        assert_eq!(friendly_call_app_name("obs64.exe"), "OBS");
        assert_eq!(friendly_call_app_name("MyCallApp.Exe"), "MyCallApp");
        assert_eq!(friendly_call_app_name("日本語"), "日本語");
        assert_eq!(friendly_call_app_name("éaé"), "éaé");
        assert_eq!(friendly_call_app_name("café.exe"), "café");
        assert_eq!(friendly_call_app_name(""), "");
    }

    #[test]
    fn compute_popup_pos_centers_above_dock_and_clamps_screen_edges() {
        assert_eq!(compute_popup_pos(1250, 1012, 234, 194, 1920), (1133, 810));
        assert_eq!(compute_popup_pos(1250, 1012, 384, 1032, 1920), (1058, -28));
        assert_eq!(compute_popup_pos(20, 1012, 234, 194, 1920), (8, 810));
        assert_eq!(compute_popup_pos(1910, 1012, 234, 194, 1920), (1678, 810));
    }
}
