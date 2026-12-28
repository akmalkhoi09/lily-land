use crate::events::AppEvent;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlsSnapshot {
    pub wifi_label: String,
    pub dark_mode: bool,
    pub muted: bool,
    pub volume_pct: u8,
    pub brightness_pct: Option<u8>,
    pub battery_pct: Option<u8>,
    pub battery_charging: bool,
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
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlCommand {
    Refresh,
    SetVolume(u8),
    ToggleMute,
    SetBrightness(u8),
    ToggleDarkMode,
    OpenWifi,
    OpenBluetooth,
    OpenNightLight,
    OpenPower,
    LockScreen,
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

    while let Ok(cmd) = rx.recv() {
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
}

#[cfg(windows)]
fn read_full_snapshot() -> ControlsSnapshot {
    let (vol, muted) = read_system_volume().unwrap_or((50, false));
    let (bat_pct, charging) = read_battery_status();
    ControlsSnapshot {
        wifi_label: read_wifi_ssid(),
        dark_mode: read_windows_dark_mode(),
        muted,
        volume_pct: vol,
        brightness_pct: read_system_brightness(),
        battery_pct: bat_pct,
        battery_charging: charging,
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
