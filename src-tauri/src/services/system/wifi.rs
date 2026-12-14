//! Wi-Fi networks in range, and joining or leaving one, through the Native Wifi API (wlanapi).
//! One-shot calls from the Quick Toggles card; nothing here runs on its own.
//!
//! Windows 11 24H2 and later answer "access denied" to the network list while location services
//! (or desktop apps' access to location) are off; that reaches the UI as `denied`, and the card
//! points at the Location page. A password is used once, to write the Windows profile for the
//! network, and is never logged or kept here.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use windows::core::{GUID, HSTRING, PCWSTR};
use windows::Security::Authorization::AppCapabilityAccess::{AppCapability, AppCapabilityAccessStatus};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_NOT_FOUND, ERROR_SUCCESS, HANDLE};
use windows::Win32::NetworkManagement::WiFi::{
    dot11_BSS_type_any, wlan_connection_mode_profile, wlan_interface_state_connected, wlan_interface_state_disconnected,
    wlan_intf_opcode_current_connection, WlanCloseHandle, WlanConnect, WlanDeleteProfile, WlanDisconnect, WlanEnumInterfaces,
    WlanFreeMemory, WlanGetAvailableNetworkList, WlanOpenHandle, WlanQueryInterface, WlanScan, WlanSetProfile, DOT11_AUTH_ALGORITHM,
    DOT11_AUTH_ALGO_80211_OPEN, DOT11_AUTH_ALGO_OWE, DOT11_AUTH_ALGO_RSNA, DOT11_AUTH_ALGO_RSNA_PSK, DOT11_AUTH_ALGO_WPA,
    DOT11_AUTH_ALGO_WPA3, DOT11_AUTH_ALGO_WPA3_ENT, DOT11_AUTH_ALGO_WPA3_SAE, DOT11_AUTH_ALGO_WPA_PSK, DOT11_CIPHER_ALGORITHM,
    DOT11_CIPHER_ALGO_TKIP, WLAN_AVAILABLE_NETWORK, WLAN_AVAILABLE_NETWORK_CONNECTED, WLAN_AVAILABLE_NETWORK_HAS_PROFILE,
    WLAN_AVAILABLE_NETWORK_LIST, WLAN_CONNECTION_ATTRIBUTES, WLAN_CONNECTION_PARAMETERS, WLAN_INTERFACE_INFO, WLAN_INTERFACE_INFO_LIST,
    WLAN_PROFILE_USER,
};

use crate::error::{SvcError, SvcResult};

