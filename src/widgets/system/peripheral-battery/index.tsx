import { useState } from "react";
import { ArrowLeft, BatteryMedium, Gamepad2, Headphones, Keyboard, Mouse, Zap } from "lucide-react";
import { defineWidget, type CardProps, type TileProps } from "../../../core/widget";
import { isTauri } from "../../../core/backend";
import { Button, CardFrame, EmptyState, ListRow, Section, TileFrame, TileNotice } from "../../../ui";
import { useBatteryAlerts } from "./alerts";
import { DeviceSettings } from "./settings";
import { fs } from "../shared/format";
import { defaults, isLow, ordered, shown, status, usePeripheralBattery, widgetId, widgetName, type Config, type Device, type Snapshot } from "./model";

const icons = { mouse: Mouse, keyboard: Keyboard, headphones: Headphones, controller: Gamepad2, input: Keyboard, other: BatteryMedium };
const level = (device: Device) => device.percent === null ? "Unavailable" : `${device.percent}%`;
function components(device: Device) {
  if (!device.airpods) return undefined;
  const f = (value: number | null) => value === null ? "–" : `${value}%`;
  return `L ${f(device.airpods.left)} · R ${f(device.airpods.right)} · Case ${f(device.airpods.case)}`;
}
function Connection({ device }: { device: Device }) {
  if (!device.connected) return <>{status(device)}</>;
  return <><span className="text-good">Connected</span>{device.charging === true ? " · Charging" : device.charging === false ? " · Not charging" : ""}</>;
}
const deviceColor = (device: Device, threshold: number) => device.charging === true ? "text-good" : isLow(device, threshold) ? "text-warn" : "text-dim";

export function PeripheralTile({ config, size, snapshot, message }: { config: Config; size: number; snapshot?: Snapshot; message?: string }) {
  const devices = shown(snapshot?.devices ?? [], config);
  if (!devices.length) {
    const hint = message ?? (!snapshot ? "Detecting peripherals…" : snapshot.usbUnavailable || snapshot.bluetoothUnavailable ? "Peripheral detection unavailable" : snapshot.devices.length ? "No selected peripherals to display" : "No compatible peripherals detected");
    return <TileNotice icon={BatteryMedium} title={widgetName} hint={hint} size={size} compact />;
  }
  const label = config.variant !== "icon" && config.showNames;
  const percent = config.variant !== "icon" && config.showPercent;
  return (
    <TileFrame className="gap-[calc(var(--tile-h)*0.16)]">
      {devices.map((device, i) => {
        const Icon = icons[device.kind];
        return (
          <div key={device.id} className={"flex shrink-0 items-center gap-[calc(var(--tile-h)*0.1)] " + (i ? "border-l border-line pl-[calc(var(--tile-h)*0.16)]" : "")}
            title={[device.name, level(device), components(device), status(device), device.transport].filter(Boolean).join(" · ")}>
            <Icon aria-hidden size={fs(size, 0.4)} className={deviceColor(device, config.lowThreshold)} />
            {device.charging === true && config.variant !== "icon" && <Zap aria-hidden size={fs(size, 0.24)} className="text-good" />}
            {label && <span className="max-w-[calc(var(--tile-h)*2.5)] truncate font-medium" style={{ fontSize: fs(size, 0.25) }}>{device.name}</span>}
            {percent && <span className={"font-semibold tabular-nums" + (device.stale ? " text-dim" : "")} style={{ fontSize: fs(size, 0.29) }}>{device.percent === null ? "–" : level(device)}</span>}
          </div>
        );
      })}
    </TileFrame>
  );
}

export function PeripheralCard({ config, snapshot, message, openSettings }: { config: Config; snapshot?: Snapshot; message?: string; openSettings?: () => void }) {
  const devices = ordered(snapshot?.devices ?? [], config.deviceIds);
  return (
    <CardFrame title={widgetName} subtitle="Bluetooth, 2.4 GHz and USB cable" icon={BatteryMedium}
      footer={openSettings && <Button size="sm" onClick={openSettings}>Device settings</Button>}>
      {message && <p className="py-2 text-[12px] text-dim">{message}</p>}
      {(snapshot?.usbUnavailable || snapshot?.bluetoothUnavailable) && <p className="py-2 text-[12px] text-dim">
        {snapshot.usbUnavailable && snapshot.bluetoothUnavailable ? "USB and Bluetooth detection unavailable" : snapshot.usbUnavailable ? "USB detection unavailable" : "Bluetooth detection unavailable"}
      </p>}
      {devices.length ? <Section>{devices.map((device) => <ListRow key={device.id} icon={icons[device.kind]} title={device.name}
        subtitle={<><Connection device={device} /> · {device.transport}</>} right={device.airpods ? <span className="text-fg">{components(device)}</span> : <span className={deviceColor(device, config.lowThreshold)}>{level(device)}</span>} />)}</Section>
        : <EmptyState icon={BatteryMedium} title={snapshot ? "No compatible peripherals detected" : "No readings available"} message="Pair a Bluetooth accessory or connect a supported USB receiver." />}
    </CardFrame>
  );
}

function Tile({ size, config, isSample }: TileProps<Config>) {
  const { data, error } = usePeripheralBattery(config, isSample);
  useBatteryAlerts(config, isSample || error ? undefined : data);
  const message = isSample || !isTauri ? "Live battery data is available on Windows" : error ? "Peripheral detection unavailable" : undefined;
  return <PeripheralTile config={config} size={size} snapshot={error ? undefined : data} message={message} />;
}

function Card({ config, setConfig, isSample }: CardProps<Config>) {
  const [editing, setEditing] = useState(false);
  const { data, error } = usePeripheralBattery(config, isSample);
  if (editing) {
    return <CardFrame title={widgetName} subtitle="Device settings" icon={BatteryMedium}
      footer={<Button size="sm" icon={ArrowLeft} onClick={() => setEditing(false)}>Back to devices</Button>}>
      <DeviceSettings config={config} setConfig={setConfig} devices={error ? [] : data?.devices ?? []} />
    </CardFrame>;
  }
  return <PeripheralCard config={config} snapshot={error ? undefined : data}
    message={error ? "Peripheral detection unavailable" : undefined}
    openSettings={isSample ? undefined : () => setEditing(true)} />;
}

export default defineWidget({
  id: widgetId, name: widgetName, category: "System", size: "m", fit: "content", icon: BatteryMedium,
  description: "Battery and connection status for compatible Bluetooth and wireless USB accessories.",
  keywords: ["mouse", "keyboard", "headphones", "controller", "bluetooth", "2.4 GHz", "battery", "atk"],
  defaultConfig: defaults, Tile, Card, cardSize: { width: 340, height: 400 },
});
