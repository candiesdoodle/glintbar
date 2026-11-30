import { useEffect } from "react";
import { useIsVisible } from "../../../core/useVisible";
import { on, useService, isTauri } from "../../../core/backend";

export const widgetId = "system.peripheral-battery";
export const widgetName = "Peripheral Battery";

export type Device = {
  id: string;
  name: string;
  kind: "mouse" | "keyboard" | "headphones" | "controller" | "input" | "other";
  transport: "Bluetooth" | "2.4 GHz USB" | "USB cable";
  connected: boolean | null;
  percent: number | null;
  charging: boolean | null;
  lastReadAt?: number | null;
  stale?: boolean;
  airpods?: { left: number | null; right: number | null; case: number | null };
};

export type Snapshot = { devices: Device[]; usbUnavailable: boolean; bluetoothUnavailable: boolean };

export type Config = {
  variant: "compact" | "icon" | "detailed";
  mode: "grouped" | "individual";
  autoDetect: boolean;
  hideDisconnected: boolean;
  showNames: boolean;
  showPercent: boolean;
  deviceIds: string[];
  lowThreshold: number;
  refreshSecs: number;
  notifications: boolean;
};

export const defaults: Config = {
  variant: "compact", mode: "grouped", autoDetect: true, hideDisconnected: true,
  showNames: false, showPercent: true, deviceIds: [], lowThreshold: 20, refreshSecs: 30, notifications: false,
};

export function usePeripheralBattery(config: Config, sample = false) {
  const refreshSecs = Number.isFinite(config.refreshSecs) ? Math.min(120, Math.max(10, Math.round(config.refreshSecs))) : defaults.refreshSecs;
  const enabled = isTauri && !sample;
  const visible = useIsVisible();
  const service = useService<Snapshot>("system", "peripheral_battery", { refreshSecs }, { enabled, refreshMs: refreshSecs * 1000 });
  const refresh = service.refresh;
  useEffect(() => {
    if (!enabled || !visible) return;
    return on<number>("system", "peripheral_battery_changed", () => refresh());
  }, [enabled, visible, refresh]);
  return service;
}

export function ordered(devices: Device[], ids: string[]): Device[] {
  const byId = new Map(devices.map((device) => [device.id, device]));
  const result = ids.flatMap((id) => {
    const device = byId.get(id);
    byId.delete(id);
    return device ? [device] : [];
  });
  return [...result, ...byId.values()];
}

export function shown(devices: Device[], config: Config): Device[] {
  const order = ordered(devices, config.deviceIds);
  const group = config.mode === "individual"
    ? order.filter((device) => device.id === config.deviceIds[0])
    : config.autoDetect ? order : order.filter((device) => config.deviceIds.includes(device.id));
  return config.hideDisconnected ? group.filter((device) => device.connected !== false) : group;
}

export function status(device: Device) {
  return device.connected === false ? "Disconnected" : device.connected === null ? "Connection unknown"
    : device.charging === true ? "Connected · Charging" : device.charging === false ? "Connected · Not charging" : "Connected";
}

export function isLow(device: Device, threshold: number) {
  return device.connected === true && device.charging !== true && device.percent !== null && device.percent <= threshold;
}