/// How long a join may take before it counts as failed.
const JOIN_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WifiNetwork {
    pub ssid: String,
    /// 0-100.
    pub signal: u32,
    pub secured: bool,
    /// "open", "owe", "wpa", "wpa2", "wpa3", "enterprise" or "other".
    pub security: String,
    /// Windows has a profile for it: joining needs no password.
    pub known: bool,
    pub connected: bool,
    /// False where joining takes more than a password (enterprise sign-in, WEP): the card sends
    /// the user to Windows' own list for those, unless a profile exists already.
    pub can_join: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListArgs {
    /// Ask the adapter to look again; the fresh results show in a list read a few seconds later.
    #[serde(default)]
    pub scan: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinArgs {
    pub ssid: String,
    #[serde(default)]
    pub password: Option<String>,
}

struct Client(HANDLE);

impl Drop for Client {
    fn drop(&mut self) {
        unsafe {
            WlanCloseHandle(self.0, None);
        }
    }
}

fn fail(code: u32, what: &str) -> SvcError {
    if code == ERROR_ACCESS_DENIED.0 {
        SvcError::Denied("Windows shows Wi-Fi networks only while location is on (Settings > Privacy & security > Location)".into())
    } else {
        SvcError::Internal(format!("{what} failed (error {code})"))
    }
}

fn open() -> SvcResult<Client> {
    let mut version: u32 = 0;
    let mut handle = HANDLE::default();
    let code = unsafe { WlanOpenHandle(2, None, &mut version, &mut handle) };
    if code != ERROR_SUCCESS.0 {
        return Err(SvcError::Unsupported("Wi-Fi is not available on this PC".into()));
    }
    Ok(Client(handle))
}

/// The first Wi-Fi adapter.
fn adapter(client: &Client) -> SvcResult<GUID> {
    let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
    let code = unsafe { WlanEnumInterfaces(client.0, None, &mut list) };
    if code != ERROR_SUCCESS.0 || list.is_null() {
        return Err(fail(code, "listing Wi-Fi adapters"));
    }
    let guid = unsafe {
        let count = (*list).dwNumberOfItems as usize;
        let items: &[WLAN_INTERFACE_INFO] = std::slice::from_raw_parts((*list).InterfaceInfo.as_ptr(), count);
        let first = items.first().map(|i| i.InterfaceGuid);
        WlanFreeMemory(list as *const core::ffi::c_void);
        first
    };
    guid.ok_or_else(|| SvcError::Unsupported("No Wi-Fi adapter on this PC".into()))
}

/// What the list says about one network, with the bytes a profile needs.
#[derive(Clone, Debug)]
struct Seen {
    ssid: Vec<u8>,
    profile: String,
    signal: u32,
    secured: bool,
    auth: i32,
    cipher: i32,
    known: bool,
    connected: bool,
}

fn security_of(secured: bool, auth: DOT11_AUTH_ALGORITHM) -> &'static str {
    if !secured && auth == DOT11_AUTH_ALGO_80211_OPEN {
        "open"
    } else if auth == DOT11_AUTH_ALGO_OWE {
        "owe"
    } else if auth == DOT11_AUTH_ALGO_WPA_PSK {
        "wpa"
    } else if auth == DOT11_AUTH_ALGO_RSNA_PSK {
        "wpa2"
    } else if auth == DOT11_AUTH_ALGO_WPA3_SAE {
        "wpa3"
    } else if auth == DOT11_AUTH_ALGO_WPA || auth == DOT11_AUTH_ALGO_RSNA || auth == DOT11_AUTH_ALGO_WPA3 || auth == DOT11_AUTH_ALGO_WPA3_ENT {
        "enterprise"
    } else {
        "other"
    }
}

fn seen(client: &Client, guid: &GUID) -> SvcResult<Vec<Seen>> {
    let mut list: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
    let code = unsafe { WlanGetAvailableNetworkList(client.0, guid, 0, None, &mut list) };
    if code != ERROR_SUCCESS.0 || list.is_null() {
        return Err(fail(code, "reading the Wi-Fi networks"));
    }
    let mut out = Vec::new();
    unsafe {
        let count = (*list).dwNumberOfItems as usize;
        let items: &[WLAN_AVAILABLE_NETWORK] = std::slice::from_raw_parts((*list).Network.as_ptr(), count);
        for n in items {
            let len = (n.dot11Ssid.uSSIDLength as usize).min(32);
            if len == 0 {
                continue; // a hidden network
            }
            out.push(Seen {
                ssid: n.dot11Ssid.ucSSID[..len].to_vec(),
                profile: super::util::from_wide(&n.strProfileName),
                signal: n.wlanSignalQuality.min(100),
                secured: n.bSecurityEnabled.as_bool(),
                auth: n.dot11DefaultAuthAlgorithm.0,
                cipher: n.dot11DefaultCipherAlgorithm.0,
                known: n.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0,
                connected: n.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
            });
        }
        WlanFreeMemory(list as *const core::ffi::c_void);
    }
    Ok(out)
}

/// One row per network name: Windows lists a network once per profile and once without.
fn merge(list: &[Seen]) -> Vec<WifiNetwork> {
    let mut out: Vec<WifiNetwork> = Vec::new();
    for s in list {
        let ssid = String::from_utf8_lossy(&s.ssid).to_string();
        let security = security_of(s.secured, DOT11_AUTH_ALGORITHM(s.auth));
        match out.iter_mut().find(|n| n.ssid == ssid) {
            Some(n) => {
                n.signal = n.signal.max(s.signal);
                n.known = n.known || s.known;
                n.connected = n.connected || s.connected;
                n.can_join = n.can_join || s.known;
            }
            None => out.push(WifiNetwork {
                ssid,
                signal: s.signal,
                secured: s.secured,
                security: security.to_string(),
                known: s.known,
                connected: s.connected,
                can_join: s.known || matches!(security, "open" | "owe" | "wpa" | "wpa2" | "wpa3"),
            }),
        }
    }
    out.sort_by(|a, b| b.connected.cmp(&a.connected).then(b.signal.cmp(&a.signal)).then(a.ssid.to_lowercase().cmp(&b.ssid.to_lowercase())));
    out
}

pub fn networks(args: ListArgs) -> SvcResult<Vec<WifiNetwork>> {
    let client = open()?;
    let guid = adapter(&client)?;
    if args.scan {
        // Best effort: an adapter that is busy answers with an error and the cached list stands.
        unsafe {
            WlanScan(client.0, &guid, None, None, None);
        }
    }
    Ok(merge(&seen(&client, &guid)?))
}

fn xml_text(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// The Windows profile for a network that needs at most a passphrase.
fn profile_xml(ssid: &[u8], security: &str, cipher: DOT11_CIPHER_ALGORITHM, password: Option<&str>) -> SvcResult<String> {
    let name = xml_text(&String::from_utf8_lossy(ssid));
    let hex: String = ssid.iter().map(|b| format!("{b:02X}")).collect();
    let (auth, encryption, keyed) = match security {
        "open" => ("open", "none", false),
        "owe" => ("OWE", "AES", false),
        "wpa" => ("WPAPSK", if cipher == DOT11_CIPHER_ALGO_TKIP { "TKIP" } else { "AES" }, true),
        "wpa2" => ("WPA2PSK", if cipher == DOT11_CIPHER_ALGO_TKIP { "TKIP" } else { "AES" }, true),
        "wpa3" => ("WPA3SAE", "AES", true),
        _ => return Err(SvcError::Unsupported("This network needs more than a password: join it from Windows".into())),
    };
    let key = if keyed {
        let pw = password.unwrap_or("");
        let hex_key = pw.len() == 64 && pw.chars().all(|c| c.is_ascii_hexdigit());
        if !hex_key && !(8..=63).contains(&pw.chars().count()) {
            return Err(SvcError::bad_args("A Wi-Fi password has 8 to 63 characters"));
        }
        // WPA3 takes a passphrase only.
        let kind = if hex_key && security != "wpa3" { "networkKey" } else { "passPhrase" };
        format!("<sharedKey><keyType>{kind}</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>", xml_text(pw))
    } else {
        String::new()
    };
    // Networks with a password reconnect on their own, as with Windows' "Connect automatically".
    let mode = if keyed { "auto" } else { "manual" };
    Ok(format!(
        "<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\"><name>{name}</name>\
<SSIDConfig><SSID><hex>{hex}</hex><name>{name}</name></SSID></SSIDConfig><connectionType>ESS</connectionType>\
<connectionMode>{mode}</connectionMode><MSM><security><authEncryption><authentication>{auth}</authentication>\
<encryption>{encryption}</encryption><useOneX>false</useOneX></authEncryption>{key}</security></MSM></WLANProfile>"
    ))
}

/// The network the adapter is connected to, if any.
fn current(client: &Client, guid: &GUID) -> Option<(bool, Vec<u8>)> {
    let mut size: u32 = 0;
    let mut data: *mut core::ffi::c_void = std::ptr::null_mut();
    let code = unsafe { WlanQueryInterface(client.0, guid, wlan_intf_opcode_current_connection, None, &mut size, &mut data, None) };
    if code != ERROR_SUCCESS.0 || data.is_null() || (size as usize) < std::mem::size_of::<WLAN_CONNECTION_ATTRIBUTES>() {
        if !data.is_null() {
            unsafe { WlanFreeMemory(data) };
        }
        return None;
    }
    let out = unsafe {
        let a = &*(data as *const WLAN_CONNECTION_ATTRIBUTES);
        let len = (a.wlanAssociationAttributes.dot11Ssid.uSSIDLength as usize).min(32);
        let state = a.isState;
        let ssid = a.wlanAssociationAttributes.dot11Ssid.ucSSID[..len].to_vec();
        WlanFreeMemory(data);
        (state == wlan_interface_state_connected, ssid, state == wlan_interface_state_disconnected)
    };
    if out.2 {
        return None;
    }
    Some((out.0, out.1))
}

/// Joins `ssid`: with its Windows profile when there is one, otherwise with a new profile (open
/// networks, or `password`). A profile written here is removed again when the join fails, so a
/// wrong password leaves nothing behind.
pub fn join(args: JoinArgs) -> SvcResult<()> {
    let client = open()?;
    let guid = adapter(&client)?;
    let list = seen(&client, &guid)?;
    let wanted = args.ssid.as_bytes();
    let known = list.iter().find(|s| s.ssid == wanted && s.known && !s.profile.is_empty());
    let any = list.iter().find(|s| s.ssid == wanted).ok_or_else(|| SvcError::NotFound("That network is no longer in range".into()))?;
    let (profile, created) = match known {
        Some(s) => (s.profile.clone(), false),
        None => {
            let security = security_of(any.secured, DOT11_AUTH_ALGORITHM(any.auth));
            let xml = profile_xml(&any.ssid, security, DOT11_CIPHER_ALGORITHM(any.cipher), args.password.as_deref())?;
            let xml = HSTRING::from(xml);
            let mut reason: u32 = 0;
            // For all users, as Windows' own list does; for this user where that is not allowed.
            let mut code = unsafe { WlanSetProfile(client.0, &guid, 0, &xml, PCWSTR::null(), true, None, &mut reason) };
            if code == ERROR_ACCESS_DENIED.0 {
                code = unsafe { WlanSetProfile(client.0, &guid, WLAN_PROFILE_USER, &xml, PCWSTR::null(), true, None, &mut reason) };
            }
            if code != ERROR_SUCCESS.0 {
                return Err(SvcError::Internal(format!("Windows did not accept the network profile (error {code}, reason {reason})")));
            }
            (String::from_utf8_lossy(&any.ssid).to_string(), true)
        }
    };
    let name = HSTRING::from(profile.as_str());
    let params = WLAN_CONNECTION_PARAMETERS {
        wlanConnectionMode: wlan_connection_mode_profile,
        strProfile: PCWSTR(name.as_ptr()),
        pDot11Ssid: std::ptr::null_mut(),
        pDesiredBssidList: std::ptr::null_mut(),
        dot11BssType: dot11_BSS_type_any,
        dwFlags: 0,
    };
    let code = unsafe { WlanConnect(client.0, &guid, &params, None) };
    let mut joined = false;
    if code == ERROR_SUCCESS.0 {
        // The join runs in the background: wait for the adapter to be on that network. Once it
        // has started and the adapter is idle again, it has failed.
        let started = Instant::now();
        let mut busy = false;
        while started.elapsed() < JOIN_TIMEOUT {
            std::thread::sleep(Duration::from_millis(250));
            match current(&client, &guid) {
                Some((true, ssid)) if ssid == wanted => {
                    joined = true;
                    break;
                }
                Some(_) => busy = true,
                None if busy && started.elapsed() > Duration::from_secs(2) => break,
                None => {}
            }
        }
    }
    if joined {
        return Ok(());
    }
    if created {
        unsafe {
            WlanDeleteProfile(client.0, &guid, &name, None);
        }
    }
    if code != ERROR_SUCCESS.0 {
        return Err(fail(code, "joining the network"));
    }
    if created && any.secured {
        Err(SvcError::Denied("Could not join. Check the password and try again.".into()))
    } else {
        Err(SvcError::Timeout("Could not join that network".into()))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccessArgs {
    /// Show Windows' own consent prompt when the answer is not known yet.
    #[serde(default)]
    pub ask: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct WifiAccess {
    pub allowed: bool,
    /// "allowed", "ask" (Windows would ask the user), "denied" (the user said no) or "off"
    /// (location is off for the whole PC, or by policy).
    pub status: String,
}

fn access_name(s: AppCapabilityAccessStatus) -> &'static str {
    if s == AppCapabilityAccessStatus::Allowed {
        "allowed"
    } else if s == AppCapabilityAccessStatus::UserPromptRequired {
        "ask"
    } else if s == AppCapabilityAccessStatus::DeniedByUser {
        "denied"
    } else {
        "off"
    }
}

/// Whether Windows lets this app see Wi-Fi networks (the "wifiControl" capability, which follows
/// the location settings), asking the user through Windows' own prompt when `ask` is set. The
/// prompt waits for the user, so this runs on a thread of its own, not the shared COM worker.
pub fn access(args: AccessArgs) -> SvcResult<WifiAccess> {
    let (tx, rx) = std::sync::mpsc::channel::<SvcResult<AppCapabilityAccessStatus>>();
    std::thread::spawn(move || {
        let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        let run = || -> SvcResult<AppCapabilityAccessStatus> {
            let capability = AppCapability::Create(&HSTRING::from("wifiControl"))?;
            let status = capability.CheckAccess()?;
            if args.ask && status == AppCapabilityAccessStatus::UserPromptRequired {
                return Ok(capability.RequestAccessAsync()?.join()?);
            }
            Ok(status)
        };
        let _ = tx.send(run());
        if initialized {
            unsafe { CoUninitialize() };
        }
    });
    let status = match rx.recv_timeout(Duration::from_secs(120)) {
        Ok(r) => r?,
        Err(_) => return Err(SvcError::Timeout("Windows did not answer about Wi-Fi access".into())),
    };
    Ok(WifiAccess { allowed: status == AppCapabilityAccessStatus::Allowed, status: access_name(status).to_string() })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgetArgs {
    pub ssid: String,
}

/// Removes Windows' profile for `ssid` (its saved password); a network in use is left first.
pub fn forget(args: ForgetArgs) -> SvcResult<()> {
    let client = open()?;
    let guid = adapter(&client)?;
    // The profile usually carries the network's name, but not always ("Home 2").
    let profile = seen(&client, &guid)
        .ok()
        .and_then(|list| list.into_iter().find(|s| s.known && !s.profile.is_empty() && s.ssid == args.ssid.as_bytes()).map(|s| s.profile))
        .unwrap_or_else(|| args.ssid.clone());
    let name = HSTRING::from(profile.as_str());
    let code = unsafe { WlanDeleteProfile(client.0, &guid, &name, None) };
    if code == ERROR_NOT_FOUND.0 {
        return Err(SvcError::NotFound("Windows has no saved profile for that network".into()));
    }
    if code != ERROR_SUCCESS.0 {
        return Err(fail(code, "forgetting the network"));
    }
    Ok(())
}

pub fn leave() -> SvcResult<()> {
    let client = open()?;
    let guid = adapter(&client)?;
    let code = unsafe { WlanDisconnect(client.0, &guid, None) };
    if code != ERROR_SUCCESS.0 {
        return Err(fail(code, "disconnecting"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(ssid: &str, signal: u32, auth: DOT11_AUTH_ALGORITHM, known: bool, connected: bool) -> Seen {
        Seen {
            ssid: ssid.as_bytes().to_vec(),
            profile: if known { ssid.to_string() } else { String::new() },
            signal,
            secured: auth != DOT11_AUTH_ALGO_80211_OPEN,
            auth: auth.0,
            cipher: 4,
            known,
            connected,
        }
    }

    #[test]
    fn one_row_per_network_connected_first_then_by_signal() {
        let rows = merge(&[
            one("Cafe", 80, DOT11_AUTH_ALGO_80211_OPEN, false, false),
            one("Home", 60, DOT11_AUTH_ALGO_RSNA_PSK, true, true),
            one("Home", 62, DOT11_AUTH_ALGO_RSNA_PSK, false, false),
            one("Office", 90, DOT11_AUTH_ALGO_RSNA, false, false),
        ]);
        assert_eq!(rows.iter().map(|r| r.ssid.as_str()).collect::<Vec<_>>(), ["Home", "Office", "Cafe"]);
        assert!(rows[0].known && rows[0].connected && rows[0].can_join && rows[0].signal == 62);
        // Enterprise sign-in is Windows' business; an open network needs nothing.
        assert!(!rows[1].can_join && rows[1].security == "enterprise");
        assert!(rows[2].can_join && !rows[2].secured && rows[2].security == "open");
    }

    #[test]
    fn profiles_escape_names_and_check_the_password() {
        let xml = profile_xml(b"Tom & Co <5G>", "wpa2", DOT11_CIPHER_ALGORITHM(4), Some("p<ss>word&1")).unwrap();
        assert!(xml.contains("<name>Tom &amp; Co &lt;5G&gt;</name>"));
        assert!(xml.contains("<hex>546F6D202620436F203C35473E</hex>"));
        assert!(xml.contains("<authentication>WPA2PSK</authentication><encryption>AES</encryption>"));
        assert!(xml.contains("<keyType>passPhrase</keyType>") && xml.contains("<keyMaterial>p&lt;ss&gt;word&amp;1</keyMaterial>"));
        assert!(profile_xml(b"Home", "wpa2", DOT11_CIPHER_ALGORITHM(4), Some("short")).is_err());
        assert!(profile_xml(b"Home", "wpa3", DOT11_CIPHER_ALGORITHM(4), None).is_err());
        let open = profile_xml(b"Cafe", "open", DOT11_CIPHER_ALGORITHM(0), None).unwrap();
        assert!(open.contains("<authentication>open</authentication><encryption>none</encryption>") && !open.contains("sharedKey"));
        assert!(profile_xml(b"Office", "enterprise", DOT11_CIPHER_ALGORITHM(4), Some("whatever1")).is_err());
    }
}
