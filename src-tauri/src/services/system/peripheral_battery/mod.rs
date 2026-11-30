//! Demand-driven snapshots shared by all dock windows and instances.
pub(super) mod airpods;
mod compx;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

use super::{bluetooth, com, util::now_ms};
use crate::error::SvcResult;
use crate::registry::run_blocking;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    id: String,
    name: String,
    kind: &'static str,
    transport: &'static str,
    connected: Option<bool>,
    percent: Option<u8>,
    charging: Option<bool>,
    last_read_at: Option<i64>,
    stale: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    airpods: Option<airpods::Pods>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    devices: Vec<Device>,
    usb_unavailable: bool,
    bluetooth_unavailable: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadArgs {
    #[serde(default = "refresh_default")]
    refresh_secs: u64,
}

fn refresh_default() -> u64 {
    30
}

static CACHE: Mutex<Option<(Instant, u64, Snapshot)>> = Mutex::const_new(None);
static HARDWARE_GENERATION: AtomicU64 = AtomicU64::new(0);
static HARDWARE_EVENT_PENDING: AtomicBool = AtomicBool::new(false);

pub(crate) fn hardware_changed(app: &tauri::AppHandle) {
    if HARDWARE_EVENT_PENDING.swap(true, Ordering::AcqRel) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        // A USB composite device emits a burst of events. Let its HID collections settle.
        tokio::time::sleep(Duration::from_millis(300)).await;
        HARDWARE_EVENT_PENDING.store(false, Ordering::Release);
        let generation = HARDWARE_GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
        crate::events::emit(&app, "system", "peripheral_battery_changed", &generation);
    });
}

pub async fn snapshot(args: ReadArgs) -> SvcResult<Snapshot> {
    // Serialize physical scans; don't occupy blocking threads while waiting for a fresh scan.
    let mut cache = CACHE.lock().await;
    let max_age = Duration::from_secs(args.refresh_secs.clamp(10, 120));
    let generation = HARDWARE_GENERATION.load(Ordering::Acquire);
    if let Some((at, cached_generation, current)) = cache.as_ref() {
        // A little slack prevents clients in phase from repeatedly accessing hardware.
        if *cached_generation == generation
            && at.elapsed() < max_age.saturating_sub(Duration::from_secs(1))
        {
            return Ok(current.clone());
        }
    }
    let previous = cache
        .as_ref()
        .map(|(_, _, s)| s.devices.clone())
        .unwrap_or_default();
    let snapshot = run_blocking(move || Ok(scan(&previous))).await?;
    *cache = Some((Instant::now(), generation, snapshot.clone()));
    Ok(snapshot)
}

fn scan(previous: &[Device]) -> Snapshot {
    let usb = compx::scan(previous);
    let bt = com::COM.run(Duration::from_secs(8), bluetooth::devices);
    let usb_unavailable = usb.is_err();
    let bluetooth_unavailable = bt.is_err();
    let mut devices = match usb {
        Ok(devices) => reconcile_usb(devices, previous, now_ms()),
        Err(_) => previous
            .iter()
            .filter(|d| d.id.starts_with("usb:"))
            .map(|d| unavailable(d, None))
            .collect(),
    };
    match bt {
        Ok(found) => {
            let count = |model| {
                found
                    .iter()
                    .filter(|d| d.airpods_model == Some(model))
                    .count()
            };
            let a4 = (count(0x2019) == 1)
                .then(|| airpods::nearby(0x2019))
                .flatten();
            let a4anc = (count(0x201b) == 1)
                .then(|| airpods::nearby(0x201b))
                .flatten();
            devices.extend(found.into_iter().filter_map(|d| {
                let measurement = match d.airpods_model {
                    Some(0x2019) => a4,
                    Some(0x201b) => a4anc,
                    _ => None,
                };
                bluetooth_device(d, measurement)
            }));
        }
        Err(_) => devices.extend(
            previous
                .iter()
                .filter(|d| d.id.starts_with("bt:"))
                .map(|d| unavailable(d, None)),
        ),
    }
    devices.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    Snapshot {
        devices,
        usb_unavailable,
        bluetooth_unavailable,
    }
}

