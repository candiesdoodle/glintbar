import { useEffect, useRef } from "react";
import { BatteryLow } from "lucide-react";
import { notify } from "../../../automations/alerts";
import { useIsVisible } from "../../../core/useVisible";
import { isMainWindow } from "../../../core/windowLabel";
import { isLow, shown, type Config, type Device, type Snapshot } from "./model";

export function newLowDevices(warned: Set<string>, devices: Device[], threshold: number) {
  const low: Device[] = [];
  for (const device of devices) {
    // An unavailable read or temporary disconnection doesn't rearm the same low alert.
    if (device.stale || device.connected !== true || device.percent === null) continue;
    if (!isLow(device, threshold)) warned.delete(device.id);
    else if (!warned.has(device.id)) { warned.add(device.id); low.push(device); }
  }
  return low;
}

export function useBatteryAlerts(config: Config, snapshot?: Snapshot) {
  const visible = useIsVisible();
  const warned = useRef(new Set<string>());
  useEffect(() => {
    if (!config.notifications) { warned.current.clear(); return; }
    if (!visible || !isMainWindow || !snapshot) return;
    for (const device of newLowDevices(warned.current, shown(snapshot.devices, config), config.lowThreshold)) {
      notify({ key: `peripheral-battery:${device.id}`, kind: "automation", icon: BatteryLow,
        title: "Peripheral battery low", body: `${device.name} · ${device.percent}%`, silent: true });
    }
  }, [config, snapshot, visible]);
}
