use crate::events::AppEvent;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiNetwork {
    pub ssid: String,
    pub profile_name: String,
    pub signal_pct: u8,
    pub secured: bool,
    pub connected: bool,
    pub has_profile: bool,
    pub auth_wpa3: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BtDeviceKind {
    Audio,
    Input,
    Phone,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BluetoothDeviceItem {
    pub name: String,
    pub address: u64,
    pub connected: bool,
    pub kind: BtDeviceKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioOutputDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FlyoutData {
    pub wifi_enabled: bool,
    pub wifi_networks: Vec<WifiNetwork>,
    pub wifi_status_msg: Option<String>,
    pub bluetooth_enabled: bool,
    pub bluetooth_devices: Vec<BluetoothDeviceItem>,
    pub audio_outputs: Vec<AudioOutputDevice>,
}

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlCommand {
    Refresh,
    LoadFlyoutData,
    SetWifiEnabled(bool),
    ConnectWifi {
        ssid: String,
        profile_name: String,
        password: Option<String>,
        secured: bool,
        auth_wpa3: bool,
    },
    DisconnectWifi,
    SetBluetoothEnabled(bool),
    SetDefaultAudioOutput(String),
    SetVolume(u8),
    ToggleMute,
    ToggleMicMute,
    SetBrightness(u8),
    ToggleDarkMode,
    OpenWifi,
    OpenBluetooth,
    OpenSound,
    OpenNightLight,
    OpenPower,
    LockScreen,
}

pub fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

pub fn build_wlan_profile_xml(ssid: &str, password: Option<&str>, auth_wpa3: bool) -> String {
    let esc_ssid = xml_escape(ssid);
    let security = match password {
        Some(pw) => {
            let auth = if auth_wpa3 { "WPA3SAE" } else { "WPA2PSK" };
            let esc_pw = xml_escape(pw);
            format!(
                "<authEncryption><authentication>{auth}</authentication><encryption>AES</encryption><useOneX>false</useOneX></authEncryption><sharedKey><keyType>passPhrase</keyType><protected>false</protected><keyMaterial>{esc_pw}</keyMaterial></sharedKey>"
            )
        }
        None => "<authEncryption><authentication>open</authentication><encryption>none</encryption><useOneX>false</useOneX></authEncryption>".to_string(),
    };
    format!(
        "<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\"><name>{esc_ssid}</name><SSIDConfig><SSID><name>{esc_ssid}</name></SSID></SSIDConfig><connectionType>ESS</connectionType><connectionMode>auto</connectionMode><MSM><security>{security}</security></MSM></WLANProfile>"
    )
}

pub fn dedup_and_sort_wifi_networks(raw: Vec<WifiNetwork>) -> Vec<WifiNetwork> {
    let mut out: Vec<WifiNetwork> = Vec::new();
    for net in raw {
        let trimmed = net.ssid.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(existing) = out.iter_mut().find(|e| e.ssid == trimmed) {
            if net.connected && !existing.connected {
                existing.connected = true;
            }
            if net.has_profile && !existing.has_profile {
                existing.has_profile = true;
                if !net.profile_name.is_empty() {
                    existing.profile_name = net.profile_name;
                }
            }
            if net.signal_pct > existing.signal_pct {
                existing.signal_pct = net.signal_pct;
            }
            if net.secured {
                existing.secured = true;
            }
            if net.auth_wpa3 {
                existing.auth_wpa3 = true;
            }
        } else {
            out.push(WifiNetwork {
                ssid: trimmed.to_string(),
                ..net
            });
        }
    }
    out.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| b.signal_pct.cmp(&a.signal_pct))
            .then_with(|| a.ssid.to_ascii_lowercase().cmp(&b.ssid.to_ascii_lowercase()))
    });
    out
}

