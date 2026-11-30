//! CompX report 8 power query. Protocol reference: HaloBattery (MIT), providers/pulsar.py.
//! Do not try arbitrary device IDs, collections, or configuration commands.
use super::{device_id, Device};
use hidapi::{DeviceInfo, HidApi, HidResult};
const REPORT_SIZE: usize = 17;

pub(super) fn parse_power(report: &[u8]) -> Option<(u8, Option<bool>)> {
    let frame = report.get(..REPORT_SIZE)?;
    if frame[..2] != [8, 4]
        || frame.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)) != 0x55
        || frame[6] > 100
    {
        return None;
    }
    Some((
        frame[6],
        match frame[7] {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        },
    ))
}

fn supported(info: &DeviceInfo) -> Option<(&'static str, &'static str, bool)> {
    if (info.usage_page(), info.usage()) != (0xff02, 2) {
        return None;
    }
    match (info.vendor_id(), info.product_id()) {
        (0x373b, 0x11d9) => Some(("ATK mouse (A9 Ultimate / F1 V2 receiver)", "mouse", false)),
        (0x373b, 0x11fe) => Some(("ATK mouse (8K NANO receiver)", "mouse", false)),
        (0x373b, 0x10c9) => Some(("ATK mouse (A9 SE receiver)", "mouse", false)),
        (0x3554, 0xf58a) => Some(("VXE Dragonfly R1 Pro / Pro Max", "mouse", false)),
        (0x3554, 0xf5f7) => Some(("Scyrox V6 / V8", "mouse", false)),
        (0x3554, 0xfa09) => Some(("AULA F75", "keyboard", false)),
        (0x373b, 0x1270) => Some(("ATK A9 Ultra Max 2.0", "mouse", true)),
        _ => None,
    }
}

fn query(api: &HidApi, info: &DeviceInfo) -> HidResult<Option<(u8, Option<bool>)>> {
    let handle = info.open_device(api)?;
    let mut request = [0; REPORT_SIZE];
    request[0] = 8;
    request[1] = 4; // Get power details (read-only operation over an output report).
    request[16] = 0x49;
    handle.write(&request)?;
    let mut reply = [0; 64];
    for _ in 0..4 {
        let len = handle.read_timeout(&mut reply, 180)?;
        if len == 0 {
            break;
        }
        if let Some(power) = parse_power(&reply[..len]) {
            return Ok(Some(power));
        }
    }
    Ok(None)
}

pub(super) fn scan(previous: &[Device]) -> HidResult<Vec<Device>> {
    let api = HidApi::new()?;
    let mut found = Vec::<Device>::new();
    let mut interfaces: Vec<_> = api
        .device_list()
        .filter_map(|info| supported(info).map(|(name, kind, wired)| (info, name, kind, wired)))
        .collect();
    // A wired ATK can stop reporting through the receiver. Try the cable first.
    interfaces.sort_by_key(|(_, _, _, wired)| !wired);
    for (info, name, kind, wired) in interfaces {
        let serial = info
            .serial_number()
            .filter(|serial| !serial.trim().is_empty());
        let id = if let Some(serial) = serial {
            // This cable and receiver expose the same serial. Keep the old receiver ID
            // so configured device selection/order survives switching transport.
            let identity_pid = if wired { 0x11fe } else { info.product_id() };
            let identity = format!("{:04x}:{identity_pid:04x}:{serial}", info.vendor_id());
            device_id("usb", identity.as_bytes())
        } else {
            device_id("usb", info.path().to_bytes())
        };
        let existing = found.iter().position(|device| device.id == id);
        if existing.is_some_and(|index| found[index].percent.is_some()) {
            continue;
        }
        let mut reading = query(&api, info).ok().flatten();
        // Retry the active transport once on its first miss, not on every stale poll.
        if reading.is_none()
            && previous.iter().any(|old| {
                old.id == id
                    && !old.stale
                    && old.percent.is_some()
                    && old.transport == if wired { "USB cable" } else { "2.4 GHz USB" }
            })
        {
            std::thread::sleep(std::time::Duration::from_millis(240));
            reading = query(&api, info).ok().flatten();
        }
        let device = Device {
            id,
            name: name.into(),
            kind,
            transport: if wired { "USB cable" } else { "2.4 GHz USB" },
            // USB proves the cable connection, not a live radio link on the receiver.
            connected: if wired || reading.is_some() {
                Some(true)
            } else {
                None
            },
            percent: reading.map(|(level, _)| level),
            charging: reading.and_then(|(_, charging)| charging),
            last_read_at: reading.map(|_| super::now_ms()),
            stale: false,
            airpods: None,
        };
        if let Some(index) = existing {
            if reading.is_some() {
                found[index] = device;
            }
        } else {
            found.push(device);
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_accepts_valid_power_reply_and_preserves_zero() {
        let mut reply = [0; 17];
        reply[0] = 8;
        reply[1] = 4;
        reply[16] = 0x49;
        assert_eq!(parse_power(&reply), Some((0, Some(false))));
        reply[6] = 80;
        reply[7] = 1;
        reply[16] = 0xf8;
        assert_eq!(parse_power(&reply), Some((80, Some(true))));
        assert_eq!(parse_power(&reply[..16]), None);
        reply[16] = 0;
        assert_eq!(parse_power(&reply), None);
        reply[6] = 101;
        reply[16] = 0xe3;
        assert_eq!(parse_power(&reply), None);
        reply[6] = 0;
        reply[1] = 10;
        reply[16] = 0x42;
        assert_eq!(parse_power(&reply), None);
    }
}