fn device_id(prefix: &str, identity: &[u8]) -> String {
    format!("{prefix}:{:x}", Sha256::digest(identity))
}

fn unavailable(old: &Device, connected: Option<bool>) -> Device {
    Device {
        connected,
        percent: None,
        charging: None,
        last_read_at: None,
        stale: false,
        airpods: None,
        ..old.clone()
    }
}

fn preserve_usb_reading(device: &mut Device, previous: &[Device], now: i64) {
    const RETAIN_MS: i64 = 300_000;
    if device.percent.is_some() || device.connected == Some(false) {
        return;
    }
    if let Some(last) = previous
        .iter()
        .find(|old| old.id == device.id && old.percent.is_some())
    {
        if last
            .last_read_at
            .and_then(|at| now.checked_sub(at))
            .is_some_and(|age| (0..RETAIN_MS).contains(&age))
        {
            device.percent = last.percent;
            device.last_read_at = last.last_read_at;
            device.stale = true;
        }
    }
}

fn reconcile_usb(mut current: Vec<Device>, previous: &[Device], now: i64) -> Vec<Device> {
    for device in &mut current {
        preserve_usb_reading(device, previous, now);
    }
    retain_missing_usb(current, previous)
}

fn retain_missing_usb(mut current: Vec<Device>, previous: &[Device]) -> Vec<Device> {
    let missing: Vec<_> = previous
        .iter()
        .filter(|old| {
            old.id.starts_with("usb:") && !current.iter().any(|device| device.id == old.id)
        })
        .take(16)
        .map(|old| unavailable(old, Some(false)))
        .collect();
    current.extend(missing);
    current
}

