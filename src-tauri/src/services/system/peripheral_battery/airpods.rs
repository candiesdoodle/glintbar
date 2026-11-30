//! Approximate AirPods 4 battery from public Apple proximity advertisements.
//! No pairing, connection, decrypted payloads, or saved advertising addresses.
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::AppHandle;
use windows::Devices::Bluetooth::Advertisement::{
    BluetoothLEAdvertisementReceivedEventArgs, BluetoothLEAdvertisementWatcher,
    BluetoothLEScanningMode,
};
use windows::Foundation::TypedEventHandler;
use windows::Storage::Streams::DataReader;

const TOPIC: &str = "system/peripheral_battery_changed";
const WINDOW: Duration = Duration::from_secs(12);
const CASE_WINDOW: Duration = Duration::from_secs(120);
static WATCHER: Mutex<Option<(BluetoothLEAdvertisementWatcher, i64)>> = Mutex::new(None);
static OBSERVATIONS: Mutex<Option<Observations>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub(super) struct Pods {
    pub left: Option<u8>,
    pub right: Option<u8>,
    pub case: Option<u8>,
}

impl Pods {
    pub fn lowest_pod(self) -> Option<u8> {
        self.left.into_iter().chain(self.right).min()
    }
}

fn parse(frame: &[u8]) -> Option<Pods> {
    // Protocol observations: Apple Continuity 07/19; independently implemented.
    if frame.len() != 27
        || frame[..3] != [7, 25, 1]
        || !matches!(frame[3..5], [0x19, 0x20] | [0x1b, 0x20])
    {
        return None;
    }
    let level = |v: u8| (v <= 10).then(|| v * 10);
    let (a, b) = (frame[6] & 15, frame[6] >> 4);
    let (l, r) = if frame[5] & 0x20 != 0 { (a, b) } else { (b, a) };
    let case = level(frame[7] & 15);
    // This exact placeholder was seen while the headset was not broadcasting valid battery data.
    if l == 0 && r == 0 && case.is_none() {
        return None;
    }
    let reading = Pods {
        left: level(l),
        right: level(r),
        case,
    };
    (reading.lowest_pod().is_some() || case.is_some()).then_some(reading)
}

#[derive(Default)]
struct Observations {
    seen: HashMap<(u16, u64), Observation>,
    // Do not silently pick one pair if the bounded table overflowed.
    saturated_at: Option<Instant>,
    published: [Option<Pods>; 2],
}

struct Observation {
    at: Instant,
    pods: Pods,
    case: Option<(Instant, u8)>,
}

impl Observations {
    fn observe(&mut self, model: u16, address: u64, now: Instant, reading: Pods) {
        self.seen.retain(|_, entry| {
            now.saturating_duration_since(entry.at) < WINDOW
                || entry
                    .case
                    .is_some_and(|(at, _)| now.saturating_duration_since(at) < CASE_WINDOW)
        });
        let key = (model, address);
        if self.seen.len() >= 8 && !self.seen.contains_key(&key) {
            self.saturated_at = Some(now);
            return;
        }
        let case = reading
            .case
            .map(|level| (now, level))
            .or_else(|| self.seen.get(&key).and_then(|entry| entry.case));
        self.seen.insert(
            key,
            Observation {
                at: now,
                pods: reading,
                case,
            },
        );
    }

    fn unique(&self, model: u16, now: Instant) -> Option<Pods> {
        if self
            .saturated_at
            .is_some_and(|at| now.saturating_duration_since(at) < WINDOW)
        {
            return None;
        }
        let mut current = self.seen.iter().filter(|((m, _), entry)| {
            *m == model && now.saturating_duration_since(entry.at) < WINDOW
        });
        let (_, entry) = current.next()?;
        if current.next().is_some() {
            return None;
        }
        let case = entry
            .case
            .filter(|(at, _)| now.saturating_duration_since(*at) < CASE_WINDOW)
            .map(|(_, level)| level);
        Some(Pods { case, ..entry.pods })
    }
}

pub(super) fn nearby(model: u16) -> Option<Pods> {
    OBSERVATIONS
        .lock()
        .ok()?
        .as_ref()?
        .unique(model, Instant::now())
}

fn receive(
    app: &AppHandle,
    generation: u64,
    args: &BluetoothLEAdvertisementReceivedEventArgs,
) -> windows::core::Result<()> {
    if !crate::subscriptions::is_current(TOPIC, generation) {
        return Ok(());
    }
    for m in args.Advertisement()?.ManufacturerData()? {
        if m.CompanyId()? != 0x004c {
            continue;
        }
        let data = m.Data()?;
        let len = data.Length()? as usize;
        if !(27..=255).contains(&len) {
            continue;
        }
        let mut bytes = [0; 255];
        DataReader::FromBuffer(&data)?.ReadBytes(&mut bytes[..len])?;
        let mut payload = &bytes[..len];
        while payload.len() >= 2 {
            let n = usize::from(payload[1]) + 2;
            let Some(frame) = payload.get(..n) else { break };
            payload = &payload[n..];
            if let Some(reading) = parse(frame) {
                let model = u16::from_le_bytes([frame[3], frame[4]]);
                let address = args.BluetoothAddress()?;
                let now = Instant::now();
                let changed = if let Ok(mut guard) = OBSERVATIONS.lock() {
                    let state = guard.get_or_insert_with(Observations::default);
                    state.observe(model, address, now, reading);
                    let next = [state.unique(0x2019, now), state.unique(0x201b, now)];
                    let changed = state.published != next;
                    state.published = next;
                    changed
                } else {
                    false
                };
                if changed {
                    super::hardware_changed(app);
                }
            }
        }
    }
    Ok(())
}

