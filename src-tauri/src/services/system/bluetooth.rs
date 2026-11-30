//! Paired Bluetooth devices, whether each is connected, and its battery where Windows knows it
//! (the level Settings shows, DEVPKEY_Bluetooth_Battery). Call from the COM worker; slow-ish
//! (a few hundred ms with several devices), so the UI asks only while the card is open.

use serde::Serialize;
use windows::core::{Interface, GUID, HSTRING};
use windows::Devices::Bluetooth::{BluetoothDevice, BluetoothLEDevice};
use windows::Devices::Enumeration::{DeviceInformation, DeviceInformationKind};
use windows::Foundation::IReference;
use windows_collections::IIterable;

use crate::error::SvcResult;

const IS_CONNECTED: &str = "System.Devices.Aep.IsConnected";
const CONTAINER: &str = "System.Devices.Aep.ContainerId";
const MAJOR_CLASS: &str = "System.Devices.Aep.Bluetooth.Cod.Major";
const BATTERY: &str = "{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2";

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct BtDevice {
    pub id: String,
    #[serde(skip)]
    pub container: Option<GUID>,
    #[serde(skip)]
    pub airpods_model: Option<u16>,
    pub name: String,
    pub connected: bool,
    /// 0-100 when the device reports it.
    pub battery: Option<u8>,
    /// "audio", "input", "phone", "computer" or "other".
    pub kind: String,
}

fn props(names: &[&str]) -> IIterable<HSTRING> {
    let list: Vec<HSTRING> = names.iter().map(|n| HSTRING::from(*n)).collect();
    IIterable::<HSTRING>::from(list)
}

fn prop_bool(info: &DeviceInformation, name: &str) -> Option<bool> {
    let value = info.Properties().ok()?.Lookup(&HSTRING::from(name)).ok()?;
    value.cast::<IReference<bool>>().ok()?.Value().ok()
}

fn prop_u32(info: &DeviceInformation, name: &str) -> Option<u32> {
    let value = info.Properties().ok()?.Lookup(&HSTRING::from(name)).ok()?;
    value.cast::<IReference<u32>>().ok()?.Value().ok()
}

fn prop_u8(info: &DeviceInformation, name: &str) -> Option<u8> {
    let value = info.Properties().ok()?.Lookup(&HSTRING::from(name)).ok()?;
    value.cast::<IReference<u8>>().ok()?.Value().ok()
}

fn prop_guid(info: &DeviceInformation, name: &str) -> Option<GUID> {
    let value = info.Properties().ok()?.Lookup(&HSTRING::from(name)).ok()?;
    value.cast::<IReference<GUID>>().ok()?.Value().ok()
}

fn battery_details(container: &GUID) -> Option<(Option<u8>, Option<u16>)> {
    let aqs = HSTRING::from(format!("System.Devices.ContainerId:=\"{{{container:?}}}\""));
    let nodes = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(&aqs, &props(&[BATTERY]), DeviceInformationKind::Device)
        .ok()?.join().ok()?;
    let mut battery = None;
    let mut airpods = None;
    for i in 0..nodes.Size().ok()? {
        if let Ok(node) = nodes.GetAt(i) {
            battery = battery.or_else(|| prop_u8(&node, BATTERY).filter(|level| *level <= 100));
            if airpods.is_none() {
                let id = node.Id().map(|id| id.to_string().to_ascii_uppercase()).unwrap_or_default();
                airpods = [("VID&0001004C_PID&2019", 0x2019), ("VID&0001004C_PID&201B", 0x201b)]
                    .into_iter().find(|(part, _)| id.contains(part)).map(|(_, model)| model);
            }
        }
    }
    Some((battery, airpods))
}

fn kind_of(major: Option<u32>) -> &'static str {
    match major {
        Some(1) => "computer",
        Some(2) => "phone",
        Some(4) => "audio",
        Some(5) => "input",
        _ => "other",
    }
}

pub fn devices() -> SvcResult<Vec<BtDevice>> {
    // The platform selectors include the no-inquiry filter. A hand-built paired AEP
    // filter can trigger an active Bluetooth discovery and block the shared COM worker.
    let classic = BluetoothDevice::GetDeviceSelectorFromPairingState(true)?;
    let low_energy = BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)?;
    let aqs = HSTRING::from(format!("({classic}) OR ({low_energy})"));
    let found = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(
        &aqs,
        &props(&[IS_CONNECTED, CONTAINER, MAJOR_CLASS]),
        DeviceInformationKind::AssociationEndpoint,
    )?
    .join()?;
    // A dual-mode device shows up once per protocol: merge them by container.
    let mut merged: Vec<(Option<GUID>, BtDevice)> = Vec::new();
    for i in 0..found.Size()? {
        let info = match found.GetAt(i) {
            Ok(d) => d,
            Err(_) => continue,
        };
        if !info.Pairing().and_then(|p| p.IsPaired()).unwrap_or(false) {
            continue;
        }
        let name = info.Name().map(|n| n.to_string()).unwrap_or_default();
        if name.trim().is_empty() {
            continue;
        }
        let connected = prop_bool(&info, IS_CONNECTED).unwrap_or(false);
        let container = prop_guid(&info, CONTAINER);
        let kind = kind_of(prop_u32(&info, MAJOR_CLASS));
        let existing = merged.iter_mut().find(|(c, d)| (container.is_some() && *c == container) || (container.is_none() && d.name == name));
        match existing {
            Some((_, d)) => {
                d.connected = d.connected || connected;
                if d.kind == "other" {
                    d.kind = kind.to_string();
                }
            }
            None => merged.push((
                container,
                BtDevice {
                    id: info.Id().map(|s| s.to_string()).unwrap_or_default(),
                    container,
                    airpods_model: None,
                    name,
                    connected,
                    battery: None,
                    kind: kind.to_string(),
                },
            )),
        }
    }
    let mut out = Vec::new();
    for (container, mut d) in merged {
        if d.connected || d.name.to_ascii_lowercase().contains("airpods") {
            if let Some((battery, model)) = container.as_ref().and_then(battery_details) {
                if d.connected { d.battery = battery; }
                d.airpods_model = model;
            }
        }
        out.push(d);
    }
    out.sort_by(|a, b| b.connected.cmp(&a.connected).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    #[test]
    #[ignore = "requires a Windows Bluetooth adapter"]
    fn live_bluetooth_enumeration() {
        let result = super::super::com::COM.run(Duration::from_secs(3), super::devices);
        assert!(result.is_ok(), "{result:?}");
        for device in result.unwrap() {
            println!("{}: connected={}, percent={:?}", device.name, device.connected, device.battery);
        }
    }
}
