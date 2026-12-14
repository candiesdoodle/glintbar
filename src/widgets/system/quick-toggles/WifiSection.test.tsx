import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, test, vi } from "vitest";
import type { WifiNetwork } from "../shared/types";
import { networkNote, rowAction, WifiSection } from "./WifiSection";

const net = (over: Partial<WifiNetwork>): WifiNetwork => ({ ssid: "Home", signal: 60, secured: true, security: "wpa2", known: false, connected: false, canJoin: true, ...over });

afterEach(() => {
  document.body.innerHTML = "";
});

test("what pressing a network does", () => {
  expect(rowAction(net({ connected: true, known: true }))).toBe("leave");
  expect(rowAction(net({ known: true }))).toBe("join");
  expect(rowAction(net({}))).toBe("password");
  expect(rowAction(net({ secured: false, security: "open" }))).toBe("join");
  expect(rowAction(net({ security: "enterprise", canJoin: false }))).toBe("windows");
  // A saved enterprise network joins with its profile.
  expect(rowAction(net({ security: "enterprise", canJoin: true, known: true }))).toBe("join");
  expect(networkNote(net({ connected: true }))).toBe("Connected");
  expect(networkNote(net({ known: true }))).toBe("Saved");
  expect(networkNote(net({ secured: false }))).toBe("Open");
  expect(networkNote(net({ canJoin: false }))).toBe("Sign-in needed");
});

test("lists the sample networks and asks for a password before joining a new secured one", async () => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  await import("../mock");
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  const changed = vi.fn();
  await act(async () => {
    root.render(<WifiSection on onChanged={changed} />);
  });
  await act(async () => {
    await new Promise((r) => setTimeout(r, 50));
  });
  expect(host.textContent).toContain("Home 5G");
  expect(host.textContent).toContain("Connected");
  expect(host.textContent).toContain("Show all 6");
  const row = Array.from(host.querySelectorAll("button")).find((b) => b.textContent?.includes("Neighbour-7C2A"))!;
  await act(async () => row.click());
  const field = host.querySelector<HTMLInputElement>('input[type="password"]');
  expect(field).not.toBeNull();
  const connect = Array.from(host.querySelectorAll("button")).find((b) => b.textContent === "Connect")!;
  expect(connect.disabled).toBe(true);
  act(() => root.unmount());
});

test("renders nothing while Wi-Fi is off", () => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  act(() => root.render(<WifiSection on={false} onChanged={() => {}} />));
  expect(host.textContent).toBe("");
  act(() => root.unmount());
});

test("without access to location: says so, offers to allow it and to try again", async () => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  await import("../mock");
  const { mockService } = await import("../../../core/mock");
  let asked = 0;
  mockService("system", {
    wifi_networks: () => {
      throw "denied: Windows shows Wi-Fi networks only while location is on";
    },
    wifi_access: ({ ask }: { ask?: boolean }) => {
      if (ask) asked += 1;
      return { allowed: false, status: "off" };
    },
  });
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  await act(async () => {
    root.render(<WifiSection on onChanged={() => {}} />);
  });
  for (let i = 0; i < 40 && !host.textContent?.includes("Turn on Location services"); i++) {
    await act(async () => {
      await new Promise((r) => setTimeout(r, 100));
    });
  }
  expect(host.textContent).toContain("only to apps that may use location");
  expect(host.textContent).toContain("Turn on Location services");
  const labels = Array.from(host.querySelectorAll("button")).map((b) => b.textContent);
  expect(labels).toEqual(expect.arrayContaining(["Allow access", "Try again", "Location settings"]));
  const allow = Array.from(host.querySelectorAll("button")).find((b) => b.textContent === "Allow access")!;
  await act(async () => {
    allow.click();
    await new Promise((r) => setTimeout(r, 500));
  });
  expect(asked).toBe(1);
  act(() => root.unmount());
});
