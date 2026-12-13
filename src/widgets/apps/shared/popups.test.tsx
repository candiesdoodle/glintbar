import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, test, vi } from "vitest";
import { FloatingPanel } from "./popups";

afterEach(() => {
  document.body.innerHTML = "";
});

test("a click inside a floating panel does not reach the tile that rendered it", () => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  const host = document.createElement("div");
  document.body.appendChild(host);
  const tileClick = vi.fn();
  const tileDown = vi.fn();
  const inner = vi.fn();
  const root = createRoot(host);
  act(() => {
    root.render(
      <div onClick={tileClick} onPointerDown={tileDown}>
        <FloatingPanel id="t" anchor={{ left: 100, width: 40 }} width={200}>
          <button type="button" data-testid="in" onClick={inner}>
            window
          </button>
        </FloatingPanel>
      </div>,
    );
  });
  const btn = document.querySelector<HTMLElement>('[data-testid="in"]')!;
  act(() => {
    btn.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true }));
    btn.click();
  });
  expect(inner).toHaveBeenCalledTimes(1);
  expect(tileClick).not.toHaveBeenCalled();
  expect(tileDown).not.toHaveBeenCalled();
  act(() => root.unmount());
});

test("Space and Enter typed in a panel's field do not reach the tile (which opens its card on them)", () => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  const host = document.createElement("div");
  document.body.appendChild(host);
  const tileKey = vi.fn();
  const root = createRoot(host);
  act(() => {
    root.render(
      <div onKeyDown={(e) => tileKey(e.key)}>
        <FloatingPanel id="t" anchor={{ left: 100, width: 40 }} width={200}>
          <input data-testid="field" />
        </FloatingPanel>
      </div>,
    );
  });
  const field = document.querySelector<HTMLElement>('[data-testid="field"]')!;
  act(() => {
    for (const key of [" ", "Enter", "a"]) field.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true }));
  });
  expect(tileKey).not.toHaveBeenCalled();
  act(() => {
    field.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  });
  expect(tileKey).toHaveBeenCalledWith("Escape");
  act(() => root.unmount());
});

test("a blur the page recovers from at once (the dock taking the keyboard) keeps the panel open", () => {
  vi.useFakeTimers();
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  const host = document.createElement("div");
  document.body.appendChild(host);
  const onClose = vi.fn();
  const root = createRoot(host);
  act(() => {
    root.render(
      <FloatingPanel id="t" anchor={{ left: 100, width: 40 }} width={200} onClose={onClose}>
        <span>start</span>
      </FloatingPanel>,
    );
  });
  const focused = vi.spyOn(document, "hasFocus").mockReturnValue(true);
  act(() => {
    window.dispatchEvent(new Event("blur"));
    vi.advanceTimersByTime(300);
  });
  expect(onClose).not.toHaveBeenCalled();
  focused.mockReturnValue(false);
  act(() => {
    window.dispatchEvent(new Event("blur"));
    vi.advanceTimersByTime(300);
  });
  expect(onClose).toHaveBeenCalledTimes(1);
  focused.mockRestore();
  vi.useRealTimers();
  act(() => root.unmount());
});