pub(in crate::services::system) fn start(app: AppHandle, generation: u64) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if !crate::subscriptions::is_current(TOPIC, generation) {
            return;
        }
        let Ok(mut slot) = WATCHER.lock() else { return };
        if let Some((old, token)) = slot.take() {
            let _ = old.RemoveReceived(token);
            let _ = old.Stop();
        }
        if let Ok(mut state) = OBSERVATIONS.lock() {
            *state = None;
        }
        let result = (|| -> windows::core::Result<_> {
            let watcher = BluetoothLEAdvertisementWatcher::new()?;
            watcher.SetScanningMode(BluetoothLEScanningMode::Passive)?;
            let handler = TypedEventHandler::<
                BluetoothLEAdvertisementWatcher,
                BluetoothLEAdvertisementReceivedEventArgs,
            >::new(move |_, args| {
                if let Some(args) = args.as_ref() {
                    let _ = receive(&handle, generation, args);
                }
                Ok(())
            });
            let token = watcher.Received(&handler)?;
            watcher.Start()?;
            Ok((watcher, token))
        })();
        if let Ok(pair) = result {
            *slot = Some(pair);
        }
    });
}

pub(in crate::services::system) fn stop(app: AppHandle) {
    let _ = app.run_on_main_thread(|| {
        if crate::subscriptions::is_active(TOPIC) {
            return;
        }
        if let Ok(mut slot) = WATCHER.lock() {
            if let Some((watcher, token)) = slot.take() {
                let _ = watcher.RemoveReceived(token);
                let _ = watcher.Stop();
            }
        }
        if let Ok(mut state) = OBSERVATIONS.lock() {
            *state = None;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decodes_observed_airpods4_header_and_does_not_invent_values() {
        let mut frame = [0; 27];
        frame[..10].copy_from_slice(&[7, 25, 1, 0x19, 0x20, 0x75, 0x33, 0xf2, 0x52, 0]);
        assert_eq!(
            parse(&frame),
            Some(Pods {
                left: Some(30),
                right: Some(30),
                case: Some(20)
            })
        );
        frame[6] = 0;
        frame[7] = 0x8f;
        assert_eq!(parse(&frame), None);
    }
    #[test]
    fn does_not_choose_between_nearby_advertisers() {
        let now = Instant::now();
        let pods = Pods {
            left: Some(30),
            right: Some(30),
            case: None,
        };
        let mut observations = Observations::default();
        observations.observe(0x2019, 1, now, pods);
        assert_eq!(observations.unique(0x2019, now), Some(pods));
        observations.observe(0x2019, 2, now, pods);
        assert_eq!(observations.unique(0x2019, now), None);
        assert_eq!(observations.unique(0x2019, now + WINDOW), None);
    }
    #[test]
    fn retains_case_through_missing_frames_without_extending_its_life() {
        let t = Instant::now();
        let with_case = Pods {
            left: Some(40),
            right: Some(50),
            case: Some(30),
        };
        let only_pods = Pods {
            left: Some(30),
            case: None,
            ..with_case
        };
        let mut state = Observations::default();
        state.observe(0x2019, 1, t, with_case);
        let recent = t + Duration::from_secs(10);
        state.observe(0x2019, 1, recent, only_pods);
        assert_eq!(
            state.unique(0x2019, recent),
            Some(Pods {
                case: Some(30),
                ..only_pods
            })
        );
        let end = t + Duration::from_secs(120);
        state.observe(0x2019, 1, end, only_pods);
        assert_eq!(state.unique(0x2019, end), Some(only_pods));
        let next = end + WINDOW;
        state.observe(0x2019, 1, next, with_case);
        let new_address_time = next + WINDOW;
        state.observe(0x2019, 2, new_address_time, only_pods);
        assert_eq!(state.unique(0x2019, new_address_time), Some(only_pods));
    }
    #[test]
    fn honours_pod_order_and_rejects_truncation() {
        let mut frame = [0; 27];
        frame[..8].copy_from_slice(&[7, 25, 1, 0x19, 0x20, 0x20, 0x83, 0x0f]);
        assert_eq!(
            parse(&frame),
            Some(Pods {
                left: Some(30),
                right: Some(80),
                case: None
            })
        );
        frame[5] = 0;
        assert_eq!(
            parse(&frame),
            Some(Pods {
                left: Some(80),
                right: Some(30),
                case: None
            })
        );
        assert_eq!(parse(&frame[..26]), None);
    }
}
