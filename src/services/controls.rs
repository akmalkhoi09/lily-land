use crate::events::AppEvent;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlsSnapshot {
    pub wifi_label: String,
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
        stem.strip_suffix(".exe")
            .or_else(|| stem.strip_suffix(".EXE"))
            .unwrap_or(stem)
            .to_string()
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
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }

    let mut snap = read_full_snapshot();
    let _ = app_tx.send(AppEvent::ControlsUpdated(snap.clone()));

    loop {
        match rx.recv_timeout(Duration::from_millis(800)) {
            Ok(cmd) => {
                match cmd {
                    ControlCommand::Refresh => {
                        snap = read_full_snapshot();
                    }
                    ControlCommand::SetVolume(pct) => {
                        let p = pct.min(100);
                        if set_system_volume(p) {
                            snap.volume_pct = p;
                            snap.muted = p == 0;
                        }
                    }
                    ControlCommand::ToggleMute => {
                        let next = !snap.muted;
                        if set_system_mute(next) {
                            snap.muted = next;
                        }
                    }
                    ControlCommand::ToggleMicMute => {
                        let next = !snap.mic_muted;
                        if set_system_mic_mute(next) {
                            snap.mic_muted = next;
                        }
                    }
                    ControlCommand::SetBrightness(pct) => {
                        let p = pct.min(100);
                        if set_system_brightness(p) {
                            snap.brightness_pct = Some(p);
                        }
                    }
                    ControlCommand::ToggleDarkMode => {
                        let next_dark = !snap.dark_mode;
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
                }
                if app_tx.send(AppEvent::ControlsUpdated(snap.clone())).is_err() {
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                let (mic_active, mic_muted, mic_app) = read_mic_status();
                if mic_active != snap.mic_active
                    || mic_muted != snap.mic_muted
                    || mic_app != snap.mic_app
                {
                    snap.mic_active = mic_active;
                    snap.mic_muted = mic_muted;
                    snap.mic_app = mic_app;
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
fn read_full_snapshot() -> ControlsSnapshot {
    let (vol, muted) = read_system_volume().unwrap_or((50, false));
    let (bat_pct, charging) = read_battery_status();
    let (mic_active, mic_muted, mic_app) = read_mic_status();
    ControlsSnapshot {
        wifi_label: read_wifi_ssid(),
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
fn resolve_process_exe_name(pid: u32) -> Option<String> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    if pid == 0 {
        return None;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 260];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut size,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || size == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buf[..size as usize]);
        Some(full.rsplit(['\\', '/']).next().unwrap_or(&full).to_string())
    }
}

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
            let app = resolve_process_exe_name(pid)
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
fn read_mic_status() -> (bool, bool, Option<String>) {
    use windows::Win32::Media::Audio::{
        eCapture, eCommunications, eConsole, IMMDeviceEnumerator, MMDeviceEnumerator,
        DEVICE_STATE_ACTIVE,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

    unsafe {
        let Ok(enumerator): Result<IMMDeviceEnumerator, _> =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return (false, false, None);
        };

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
fn set_system_mic_mute(muted: bool) -> bool {
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        eCapture, eCommunications, eConsole, IMMDeviceEnumerator, MMDeviceEnumerator,
        DEVICE_STATE_ACTIVE,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

    unsafe {
        let Ok(enumerator): Result<IMMDeviceEnumerator, _> =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return false;
        };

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
fn with_endpoint_volume<T, F>(f: F) -> Option<T>
where
    F: FnOnce(&windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume) -> windows::core::Result<T>,
{
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        let vol: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
        f(&vol).ok()
    }
}

#[cfg(windows)]
fn read_system_volume() -> Option<(u8, bool)> {
    with_endpoint_volume(|v| unsafe {
        let scalar = v.GetMasterVolumeLevelScalar()?;
        let muted = v.GetMute()?.as_bool();
        Ok(((scalar * 100.0).round().clamp(0.0, 100.0) as u8, muted))
    })
}

#[cfg(windows)]
fn set_system_volume(pct: u8) -> bool {
    let scalar = (pct.min(100) as f32) / 100.0;
    with_endpoint_volume(|v| unsafe {
        v.SetMasterVolumeLevelScalar(scalar, std::ptr::null())?;
        let _ = v.SetMute(pct == 0, std::ptr::null());
        Ok(())
    })
    .is_some()
}

#[cfg(windows)]
fn set_system_mute(muted: bool) -> bool {
    with_endpoint_volume(|v| unsafe { v.SetMute(muted, std::ptr::null()) }).is_some()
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
        let msg: Vec<u16> = "ImmersiveColorSet\0".encode_utf16().collect();
        let mut _res = 0usize;
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(msg.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            1000,
            Some(&mut _res),
        );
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
    let Some(out) = hidden_cmd_output("netsh", &["wlan", "show", "interfaces"]) else {
        return "Wi-Fi".to_string();
    };
    let mut connected = false;
    let mut ssid: Option<String> = None;
    for line in out.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("State") {
            let v = rest.trim_start_matches([':', ' ']).to_ascii_lowercase();
            if v.contains("connected") && !v.contains("disconnected") {
                connected = true;
            }
        } else if t.starts_with("SSID") && !t.starts_with("BSSID") {
            if let Some((_, val)) = t.split_once(':') {
                let s = val.trim();
                if !s.is_empty() {
                    ssid = Some(s.to_string());
                }
            }
        }
    }
    if connected {
        ssid.unwrap_or_else(|| "Terhubung".to_string())
    } else {
        "Terputus".to_string()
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
        "(Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightnessMethods -ErrorAction SilentlyContinue | Select-Object -First 1) | Invoke-CimMethod -MethodName WmiSetBrightness -Arguments @{{Timeout=1;Brightness={}}}",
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
        assert_eq!(friendly_call_app_name("MyCallApp.exe"), "MyCallApp");
    }
}
