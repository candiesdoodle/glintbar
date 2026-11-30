# Peripheral Battery on Windows

Add **Widgets → System → Peripheral Battery**. Click the tile for battery and connection details, then choose **Device settings** in its card to configure that tile. The global Settings sidebar does not show a Peripheral Battery page. The default is a compact grouped tile. To show separate tiles, add multiple instances, choose **Individual** and select a different device for each. Configuration is part of the normal dock layout. The optional low-battery alert uses the existing in-dock alert system on the main dock while the tile is visible.

## Refresh behavior

The first visible read and the configurable periodic check are backed by a shared cache. Windows device changes and resume invalidate it and refresh visible tiles after a short debounce. A receiver that remains attached may not report the mouse sleeping or waking, so those changes still depend on polling. On the first missed USB read after a fresh measurement, the active transport gets one retry. If still unavailable, a recent percentage is marked as the last reading for up to five minutes, with no charging claim; a removed USB device does not keep a displayed percentage.

## AirPods 4 preview

With a visible widget or an open card, Windows passively listens for AirPods 4 proximity advertisements. The tile shows the lower available earbud percentage and the card shows L, R and case separately. Values are approximate Bluetooth LE readings in steps of ten percentage points, not iPhone-precision values. Open the case near the PC with both earbuds inside to get a case reading. A missing case field does not clear a recent reading from the same advertiser; the case sample expires after two minutes and is not transferred between advertisers. Components without a valid reading are marked unavailable. Windows still supplies the separate Connected status.

Only attach advertisements to a single paired headset of the matching hardware model when exactly one nearby advertiser of that model has recent data. This is a proximity match, not proof of identity, and deliberately reports unavailable for ambiguous nearby pairs. Tested on AirPods 4 (product `2019`); AirPods 4 ANC (`201B`) uses the same public frame format but was not exercised on hardware. No network, device writes or address persistence. Protocol facts cross-checked against the [public LibrePods BLE implementation](https://github.com/librepods-org/librepods/blob/main/linux/ble/blemanager.cpp) and live captures; independently implemented in Rust.

## Data sources

- Paired Bluetooth accessories: GlintBar reads the Windows Bluetooth battery property when the operating system reports it. Windows may cache the level, and this source does not expose charging state.
- Selected CompX USB receivers with vendor collection `FF02:0002`: `373B:11D9` (ATK A9 Ultimate / F1 V2 family), `373B:11FE` (ATK 8K NANO), `373B:10C9` (ATK A9 SE), `3554:F58A` (VXE Dragonfly R1 Pro family), `3554:F5F7` (Scyrox V6/V8), `3554:FA09` (AULA F75). The receiver may not expose the exact model paired to it.
- ATK A9 Ultra Max 2.0 over USB cable (`373B:1270`) uses the same read-only power query. When that cable device and a `373B:11FE` receiver share a serial number, the cable reading takes precedence and one widget device is retained.
- The documented CompX power-details request only reads status. GlintBar does not send configuration, pairing, or firmware commands. No helper process or administrator access is needed. If a device is asleep or an application denies access, its charge is unavailable, not zero.

Protocol reference: [HaloBattery](https://github.com/HeyOkay/HaloBattery/blob/main/providers/pulsar.py) (MIT); independent Rust implementation using [hidapi-rs](https://github.com/ruabmbua/hidapi-rs) with its MIT Windows-native backend. No BatteryHub code is bundled or required.

To run the real-device test on Windows (requires at least one accessible battery):

```powershell
cargo test --manifest-path src-tauri/Cargo.toml --locked live_peripheral_snapshot -- --ignored --nocapture
```
