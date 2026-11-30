import { expect, it } from "vitest";
import { newLowDevices } from "./alerts";
import type { Device } from "./model";

const low: Device = { id: "mouse", name: "Mouse", kind: "mouse", transport: "2.4 GHz USB", connected: true, charging: false, percent: 10 };

it("alerts once until a real recovery, not after an unavailable sample", () => {
  const warned = new Set<string>();
  expect(newLowDevices(warned, [low], 20)).toEqual([low]);
  expect(newLowDevices(warned, [{ ...low, connected: null, percent: null }], 20)).toEqual([]);
  expect(newLowDevices(warned, [low], 20)).toEqual([]);
  expect(newLowDevices(warned, [{ ...low, percent: 21 }], 20)).toEqual([]);
  expect(newLowDevices(warned, [low], 20)).toEqual([low]);
});
