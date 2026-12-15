import { describe, expect, it } from "vitest";
import type { AppEntry, RecentItem } from "../../types";
import { byLetter, defaultPins, letterOf, movePin, score, search, uninstallStep, when } from "./logic";

const app = (name: string, extra: Partial<AppEntry> = {}): AppEntry => ({
  id: `aumid:${name.toLowerCase()}`,
  name,
  kind: "app",
  target: `shell:AppsFolder\\${name}`,
  icon: `aumid:${name}`,
  ...extra,
});

const file = (name: string): RecentItem => ({ name, target: `C:\\Users\\you\\Documents\\${name}`, kind: "file", at: 0, icon: `thumb:${name}` });

describe("start search", () => {
  it("prefers names that start with the query", () => {
    expect(score("Terminal", ["ter"])).toBeGreaterThan(score("Windows Terminal", ["ter"]));
    expect(score("Windows Terminal", ["ter"])).toBeGreaterThan(score("Plotter", ["ter"]));
    expect(score("Paint", ["xyz"])).toBe(0);
  });

  it("finds apps, Settings pages (by extra words) and files, with one best match", () => {
    const r = search("wallpaper", [app("Paint")], [file("wallpaper.png")]);
    expect(r.best?.kind).toBe("file");
    expect(r.settings.map((s) => s.name)).toContain("Background");
    const t = search("term", [app("Terminal"), app("Steam")], [file("terminal-notes.txt")]);
    expect(t.best?.name).toBe("Terminal");
    expect(t.apps.map((a) => a.name)).not.toContain("Terminal");
    expect(t.flat[0]).toBe(t.best);
    expect(t.flat.map((x) => x.name)).toContain("terminal-notes.txt");
  });

  it("adds Everything's files below the rest, without repeating recent ones", () => {
    const ev = [file("terminal-notes.txt"), { ...file("report.pdf"), target: "D:\\Docs\\report.pdf" }];
    const r = search("term", [app("Terminal")], [file("terminal-notes.txt")], 6, ev);
    expect(r.best?.name).toBe("Terminal");
    expect(r.files.map((f) => f.name)).toEqual(["terminal-notes.txt"]);
    // Everything matched report.pdf by its own rules (say, by content or path): kept anyway.
    expect(r.everything.map((f) => f.name)).toEqual(["report.pdf"]);
    expect(r.flat.at(-1)?.name).toBe("report.pdf");
  });

  it("returns nothing for an empty query", () => {
    expect(search("  ", [app("Paint")], []).flat).toEqual([]);
  });
});

describe("all apps", () => {
  it("groups by first letter with # first", () => {
    const g = byLetter([app("zoom"), app("7-Zip"), app("Audacity"), app("ąbc"), app("adobe")]);
    expect(g.map((x) => x.letter)).toEqual(["#", "A", "Ą", "Z"]);
    expect(g[1].apps.map((a) => a.name)).toEqual(["adobe", "Audacity"]);
    expect(letterOf("  edge")).toBe("E");
  });
});

describe("pins", () => {
  it("starts with Windows' usual pins that are installed, in order", () => {
    const installed = [
      app("Calculator", { aumid: "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App" }),
      app("Edge", { aumid: "MSEdge", exe: "c:\\program files\\edge\\msedge.exe" }),
      app("Something else"),
    ];
    expect(defaultPins(installed).map((p) => p.name)).toEqual(["Edge", "Calculator"]);
  });

  it("moves a pin", () => {
    const p = [app("A"), app("B"), app("C")];
    expect(movePin(p, 0, 2).map((x) => x.name)).toEqual(["B", "C", "A"]);
    expect(movePin(p, 2, 0).map((x) => x.name)).toEqual(["C", "A", "B"]);
    expect(movePin(p, 5, 0)).toBe(p);
  });
});

describe("when", () => {
  it("says how long ago", () => {
    const now = new Date(2026, 11, 13, 16, 0).getTime();
    expect(when(now - 30_000, now)).toBe("Just now");
    expect(when(now - 12 * 60_000, now)).toBe("12 min ago");
    expect(when(now - 3 * 3600_000, now)).toBe("3 h ago");
    expect(when(new Date(2026, 11, 12, 19, 2).getTime(), now)).toMatch(/^Yesterday at /);
  });
});

describe("uninstalling from Start", () => {
  it("starts an app's own uninstaller at once, asks before the rest", () => {
    expect(uninstallStep({ kind: "program", matchedBy: "folder", token: "reg:HKLM:Editor" })).toBe("run");
    expect(uninstallStep({ kind: "program", matchedBy: "icon", token: "reg:HKLM:Editor" })).toBe("run");
    expect(uninstallStep({ kind: "program", matchedBy: "uninstaller", token: "reg:HKCU:Editor" })).toBe("confirm");
    // A name alone could belong to another program.
    expect(uninstallStep({ kind: "program", matchedBy: "name", token: "reg:HKLM:Editor" })).toBe("confirm");
    // Windows removes a packaged app with no window of its own.
    expect(uninstallStep({ kind: "store", matchedBy: "package", token: "pkg:Vendor.App_1.0_x64__abc" })).toBe("confirm");
    expect(uninstallStep({ kind: "none", matchedBy: "", token: "" })).toBe("settings");
    expect(uninstallStep({ kind: "program", matchedBy: "folder", token: "" })).toBe("settings");
  });
});
