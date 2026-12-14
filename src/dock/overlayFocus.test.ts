import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { mockService, setMockLatency } from "../core/mock";

/** Fresh module state per test: `focusable` lives in overlay.ts. */
async function load() {
  vi.resetModules();
  const mock = await import("../core/mock");
  const calls: boolean[] = [];
  mock.setMockLatency(0);
  mock.mockService("shell", { set_focusable: ({ focusable }: { focusable: boolean }) => void calls.push(focusable) });
  const overlay = await import("./overlay");
  return { overlay, calls };
}

const tick = () => new Promise((r) => setTimeout(r, 5));

beforeEach(() => {
  setMockLatency(0);
  mockService("shell", { set_focusable: () => undefined });
});
afterEach(() => {
  vi.restoreAllMocks();
  document.body.innerHTML = "";
});

test("a panel that opens with a field asks for the keyboard even with no focus event", async () => {
  const { overlay, calls } = await load();
  // Another window is in front (a full-screen game): the page gets no focus events.
  vi.spyOn(document, "hasFocus").mockReturnValue(false);
  overlay.requestKeyboard();
  await tick();
  expect(calls).toEqual([true]);
  // Still not in front the next time Start opens: asked again, not assumed.
  overlay.requestKeyboard();
  await tick();
  expect(calls).toEqual([true, true]);
});

test("with the keyboard already here nothing is asked twice", async () => {
  const { overlay, calls } = await load();
  vi.spyOn(document, "hasFocus").mockReturnValue(false);
  overlay.requestKeyboard();
  await tick();
  vi.spyOn(document, "hasFocus").mockReturnValue(true);
  overlay.requestKeyboard();
  await tick();
  expect(calls).toEqual([true]);
});

test("focusing a text field asks again when another window took the keyboard meanwhile", async () => {
  const { overlay, calls } = await load();
  overlay.installFocusHandling();
  const field = document.createElement("input");
  document.body.appendChild(field);
  vi.spyOn(document, "hasFocus").mockReturnValue(true);
  field.dispatchEvent(new FocusEvent("focusin", { bubbles: true }));
  await tick();
  expect(calls).toEqual([true]);
  // The dock was hidden under a full-screen app while focusable and never let go.
  vi.spyOn(document, "hasFocus").mockReturnValue(false);
  field.dispatchEvent(new FocusEvent("focusin", { bubbles: true }));
  await tick();
  expect(calls).toEqual([true, true]);
});
