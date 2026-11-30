import { ArrowDown, ArrowUp } from "lucide-react";
import { Group, RangeRow, Row } from "../../../settings/parts";
import { IconButton, Segmented, Toggle } from "../../../ui";
import { ordered, status, type Config, type Device } from "./model";

export function DeviceSettings({ config, setConfig, devices }: { config: Config; setConfig: (patch: Partial<Config>) => void; devices: Device[] }) {
  const sorted = ordered(devices, config.deviceIds);
  const individual = config.mode === "individual";
  const selected = config.autoDetect ? [...new Set([...sorted.map((device) => device.id), ...config.deviceIds])] : config.deviceIds;
  const movable = sorted.filter((device) => selected.includes(device.id));
  const move = (id: string, step: number) => {
    const current = movable.findIndex((device) => device.id === id);
    const target = movable[current + step];
    if (!target) return;
    const next = selected.slice();
    const a = next.indexOf(id), b = next.indexOf(target.id);
    [next[a], next[b]] = [next[b], next[a]];
    setConfig({ deviceIds: next });
  };
  const toggle = (id: string, show: boolean) => setConfig({ autoDetect: false,
    deviceIds: show ? [...selected, id] : selected.filter((key) => key !== id) });
  return <>
    <Group title="Display">
      <Row label="Layout" stacked description="For separate tiles, add one instance per device.">
        <Segmented value={config.mode} options={[{ value: "grouped", label: "Grouped" }, { value: "individual", label: "Individual" }]}
          onChange={(mode) => setConfig(mode === "individual" ? { mode, deviceIds: [movable.find((d) => d.connected === true)?.id ?? sorted[0]?.id].filter((id): id is string => Boolean(id)) } : { mode })} />
      </Row>
      <Row label="Appearance" stacked>
        <Segmented value={config.variant} options={[{ value: "compact", label: "Compact" }, { value: "icon", label: "Icon Only" }, { value: "detailed", label: "Detailed" }]}
          onChange={(variant) => setConfig({ variant, ...(variant !== "icon" ? { showNames: variant === "detailed", showPercent: true } : {}) })} />
      </Row>
      <Row label="Show names" disabled={config.variant === "icon"}>
        <Toggle label="Show names" disabled={config.variant === "icon"} checked={config.variant !== "icon" && config.showNames} onChange={(showNames) => setConfig({ showNames })} />
      </Row>
      <Row label="Show percentages" disabled={config.variant === "icon"}>
        <Toggle label="Show percentages" disabled={config.variant === "icon"} checked={config.variant !== "icon" && config.showPercent} onChange={(showPercent) => setConfig({ showPercent })} />
      </Row>
      <Row label="Hide disconnected devices">
        <Toggle label="Hide disconnected devices" checked={config.hideDisconnected} onChange={(hideDisconnected) => setConfig({ hideDisconnected })} />
      </Row>
    </Group>
    <Group title="Devices" footer={individual ? "Choose one device for this tile." : "Use the arrows to change the dock order. Choosing devices manually turns off automatic inclusion."}>
      {!individual && <Row label="Automatically include new devices">
        <Toggle label="Automatically include new devices" checked={config.autoDetect}
          onChange={(autoDetect) => setConfig({ autoDetect, deviceIds: selected })} />
      </Row>}
      {sorted.length === 0 && <Row label="No peripherals detected" description="Connect a supported USB receiver or pair a Bluetooth accessory." />}
      {sorted.map((device) => {
        const index = movable.findIndex((d) => d.id === device.id);
        return <Row key={device.id} label={device.name} description={`${status(device)} · ${device.transport}`}>
          {individual ? <input type="radio" className="accent-accent" aria-label={`Use ${device.name}`} checked={device.id === config.deviceIds[0]}
            onChange={() => setConfig({ deviceIds: [device.id] })} /> : <div className="flex items-center gap-1">
            <IconButton icon={ArrowUp} label={`Move ${device.name} up`} disabled={index <= 0} className="disabled:opacity-30" onClick={() => move(device.id, -1)} />
            <IconButton icon={ArrowDown} label={`Move ${device.name} down`} disabled={index < 0 || index === movable.length - 1} className="disabled:opacity-30" onClick={() => move(device.id, 1)} />
            <Toggle label={`Show ${device.name}`} checked={index >= 0} onChange={(show) => toggle(device.id, show)} />
          </div>}
        </Row>;
      })}
    </Group>
    <Group title="Monitoring">
      <RangeRow label="Refresh interval" min={10} max={120} step={5} unit="s" value={config.refreshSecs} onChange={(refreshSecs) => setConfig({ refreshSecs })} />
      <RangeRow label="Low battery threshold" min={5} max={50} step={1} unit="%" value={config.lowThreshold} onChange={(lowThreshold) => setConfig({ lowThreshold })} />
      <Row label="Low battery alerts" description="Use GlintBar alerts while the tile is visible.">
        <Toggle label="Low battery alerts" checked={config.notifications} onChange={(notifications) => setConfig({ notifications })} />
      </Row>
    </Group>
  </>;
}