pub fn classify_bt_device(class_of_device: u32) -> BtDeviceKind {
    match (class_of_device >> 8) & 0x1F {
        0x04 => BtDeviceKind::Audio,
        0x05 => BtDeviceKind::Input,
        0x02 => BtDeviceKind::Phone,
        _ => BtDeviceKind::Other,
    }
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
        if stem.len() >= 4 && stem[stem.len() - 4..].eq_ignore_ascii_case(".exe") {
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
                let mut want_flyout = false;
                let mut pending_vol: Option<u8> = None;
                let mut pending_bright: Option<u8> = None;
                let mut other_cmds: Vec<ControlCommand> = Vec::new();
                let mut cur = Some(first_cmd);
                while let Some(cmd) = cur.take().or_else(|| rx.try_recv().ok()) {
                    match cmd {
                        ControlCommand::Refresh => want_refresh = true,
                        ControlCommand::LoadFlyoutData => want_flyout = true,
                        ControlCommand::SetVolume(p) => pending_vol = Some(p.min(100)),
                        ControlCommand::SetBrightness(p) => pending_bright = Some(p.min(100)),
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
                    if set_system_volume(p) {
                        snap.volume_pct = p;
                        snap.muted = p == 0;
                    }
                }
                if let Some(p) = pending_bright {
                    if set_system_brightness(p) {
                        snap.brightness_pct = Some(p);
                    }
                }
                let mut wifi_status_msg: Option<String> = None;
                for cmd in other_cmds {
                    match cmd {
                        ControlCommand::SetWifiEnabled(on) => {
                            let ok = set_radio_state(windows::Devices::Radios::RadioKind::WiFi, on);
                            if ok {
                                snap.wifi_enabled = on;
                                if !on {
                                    snap.wifi_label = "Mati".to_string();
                                } else {
                                    snap.wifi_label = read_wifi_ssid();
                                }
                            } else {
                                wifi_status_msg = Some("Gagal mengubah status Wi-Fi.".to_string());
                            }
                            want_flyout = true;
                        }
                        ControlCommand::ConnectWifi {
                            ssid,
                            profile_name,
                            password,
                            secured,
                            auth_wpa3,
                        } => {
                            match connect_wifi(&ssid, &profile_name, password.as_deref(), secured, auth_wpa3) {
                                Ok(()) => {
                                    wifi_status_msg = Some(format!("Menyambungkan ke {ssid}..."));
                                    snap.wifi_label = read_wifi_ssid();
                                }
                                Err(err) => {
                                    wifi_status_msg = Some(err);
                                }
                            }
                            want_flyout = true;
                        }
                        ControlCommand::DisconnectWifi => {
                            disconnect_wifi();
                            snap.wifi_label = "Terputus".to_string();
                            wifi_status_msg = Some("Wi-Fi terputus.".to_string());
                            want_flyout = true;
                        }
                        ControlCommand::SetBluetoothEnabled(on) => {
                            if set_radio_state(windows::Devices::Radios::RadioKind::Bluetooth, on) {
                                snap.bluetooth_enabled = on;
                            }
                            want_flyout = true;
                        }
                        ControlCommand::SetDefaultAudioOutput(id) => {
                            if set_default_audio_output(&id) {
                                if let Some((vol, muted)) = read_system_volume() {
                                    snap.volume_pct = vol;
                                    snap.muted = muted;
                                }
                            }
                            want_flyout = true;
                        }
                        ControlCommand::ToggleMute => {
                            let next = !snap.muted;
                            if set_system_mute(next) {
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
                            let next_dark = !snap.dark_mode;
                            if set_windows_dark_mode(next_dark) {
                                snap.dark_mode = next_dark;
                            }
                        }
                        ControlCommand::OpenWifi => open_uri("ms-settings:network-wifi"),
                        ControlCommand::OpenBluetooth => open_uri("ms-settings:bluetooth"),
                        ControlCommand::OpenSound => open_uri("ms-settings:sound"),
                        ControlCommand::OpenNightLight => open_uri("ms-settings:nightlight"),
                        ControlCommand::OpenPower => open_uri("ms-settings:powersleep"),
                        ControlCommand::LockScreen => unsafe {
                            let _ = windows::Win32::System::Shutdown::LockWorkStation();
                        },
                        ControlCommand::Refresh
                        | ControlCommand::LoadFlyoutData
                        | ControlCommand::SetVolume(_)
                        | ControlCommand::SetBrightness(_) => {}
                    }
                }
                if want_flyout {
                    let mut data = build_flyout_data(enumerator.as_ref());
                    data.wifi_status_msg = wifi_status_msg;
                    snap.wifi_enabled = data.wifi_enabled;
                    snap.bluetooth_enabled = data.bluetooth_enabled;
                    if data.wifi_enabled {
                        if let Some(conn) = data.wifi_networks.iter().find(|n| n.connected) {
                            snap.wifi_label = conn.ssid.clone();
                        }
                    } else {
                        snap.wifi_label = "Mati".to_string();
                    }
                    if app_tx.send(AppEvent::FlyoutDataUpdated(data)).is_err() {
                        break;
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
                    if let Some((vol, muted)) = read_system_volume() {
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
    let (vol, muted) = read_system_volume().unwrap_or((50, false));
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
fn build_flyout_data(
    enumerator: Option<&windows::Win32::Media::Audio::IMMDeviceEnumerator>,
) -> FlyoutData {
    let (wifi_enabled, bluetooth_enabled) = read_radio_states();
    let wifi_networks = if wifi_enabled {
        scan_wifi_networks()
    } else {
        Vec::new()
    };
    let bluetooth_devices = if bluetooth_enabled {
        list_bluetooth_devices()
    } else {
        Vec::new()
    };
    let audio_outputs = list_audio_outputs(enumerator);
    FlyoutData {
        wifi_enabled,
        wifi_networks,
        wifi_status_msg: None,
        bluetooth_enabled,
        bluetooth_devices,
        audio_outputs,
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
    let mut wifi_on = true;
    let mut bt_on = false;
    let count = radios.Size().unwrap_or(0);
    for i in 0..count {
        let Ok(r) = radios.GetAt(i) else { continue };
        let Ok(kind) = r.Kind() else { continue };
        let is_on = r.State().ok() == Some(RadioState::On);
        if kind == RadioKind::WiFi {
            wifi_on = is_on;
        } else if kind == RadioKind::Bluetooth {
            bt_on = is_on;
        }
    }
    (wifi_on, bt_on)
}

#[cfg(windows)]
fn set_radio_state(kind: windows::Devices::Radios::RadioKind, on: bool) -> bool {
    use windows::Devices::Radios::{Radio, RadioAccessStatus, RadioState};

    let Ok(op) = Radio::GetRadiosAsync() else {
        return false;
    };
    let Ok(radios) = op.get() else {
        return false;
    };
    let target = if on { RadioState::On } else { RadioState::Off };
    let mut updated = false;
    let count = radios.Size().unwrap_or(0);
    for i in 0..count {
        let Ok(r) = radios.GetAt(i) else { continue };
        if r.Kind().ok() != Some(kind) {
            continue;
        }
        if let Ok(sop) = r.SetStateAsync(target) {
            if sop.get().ok() == Some(RadioAccessStatus::Allowed) {
                updated = true;
            }
        }
    }
    updated
}

#[cfg(windows)]
fn scan_wifi_networks() -> Vec<WifiNetwork> {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::NetworkManagement::WiFi::{
        WlanCloseHandle, WlanEnumInterfaces, WlanFreeMemory, WlanGetAvailableNetworkList,
        WlanOpenHandle, WlanScan, DOT11_AUTH_ALGO_WPA3, DOT11_AUTH_ALGO_WPA3_SAE,
        WLAN_AVAILABLE_NETWORK_CONNECTED, WLAN_AVAILABLE_NETWORK_HAS_PROFILE,
        WLAN_AVAILABLE_NETWORK_LIST, WLAN_INTERFACE_INFO_LIST,
    };

    unsafe {
        let mut neg_ver = 0u32;
        let mut handle = HANDLE::default();
        if WlanOpenHandle(2, None, &mut neg_ver, &mut handle) != 0 {
            return Vec::new();
        }
        let mut list_ptr: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        let mut raw = Vec::new();
        if WlanEnumInterfaces(handle, None, &mut list_ptr) == 0 && !list_ptr.is_null() {
            let count = (*list_ptr).dwNumberOfItems as usize;
            if count > 0 {
                let info = &*(*list_ptr).InterfaceInfo.as_ptr();
                let _ = WlanScan(handle, &info.InterfaceGuid, None, None, None);
                let mut net_list_ptr: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
                if WlanGetAvailableNetworkList(
                    handle,
                    &info.InterfaceGuid,
                    0,
                    None,
                    &mut net_list_ptr,
                ) == 0
                    && !net_list_ptr.is_null()
                {
                    let ncount = (*net_list_ptr).dwNumberOfItems as usize;
                    let first = (*net_list_ptr).Network.as_ptr();
                    for i in 0..ncount {
                        let n = &*first.add(i);
                        let slen = (n.dot11Ssid.uSSIDLength as usize).min(n.dot11Ssid.ucSSID.len());
                        let ssid = String::from_utf8_lossy(&n.dot11Ssid.ucSSID[..slen])
                            .trim()
                            .to_string();
                        if ssid.is_empty() {
                            continue;
                        }
                        let plen = n
                            .strProfileName
                            .iter()
                            .position(|&c| c == 0)
                            .unwrap_or(n.strProfileName.len());
                        let profile_name = String::from_utf16_lossy(&n.strProfileName[..plen])
                            .trim()
                            .to_string();
                        let auth_wpa3 = n.dot11DefaultAuthAlgorithm == DOT11_AUTH_ALGO_WPA3_SAE
                            || n.dot11DefaultAuthAlgorithm == DOT11_AUTH_ALGO_WPA3;
                        raw.push(WifiNetwork {
                            ssid,
                            profile_name,
                            signal_pct: n.wlanSignalQuality.min(100) as u8,
                            secured: n.bSecurityEnabled.as_bool(),
                            connected: (n.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED) != 0,
                            has_profile: (n.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE) != 0,
                            auth_wpa3,
                        });
                    }
                    WlanFreeMemory(net_list_ptr as *const _);
                }
            }
            WlanFreeMemory(list_ptr as *const _);
        }
        let _ = WlanCloseHandle(handle, None);
        dedup_and_sort_wifi_networks(raw)
    }
}

#[cfg(windows)]
fn connect_wifi(
    ssid: &str,
    profile_name: &str,
    password: Option<&str>,
    secured: bool,
    auth_wpa3: bool,
) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{BOOL, HANDLE};
    use windows::Win32::NetworkManagement::WiFi::{
        dot11_BSS_type_infrastructure, wlan_connection_mode_profile, WlanCloseHandle, WlanConnect,
        WlanEnumInterfaces, WlanFreeMemory, WlanOpenHandle, WlanSetProfile,
        WLAN_CONNECTION_PARAMETERS, WLAN_INTERFACE_INFO_LIST, WLAN_PROFILE_USER,
    };

    unsafe {
        let mut neg_ver = 0u32;
        let mut handle = HANDLE::default();
        if WlanOpenHandle(2, None, &mut neg_ver, &mut handle) != 0 {
            return Err("Tidak dapat mengakses layanan Wi-Fi.".to_string());
        }
        let mut list_ptr: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        let res = (|| -> Result<(), String> {
            if WlanEnumInterfaces(handle, None, &mut list_ptr) != 0 || list_ptr.is_null() {
                return Err("Adapter Wi-Fi tidak ditemukan.".to_string());
            }
            if (*list_ptr).dwNumberOfItems == 0 {
                return Err("Adapter Wi-Fi tidak tersedia.".to_string());
            }
            let guid = (*(*list_ptr).InterfaceInfo.as_ptr()).InterfaceGuid;
            let effective_profile = if password.is_some() || (!secured && profile_name.is_empty()) {
                let xml = build_wlan_profile_xml(ssid, password, auth_wpa3);
                let xml_w: Vec<u16> = xml.encode_utf16().chain(std::iter::once(0)).collect();
                let mut reason = 0u32;
                let mut err = WlanSetProfile(
                    handle,
                    &guid,
                    0,
                    PCWSTR(xml_w.as_ptr()),
                    PCWSTR::null(),
                    BOOL(1),
                    None,
                    &mut reason,
                );
                if err != 0 {
                    err = WlanSetProfile(
                        handle,
                        &guid,
                        WLAN_PROFILE_USER,
                        PCWSTR(xml_w.as_ptr()),
                        PCWSTR::null(),
                        BOOL(1),
                        None,
                        &mut reason,
                    );
                }
                if err != 0 {
                    return Err(format!("Profil Wi-Fi ditolak (kode {err})."));
                }
                ssid.to_string()
            } else if !profile_name.is_empty() {
                profile_name.to_string()
            } else {
                ssid.to_string()
            };

            let prof_w: Vec<u16> = effective_profile
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let params = WLAN_CONNECTION_PARAMETERS {
                wlanConnectionMode: wlan_connection_mode_profile,
                strProfile: PCWSTR(prof_w.as_ptr()),
                pDot11Ssid: std::ptr::null_mut(),
                pDesiredBssidList: std::ptr::null_mut(),
                dot11BssType: dot11_BSS_type_infrastructure,
                dwFlags: 0,
            };
            let cerr = WlanConnect(handle, &guid, &params, None);
            if cerr != 0 {
                return Err(format!("Gagal menyambung (kode {cerr})."));
            }
            Ok(())
        })();
        if !list_ptr.is_null() {
            WlanFreeMemory(list_ptr as *const _);
        }
        let _ = WlanCloseHandle(handle, None);
        res
    }
}

#[cfg(windows)]
fn disconnect_wifi() {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::NetworkManagement::WiFi::{
        WlanCloseHandle, WlanDisconnect, WlanEnumInterfaces, WlanFreeMemory, WlanOpenHandle,
        WLAN_INTERFACE_INFO_LIST,
    };

    unsafe {
        let mut neg_ver = 0u32;
        let mut handle = HANDLE::default();
        if WlanOpenHandle(2, None, &mut neg_ver, &mut handle) != 0 {
            return;
        }
        let mut list_ptr: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        if WlanEnumInterfaces(handle, None, &mut list_ptr) == 0 && !list_ptr.is_null() {
            if (*list_ptr).dwNumberOfItems > 0 {
                let guid = (*(*list_ptr).InterfaceInfo.as_ptr()).InterfaceGuid;
                let _ = WlanDisconnect(handle, &guid, None);
            }
            WlanFreeMemory(list_ptr as *const _);
        }
        let _ = WlanCloseHandle(handle, None);
    }
}

#[cfg(windows)]
fn list_bluetooth_devices() -> Vec<BluetoothDeviceItem> {
    use windows::Win32::Devices::Bluetooth::{
        BluetoothFindDeviceClose, BluetoothFindFirstDevice, BluetoothFindNextDevice,
        BLUETOOTH_DEVICE_INFO, BLUETOOTH_DEVICE_SEARCH_PARAMS,
    };
    use windows::Win32::Foundation::BOOL;

    let params = BLUETOOTH_DEVICE_SEARCH_PARAMS {
        dwSize: std::mem::size_of::<BLUETOOTH_DEVICE_SEARCH_PARAMS>() as u32,
        fReturnAuthenticated: BOOL(1),
        fReturnRemembered: BOOL(1),
        fReturnUnknown: BOOL(0),
        fReturnConnected: BOOL(1),
        fIssueInquiry: BOOL(0),
        cTimeoutMultiplier: 0,
        hRadio: Default::default(),
    };
    let mut info = BLUETOOTH_DEVICE_INFO {
        dwSize: std::mem::size_of::<BLUETOOTH_DEVICE_INFO>() as u32,
        ..Default::default()
    };
    let mut out = Vec::new();
    unsafe {
        let Ok(find) = BluetoothFindFirstDevice(&params, &mut info) else {
            return out;
        };
        loop {
            let nlen = info
                .szName
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(info.szName.len());
            let name = String::from_utf16_lossy(&info.szName[..nlen])
                .trim()
                .to_string();
            if !name.is_empty() {
                out.push(BluetoothDeviceItem {
                    name,
                    address: info.Address.Anonymous.ullLong,
                    connected: info.fConnected.as_bool(),
                    kind: classify_bt_device(info.ulClassofDevice),
                });
            }
            info.dwSize = std::mem::size_of::<BLUETOOTH_DEVICE_INFO>() as u32;
            if BluetoothFindNextDevice(find, &mut info).is_err() {
                break;
            }
        }
        let _ = BluetoothFindDeviceClose(find);
    }
    out.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    out
}

#[cfg(windows)]
fn list_audio_outputs(
    enumerator: Option<&windows::Win32::Media::Audio::IMMDeviceEnumerator>,
) -> Vec<AudioOutputDevice> {
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Media::Audio::{eConsole, eRender, DEVICE_STATE_ACTIVE};
    use windows::Win32::System::Com::{CoTaskMemFree, STGM_READ};

    let Some(enumerator) = enumerator else {
        return Vec::new();
    };
    unsafe {
        let default_id = enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .ok()
            .and_then(|d| {
                let pw = d.GetId().ok()?;
                let s = pw.to_string().ok();
                CoTaskMemFree(Some(pw.0 as *const _));
                s
            });
        let Ok(col) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else {
            return Vec::new();
        };
        let count = col.GetCount().unwrap_or(0);
        let mut out = Vec::new();
        for i in 0..count {
            let Ok(dev) = col.Item(i) else { continue };
            let Some(id) = dev.GetId().ok().and_then(|pw| {
                let s = pw.to_string().ok();
                CoTaskMemFree(Some(pw.0 as *const _));
                s
            }) else {
                continue;
            };
            let name = dev
                .OpenPropertyStore(STGM_READ)
                .ok()
                .and_then(|store| store.GetValue(&PKEY_Device_FriendlyName).ok())
                .map(|pv| pv.to_string())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "Output Audio".to_string());
            let is_default = default_id.as_deref() == Some(id.as_str());
            out.push(AudioOutputDevice {
                id,
                name,
                is_default,
            });
        }
        out.sort_by(|a, b| {
            b.is_default
                .cmp(&a.is_default)
                .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
        });
        out
    }
}

#[cfg(windows)]
fn set_default_audio_output(device_id: &str) -> bool {
    use windows::core::{IUnknown, Interface, GUID, HRESULT, PCWSTR};
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

    const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
    const IID_POLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);

    type SetDefaultEndpointFn =
        unsafe extern "system" fn(*mut core::ffi::c_void, PCWSTR, u32) -> HRESULT;

    unsafe {
        let Ok(unk): windows::core::Result<IUnknown> =
            CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL)
        else {
            return false;
        };
        let mut raw_ptr: *mut core::ffi::c_void = std::ptr::null_mut();
        let qhr = (Interface::vtable(&unk).QueryInterface)(
            Interface::as_raw(&unk),
            &IID_POLICY_CONFIG,
            &mut raw_ptr,
        );
        if qhr.is_err() || raw_ptr.is_null() {
            return false;
        }
        let vtable = *(raw_ptr as *const *const *const core::ffi::c_void);
        let set_default: SetDefaultEndpointFn = std::mem::transmute(*vtable.add(13));
        let id_w: Vec<u16> = device_id.encode_utf16().chain(std::iter::once(0)).collect();
        let mut ok = false;
        for role in [0u32, 1u32, 2u32] {
            if set_default(raw_ptr, PCWSTR(id_w.as_ptr()), role).is_ok() {
                ok = true;
            }
        }
        let release: unsafe extern "system" fn(*mut core::ffi::c_void) -> u32 =
            std::mem::transmute(*vtable.add(2));
        let _ = release(raw_ptr);
        ok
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
        assert_eq!(friendly_call_app_name(""), "");
    }

    #[test]
    fn xml_escape_and_wlan_profile_builder_handle_special_chars() {
        assert_eq!(xml_escape("A&B<C>\"D'"), "A&amp;B&lt;C&gt;&quot;D&apos;");
        let wpa2 = build_wlan_profile_xml("Kafe & Co", Some("p<w>"), false);
        assert!(wpa2.contains("<authentication>WPA2PSK</authentication>"));
        assert!(wpa2.contains("<name>Kafe &amp; Co</name>"));
        assert!(wpa2.contains("<keyMaterial>p&lt;w&gt;</keyMaterial>"));
        let wpa3 = build_wlan_profile_xml("Home", Some("secret123"), true);
        assert!(wpa3.contains("<authentication>WPA3SAE</authentication>"));
        let open = build_wlan_profile_xml("FreeWiFi", None, false);
        assert!(open.contains("<authentication>open</authentication>"));
        assert!(open.contains("<encryption>none</encryption>"));
    }

    #[test]
    fn dedup_and_sort_wifi_networks_prioritizes_connected_and_signal() {
        let nets = vec![
            WifiNetwork {
                ssid: "B".into(),
                profile_name: "".into(),
                signal_pct: 60,
                secured: true,
                connected: false,
                has_profile: false,
                auth_wpa3: false,
            },
            WifiNetwork {
                ssid: "B".into(),
                profile_name: "B".into(),
                signal_pct: 80,
                secured: true,
                connected: false,
                has_profile: true,
                auth_wpa3: true,
            },
            WifiNetwork {
                ssid: "A".into(),
                profile_name: "A".into(),
                signal_pct: 40,
                secured: true,
                connected: true,
                has_profile: true,
                auth_wpa3: false,
            },
            WifiNetwork {
                ssid: "  ".into(),
                profile_name: "".into(),
                signal_pct: 99,
                secured: false,
                connected: false,
                has_profile: false,
                auth_wpa3: false,
            },
        ];
        let out = dedup_and_sort_wifi_networks(nets);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].ssid, "A");
        assert!(out[0].connected);
        assert_eq!(out[1].ssid, "B");
        assert_eq!(out[1].signal_pct, 80);
        assert!(out[1].has_profile);
        assert!(out[1].auth_wpa3);
    }

    #[test]
    fn classify_bt_device_maps_major_classes() {
        assert_eq!(classify_bt_device(0x04 << 8), BtDeviceKind::Audio);
        assert_eq!(classify_bt_device(0x05 << 8), BtDeviceKind::Input);
        assert_eq!(classify_bt_device(0x02 << 8), BtDeviceKind::Phone);
        assert_eq!(classify_bt_device(0x01 << 8), BtDeviceKind::Other);
    }
}