fn bluetooth_device(device: bluetooth::BtDevice, airpods: Option<airpods::Pods>) -> Option<Device> {
    let name = device.name.to_lowercase();
    let kind = match device.kind.as_str() {
        "computer" | "phone" => return None,
        "audio" => "headphones",
        _ if ["headphones", "headset", "airpods", "earbuds"]
            .iter()
            .any(|label| name.contains(label)) =>
        {
            "headphones"
        }
        _ if name.contains("controller")
            || name.contains("gamepad")
            || name.contains("dualsense") =>
        {
            "controller"
        }
        _ if name.contains("keyboard") => "keyboard",
        _ if name.contains("mouse") || name.contains("trackball") => "mouse",
        "input" => "input",
        _ if device.battery.is_some() => "other",
        _ => return None,
    };
    let identity = device
        .container
        .map(|guid| format!("{guid:?}"))
        .unwrap_or(device.id);
    if identity.is_empty() {
        return None;
    }
    Some(Device {
        id: device_id("bt", identity.as_bytes()),
        name: device.name,
        kind,
        transport: "Bluetooth",
        connected: Some(device.connected),
        percent: airpods
            .and_then(airpods::Pods::lowest_pod)
            .or(device.battery),
        charging: None,
        last_read_at: (airpods.is_some() || device.battery.is_some()).then(now_ms),
        stale: false,
        airpods,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "uses real Windows devices; no fixture or simulated percentage"]
    fn live_peripheral_snapshot() {
        let snapshot = scan(&[]);
        for device in &snapshot.devices {
            println!(
                "{} ({}) connected={:?}, percent={:?}, charging={:?}",
                device.name, device.transport, device.connected, device.percent, device.charging
            );
        }
        assert!(
            snapshot.devices.iter().any(|d| d.percent.is_some()),
            "no real battery reading"
        );
    }

    #[test]
    #[ignore = "requires an ATK A9 Ultra Max 2.0 connected by USB cable"]
    fn live_atk_cable() {
        let devices = compx::scan(&[]).expect("HID enumeration");
        let mouse = devices
            .iter()
            .find(|d| d.name == "ATK A9 Ultra Max 2.0")
            .expect("wired ATK not detected");
        assert_eq!(mouse.transport, "USB cable");
        assert_eq!(mouse.connected, Some(true));
        assert!(mouse.percent.is_some(), "no wired battery response");
        assert!(mouse.charging.is_some(), "no wired charging flag");
        println!(
            "{}: {:?}%, charging={:?}",
            mouse.name, mouse.percent, mouse.charging
        );
    }

    #[test]
    fn usb_miss_keeps_recent_level_but_not_charging() {
        let old = Device {
            id: "usb:test".into(),
            name: "Mouse".into(),
            kind: "mouse",
            transport: "USB cable",
            connected: Some(true),
            percent: Some(80),
            charging: Some(true),
            last_read_at: Some(1_000),
            stale: false,
            airpods: None,
        };
        let mut now = unavailable(&old, None);
        now.transport = "2.4 GHz USB";
        preserve_usb_reading(&mut now, std::slice::from_ref(&old), 2_000);
        assert_eq!(now.percent, Some(80));
        assert_eq!(now.charging, None);
        assert_eq!(now.connected, None);
        assert_eq!(now.last_read_at, Some(1_000));
        assert!(now.stale);
        let mut expired = unavailable(&old, None);
        preserve_usb_reading(&mut expired, &[now], 302_000);
        assert_eq!(expired.percent, None);
        assert!(!expired.stale);
    }

    #[test]
    fn replays_usb_battery_lifecycle_without_hardware() {
        // Payloads previously observed from the real cable (80%, charging) and
        // receiver (50%, not charging). Topology, timing and misses are test inputs.
        const CABLE: [u8; 17] = [8, 4, 0, 0, 0, 2, 80, 1, 16, 58, 0, 0, 0, 0, 0, 0, 172];
        const RECEIVER: [u8; 17] = [8, 4, 0, 0, 0, 2, 50, 0, 15, 159, 0, 0, 0, 0, 0, 0, 103];
        let input = |transport, bytes: Option<&[u8]>, now| {
            let reading = bytes.and_then(compx::parse_power);
            Device {
                id: "usb:fixture".into(),
                name: "Fixture mouse".into(),
                kind: "mouse",
                transport,
                connected: (transport == "USB cable" || reading.is_some()).then_some(true),
                percent: reading.map(|(level, _)| level),
                charging: reading.and_then(|(_, charging)| charging),
                last_read_at: reading.map(|_| now),
                stale: false,
                airpods: None,
            }
        };
        let assert_state = |devices: &[Device], expected| {
            assert_eq!(devices.len(), 1);
            let d = &devices[0];
            assert_eq!(d.id, "usb:fixture");
            assert_eq!(
                (d.connected, d.percent, d.charging, d.stale, d.last_read_at),
                expected
            );
        };
        let empty = reconcile_usb(vec![], &[], 0);
        assert!(empty.is_empty());
        let cable = reconcile_usb(vec![input("USB cable", Some(&CABLE), 1_000)], &empty, 1_000);
        assert_state(
            &cable,
            (Some(true), Some(80), Some(true), false, Some(1_000)),
        );
        let missed = reconcile_usb(vec![input("2.4 GHz USB", None, 2_000)], &cable, 2_000);
        assert_state(&missed, (None, Some(80), None, true, Some(1_000)));
        let recovered = reconcile_usb(
            vec![input("2.4 GHz USB", Some(&RECEIVER), 3_000)],
            &missed,
            3_000,
        );
        assert_state(
            &recovered,
            (Some(true), Some(50), Some(false), false, Some(3_000)),
        );
        let removed = reconcile_usb(vec![], &recovered, 4_000);
        assert_state(&removed, (Some(false), None, None, false, None));
        let reattached = reconcile_usb(vec![input("2.4 GHz USB", None, 5_000)], &removed, 5_000);
        assert_state(&reattached, (None, None, None, false, None));
    }

    #[test]
    fn absent_usb_receiver_does_not_keep_old_charge() {
        let old = Device {
            id: "usb:test".into(),
            name: "Test mouse".into(),
            kind: "mouse",
            transport: "2.4 GHz USB",
            connected: Some(true),
            percent: Some(50),
            charging: Some(false),
            last_read_at: Some(1_000),
            stale: false,
            airpods: None,
        };
        let result = retain_missing_usb(vec![], &[old]);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].connected, Some(false));
        assert_eq!(result[0].percent, None);
        assert_eq!(result[0].charging, None);
    }
}
