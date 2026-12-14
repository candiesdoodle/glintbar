import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { forgetLastGood, useService } from "./backend";
import { mockService, setMockLatency } from "./mock";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function Probe({ seen }: { seen: Array<string> }) {
  const s = useService<{ n: number }>("cachetest", "read");
  seen.push(s.data ? `n=${s.data.n}` : "empty");
  return null;
}

async function mount(seen: string[]) {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  await act(async () => {
    root.render(<Probe seen={seen} />);
  });
  return root;
}

const settle = () => act(async () => void (await new Promise((r) => setTimeout(r, 20))));

beforeEach(() => {
  setMockLatency(5);
  forgetLastGood();
});
afterEach(() => {
  vi.useRealTimers();
  document.body.innerHTML = "";
});

test("a second caller starts from the last good answer and still fetches", async () => {
  let n = 1;
  mockService("cachetest", { read: () => ({ n: n++ }) });
  const first: string[] = [];
  const a = await mount(first);
  expect(first[0]).toBe("empty");
  await settle();
  expect(first.at(-1)).toBe("n=1");
  const second: string[] = [];
  const b = await mount(second);
  // No placeholder: it opens with what the first caller got, then its own answer arrives.
  expect(second[0]).toBe("n=1");
  await settle();
  expect(second.at(-1)).toBe("n=2");
  act(() => {
    a.unmount();
    b.unmount();
  });
});

test("an answer older than half a minute is not reused", async () => {
  mockService("cachetest", { read: () => ({ n: 7 }) });
  const first: string[] = [];
  const a = await mount(first);
  await settle();
  act(() => a.unmount());
  const now = Date.now();
  vi.spyOn(Date, "now").mockReturnValue(now + 31_000);
  const second: string[] = [];
  const b = await mount(second);
  expect(second[0]).toBe("empty");
  vi.restoreAllMocks();
  act(() => b.unmount());
});
