import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { DeviceSettings } from "./settings";
import { defaults, type Device } from "./model";

afterEach(cleanup);

const mouse: Device = { id: "a", name: "ATK mouse", kind: "mouse", transport: "2.4 GHz USB", connected: true, percent: 0, charging: false };
const keyboard: Device = { id: "b", name: "Keyboard", kind: "keyboard", transport: "Bluetooth", connected: false, percent: null, charging: null };

it("writes selection and order through instance settings", () => {
  const setConfig = vi.fn();
  render(<DeviceSettings config={{ ...defaults, autoDetect: false, deviceIds: ["a", "b"] }} setConfig={setConfig} devices={[mouse, keyboard]} />);
  fireEvent.click(screen.getByRole("button", { name: "Move Keyboard up" }));
  expect(setConfig).toHaveBeenLastCalledWith({ deviceIds: ["b", "a"] });
  fireEvent.click(screen.getByRole("switch", { name: "Show ATK mouse" }));
  expect(setConfig).toHaveBeenLastCalledWith({ autoDetect: false, deviceIds: ["b"] });
});

it("pins an individual tile to a single device", () => {
  const setConfig = vi.fn();
  render(<DeviceSettings config={{ ...defaults, mode: "individual", deviceIds: ["a"] }} setConfig={setConfig} devices={[mouse, keyboard]} />);
  fireEvent.click(screen.getByRole("radio", { name: /Keyboard/ }));
  expect(setConfig).toHaveBeenLastCalledWith({ deviceIds: ["b"] });
});
