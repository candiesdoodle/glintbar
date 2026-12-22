import { beforeEach, expect, it, vi } from "vitest";

const call = vi.hoisted(() => vi.fn());
vi.mock("../../../core/backend", () => ({ call }));

beforeEach(() => {
  vi.resetModules();
  call.mockReset();
});

it("keeps the window icon after closing an already cached pinned application", async () => {
  const { loadIcon } = await import("./icons");
  const source = "c:\\rustcord.exe";
  call.mockResolvedValueOnce("white-exe-icon").mockResolvedValueOnce("window-icon");
  expect(await loadIcon(source, 64)).toBe("white-exe-icon");
  expect(await loadIcon(`window:42|${source}`, 64)).toBe("window-icon");
  expect(await loadIcon(source, 64)).toBe("window-icon");
  expect(call).toHaveBeenCalledTimes(2);
});

it("does not replace a saved icon when loading a closed window fails", async () => {
  const { loadIcon } = await import("./icons");
  const source = "c:\\rustcord.exe";
  call.mockResolvedValueOnce("saved-icon").mockResolvedValueOnce(null);
  await loadIcon(source, 64);
  await loadIcon(`window:42|${source}`, 64);
  expect(await loadIcon(source, 64)).toBe("saved-icon");
});

it("keeps the window icon when an older executable request finishes later", async () => {
  const { loadIcon } = await import("./icons");
  const source = "c:\\rustcord.exe";
  let finishExe!: (url: string) => void;
  call.mockImplementationOnce(() => new Promise<string>((resolve) => { finishExe = resolve; }))
    .mockResolvedValueOnce("window-icon");
  const exe = loadIcon(source, 64);
  await loadIcon(`window:42|${source}`, 64);
  finishExe("white-exe-icon");
  expect(await exe).toBe("window-icon");
  expect(await loadIcon(source, 64)).toBe("window-icon");
});
