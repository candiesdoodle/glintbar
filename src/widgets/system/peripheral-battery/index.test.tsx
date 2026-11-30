import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import widget, { PeripheralCard, PeripheralTile } from "./index";
import { SETTINGS_SECTIONS } from "../../../settings/SettingsPanel";
import { defaults, type Device } from "./model";

const mouse: Device = { id: "a", name: "ATK mouse", kind: "mouse", transport: "2.4 GHz USB", connected: true, percent: 0, charging: false };
const keyboard: Device = { id: "b", name: "Keyboard", kind: "keyboard", transport: "Bluetooth", connected: false, percent: null, charging: null };
const headphones: Device = { ...keyboard, id: "c", name: "Headphones", kind: "headphones", connected: null };
const snapshot = { devices: [mouse, keyboard, headphones], usbUnavailable: false, bluetoothUnavailable: false };

afterEach(cleanup);

describe("Peripheral Battery", () => {
  it("shows a true zero but never interprets unavailable as zero", () => {
    render(<PeripheralTile config={defaults} size={44} snapshot={snapshot} />);
    expect(screen.getByText("0%")).toBeTruthy();
    expect(screen.getByTitle(/Headphones.*unavailable/i)).toBeTruthy();
    expect(screen.queryByTitle(/Keyboard/)).toBeNull();
  });
  it("shows a single selected device in Individual / Icon Only", () => {
    render(<PeripheralTile config={{ ...defaults, mode: "individual", deviceIds: ["b"], variant: "icon", hideDisconnected: false }} size={44} snapshot={snapshot} />);
    expect(screen.getByTitle(/Keyboard.*Disconnected/)).toBeTruthy();
    expect(screen.queryByTitle(/ATK mouse/)).toBeNull();
    expect(screen.queryByText("0%")).toBeNull();
  });
  it("lists all detected devices in the card even for an individual tile", () => {
    render(<PeripheralCard config={{ ...defaults, mode: "individual", deviceIds: ["a"] }} snapshot={snapshot} />);
    expect(screen.getByText("Headphones")).toBeTruthy();
    expect(screen.getByText("Keyboard")).toBeTruthy();
  });
  it("dims a retained percentage without adding a last reading label", () => {
    const stale = { ...mouse, percent: 80, connected: null, charging: null, stale: true, lastReadAt: 1000 };
    render(<PeripheralTile config={defaults} size={44} snapshot={{ ...snapshot, devices: [stale] }} />);
    expect(screen.getByText("80%").classList.contains("text-dim")).toBe(true);
    expect(screen.getByTitle(/80%.*Connection unknown/).title).not.toMatch(/Last reading/i);
    cleanup();
    render(<PeripheralCard config={defaults} snapshot={{ ...snapshot, devices: [stale] }} />);
    expect(screen.queryByText(/Last reading/i)).toBeNull();
  });
  it("shows approximate AirPods components and colors only the connected label", () => {
    const airpods = { ...headphones, name: "AirPods 4", connected: true, percent: 30, airpods: { left: 30, right: 60, case: null } };
    render(<PeripheralTile config={defaults} size={44} snapshot={{ ...snapshot, devices: [airpods] }} />);
    expect(screen.getByText("30%")).toBeTruthy();
    cleanup();
    render(<PeripheralCard config={defaults} snapshot={{ ...snapshot, devices: [airpods, keyboard] }} />);
    expect(screen.getByText("L 30% · R 60% · Case –")).toBeTruthy();
    expect(screen.getByText("Connected").classList.contains("text-good")).toBe(true);
    expect(screen.getByText(/Disconnected/).classList.contains("text-good")).toBe(false);
  });
  it.each(["mouse", "keyboard", "headphones", "controller"] as const)("renders %s through loss, recovery and disconnect", (kind) => {
    const device = { ...mouse, kind, percent: 80, charging: true };
    const view = (d: Device) => <PeripheralTile config={defaults} size={44} snapshot={{ ...snapshot, devices: [d] }} />;
    const { rerender } = render(view(device));
    expect(screen.getByTitle(/80%.*Connected.*Charging/)).toBeTruthy();
    rerender(view({ ...device, stale: true, connected: null, charging: null }));
    expect(screen.getByText("80%").classList.contains("text-dim")).toBe(true);
    expect(screen.getByTitle(/80%.*Connection unknown/).title).not.toMatch(/charging/i);
    rerender(view({ ...device, percent: 50, charging: false }));
    expect(screen.getByTitle(/50%.*Connected.*Not charging/)).toBeTruthy();
    rerender(view({ ...device, connected: false, percent: null, charging: null }));
    expect(screen.queryByText("50%")).toBeNull();
    expect(screen.getByTitle("No selected peripherals to display")).toBeTruthy();
  });
  it("keeps options inside the clicked widget card and saves to that instance", () => {
    expect(SETTINGS_SECTIONS.some(({ id }) => id === "peripheral-battery")).toBe(false);
    const Card = widget.Card!;
    const setConfig = vi.fn();
    render(<Card instanceId="battery-two" config={defaults} setConfig={setConfig} close={() => {}} isSample={false} />);
    expect(screen.queryByRole("switch", { name: "Show names" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Device settings" }));
    fireEvent.click(screen.getByRole("switch", { name: "Show names" }));
    expect(setConfig).toHaveBeenCalledWith({ showNames: true });
    fireEvent.click(screen.getByRole("button", { name: "Back to devices" }));
    expect(screen.queryByRole("switch", { name: "Show names" })).toBeNull();
  });
  it("is safe without any devices", () => {
    render(<PeripheralTile config={defaults} size={32} snapshot={{ ...snapshot, devices: [] }} />);
    expect(screen.getByTitle("No compatible peripherals detected")).toBeTruthy();
  });
});
