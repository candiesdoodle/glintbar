/**
 * GlintBar Start, the parts without UI: searching, the A-Z list, the first pins and the Settings
 * pages search can find. Kept here so they are tested without rendering.
 */
import type { AppEntry, RecentItem, UninstallPlan } from "../../types";

/** A Settings page search can open (Windows has no API listing them; the common ones). */
export interface SettingsPage {
  name: string;
  uri: string;
  /** Extra words that should find it. */
  words: string;
}

export const SETTINGS_PAGES: SettingsPage[] = [
  { name: "Display", uri: "ms-settings:display", words: "screen resolution scale brightness night light monitor hdr" },
  { name: "Sound", uri: "ms-settings:sound", words: "audio volume speakers microphone output input" },
  { name: "Notifications", uri: "ms-settings:notifications", words: "do not disturb focus alerts" },
  { name: "Power & battery", uri: "ms-settings:powersleep", words: "sleep screen off energy saver battery" },
  { name: "Storage", uri: "ms-settings:storagesense", words: "disk space cleanup drive" },
  { name: "Multitasking", uri: "ms-settings:multitasking", words: "snap windows alt tab desktops" },
  { name: "About", uri: "ms-settings:about", words: "pc name rename specifications windows version system info" },
  { name: "Bluetooth & devices", uri: "ms-settings:bluetooth", words: "pair headphones devices" },
  { name: "Printers & scanners", uri: "ms-settings:printers", words: "print scanner" },
  { name: "Mouse", uri: "ms-settings:mousetouchpad", words: "pointer speed buttons scroll" },
  { name: "Touchpad", uri: "ms-settings:devices-touchpad", words: "gestures tap" },
  { name: "Network & internet", uri: "ms-settings:network-status", words: "ethernet connection ip" },
  { name: "Wi-Fi", uri: "ms-settings:network-wifi", words: "wireless wifi networks" },
  { name: "VPN", uri: "ms-settings:network-vpn", words: "vpn" },
  { name: "Proxy", uri: "ms-settings:network-proxy", words: "proxy" },
  { name: "Background", uri: "ms-settings:personalization-background", words: "wallpaper desktop picture personalization" },
  { name: "Colors", uri: "ms-settings:colors", words: "dark mode light mode accent theme personalization" },
  { name: "Themes", uri: "ms-settings:themes", words: "personalization" },
  { name: "Lock screen", uri: "ms-settings:lockscreen", words: "personalization" },
  { name: "Taskbar", uri: "ms-settings:taskbar", words: "personalization" },
  { name: "Fonts", uri: "ms-settings:fonts", words: "personalization typeface" },
  { name: "Installed apps", uri: "ms-settings:appsfeatures", words: "uninstall remove programs apps features" },
  { name: "Default apps", uri: "ms-settings:defaultapps", words: "browser open with file types" },
  { name: "Startup apps", uri: "ms-settings:startupapps", words: "autostart boot login" },
  { name: "Your info", uri: "ms-settings:yourinfo", words: "account picture profile" },
  { name: "Sign-in options", uri: "ms-settings:signinoptions", words: "password pin windows hello fingerprint face" },
  { name: "Other users", uri: "ms-settings:otherusers", words: "family accounts add user" },
  { name: "Date & time", uri: "ms-settings:dateandtime", words: "clock time zone" },
  { name: "Language & region", uri: "ms-settings:regionlanguage", words: "keyboard layout input region format" },
  { name: "Typing", uri: "ms-settings:typing", words: "keyboard autocorrect" },
  { name: "Gaming", uri: "ms-settings:gaming-gamemode", words: "game mode xbox game bar" },
  { name: "Accessibility", uri: "ms-settings:easeofaccess", words: "narrator magnifier contrast text size" },
  { name: "Privacy & security", uri: "ms-settings:privacy", words: "permissions camera location" },
  { name: "Windows Security", uri: "ms-settings:windowsdefender", words: "antivirus defender firewall virus" },
  { name: "Windows Update", uri: "ms-settings:windowsupdate", words: "updates upgrade patch" },
  { name: "Recovery", uri: "ms-settings:recovery", words: "reset pc restore" },
  { name: "Activation", uri: "ms-settings:activation", words: "product key license" },
  { name: "For developers", uri: "ms-settings:developers", words: "developer mode terminal" },
  { name: "Settings", uri: "ms-settings:", words: "control panel options preferences" },
];

/** Windows' own Start pins first, as far as these apps are installed (aumid or program name). */
const FIRST_PINS: string[] = [
  "microsoft.windows.explorer",
  "msedge",
  "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel",
  "microsoft.windowsstore_8wekyb3d8bbwe!app",
  "microsoft.windowsterminal_8wekyb3d8bbwe!app",
  "microsoft.windowscalculator_8wekyb3d8bbwe!app",
  "microsoft.windowsnotepad_8wekyb3d8bbwe!app",
  "microsoft.paint_8wekyb3d8bbwe!app",
  "microsoft.windows.photos_8wekyb3d8bbwe!app",
  "microsoft.screensketch_8wekyb3d8bbwe!app",
  "chrome",
  "firefox",
];

export const MAX_FIRST_PINS = 12;

function matchesKey(e: AppEntry, key: string): boolean {
  if (e.aumid?.toLowerCase() === key) return true;
  const exe = e.exe?.toLowerCase();
  return !!exe && (exe.endsWith(`\\${key}.exe`) || exe === key);
}

/** The pins a new Start begins with: Windows' usual ones that this PC has. */
export function defaultPins(installed: AppEntry[]): AppEntry[] {
  const out: AppEntry[] = [];
  for (const key of FIRST_PINS) {
    const hit = installed.find((e) => matchesKey(e, key) && !out.some((o) => o.id === e.id));
    if (hit) out.push(hit);
    if (out.length >= MAX_FIRST_PINS) break;
  }
  return out;
}

export function words(q: string): string[] {
  return q.trim().toLowerCase().split(/\s+/).filter(Boolean);
}

/** 0 = no match; higher is better. A name starting with the query beats one that only contains it. */
export function score(name: string, ws: string[], extra = ""): number {
  if (!ws.length) return 0;
  const n = name.toLowerCase();
  const hay = extra ? `${n} ${extra.toLowerCase()}` : n;
  if (!ws.every((w) => hay.includes(w))) return 0;
  const first = ws[0];
  if (n === ws.join(" ")) return 4;
  if (n.startsWith(first)) return 3;
  if (n.split(/[\s\-_.]+/).some((part) => part.startsWith(first))) return 2;
  return 1;
}

export type ResultKind = "app" | "setting" | "file";

export interface SearchResult {
  key: string;
  kind: ResultKind;
  name: string;
  /** Second line: "App", the Settings path, a folder. */
  sub: string;
  icon: string;
  /** What launch opens. */
  target: string;
  app?: AppEntry;
  file?: RecentItem;
  score: number;
}

export interface SearchResults {
  best: SearchResult | null;
  apps: SearchResult[];
  settings: SearchResult[];
  files: SearchResult[];
  /** Files and folders Everything found (when it is installed). */
  everything: SearchResult[];
  /** In display order (best first), for arrow keys. */
  flat: SearchResult[];
}

function folderOf(path: string): string {
  const i = Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/"));
  return i > 0 ? path.slice(0, i) : path;
}

const byScore = (a: SearchResult, b: SearchResult) => b.score - a.score || a.name.localeCompare(b.name);

/**
 * `everything`: what Everything matched (its own syntax, so "ext:pdf" or "*.mp4" match too): each
 * is kept even where the name alone doesn't contain the words, and ranks below apps and Settings.
 */
export function search(q: string, installed: AppEntry[], files: RecentItem[], limit = 6, everything: RecentItem[] = []): SearchResults {
  const ws = words(q);
  const apps = installed
    .map((e) => ({ e, s: score(e.name, ws) }))
    .filter((x) => x.s > 0)
    .map<SearchResult>(({ e, s }) => ({ key: `app:${e.id}`, kind: "app", name: e.name, sub: "App", icon: e.icon, target: e.target, app: e, score: s + 0.5 }))
    .sort(byScore);
  const settings = SETTINGS_PAGES.map((p) => ({ p, s: score(p.name, ws, p.words) }))
    .filter((x) => x.s > 0)
    .map<SearchResult>(({ p, s }) => ({ key: `set:${p.uri}`, kind: "setting", name: p.name, sub: "Settings", icon: "aumid:windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel", target: p.uri, score: s }))
    .sort(byScore);
  const found = files
    .map((f) => ({ f, s: score(f.name, ws) }))
    .filter((x) => x.s > 0)
    .map<SearchResult>(({ f, s }) => ({ key: `file:${f.target}`, kind: "file", name: f.name, sub: folderOf(f.target), icon: f.icon, target: f.target, file: f, score: s - 0.25 }))
    .sort(byScore);
  const recentPaths = new Set(found.map((f) => f.target.toLowerCase()));
  const ev = everything
    .filter((f) => !recentPaths.has(f.target.toLowerCase()))
    .map<SearchResult>((f) => ({ key: `ev:${f.target}`, kind: "file", name: f.name, sub: folderOf(f.target), icon: f.icon, target: f.target, file: f, score: Math.max(score(f.name, ws), 0.5) - 0.5 }));
  const best = [apps[0], settings[0], found[0], ev[0]].filter(Boolean).sort(byScore)[0] ?? null;
  const rest = (list: SearchResult[], n = limit) => list.filter((r) => r !== best).slice(0, n);
  const out = { best, apps: rest(apps), settings: rest(settings), files: rest(found), everything: rest(ev, 12) };
  return { ...out, flat: [...(best ? [best] : []), ...out.apps, ...out.settings, ...out.files, ...out.everything] };
}

/** "#" for names starting with a digit or symbol, else the upper-case first letter. */
export function letterOf(name: string): string {
  const c = name.trim().charAt(0).toLocaleUpperCase();
  return /\p{L}/u.test(c) ? c : "#";
}

export interface LetterGroup {
  letter: string;
  apps: AppEntry[];
}

/** All apps under their first letter, "#" first, as Windows lists them. */
export function byLetter(installed: AppEntry[]): LetterGroup[] {
  const map = new Map<string, AppEntry[]>();
  for (const e of [...installed].sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }))) {
    const l = letterOf(e.name);
    const list = map.get(l);
    if (list) list.push(e);
    else map.set(l, [e]);
  }
  return [...map.entries()]
    .sort(([a], [b]) => (a === "#" ? -1 : b === "#" ? 1 : a.localeCompare(b)))
    .map(([letter, apps]) => ({ letter, apps }));
}

export const ALPHABET = "#ABCDEFGHIJKLMNOPQRSTUVWXYZ".split("");

/** Moves the pin at `from` to `to` (both indexes in the list before the move). */
export function movePin(pins: AppEntry[], from: number, to: number): AppEntry[] {
  if (from === to || from < 0 || from >= pins.length) return pins;
  const next = [...pins];
  const [item] = next.splice(from, 1);
  next.splice(Math.max(0, Math.min(to, next.length)), 0, item);
  return next;
}

/** "5 min ago", "Yesterday at 19:02", "Friday", "12 Mar". */
export function when(at: number, now = Date.now()): string {
  const min = Math.floor((now - at) / 60_000);
  if (min < 1) return "Just now";
  if (min < 60) return `${min} min ago`;
  const d = new Date(at);
  const today = new Date(now);
  const startOfToday = new Date(today.getFullYear(), today.getMonth(), today.getDate()).getTime();
  const time = d.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
  if (at >= startOfToday) return `${Math.round(min / 60)} h ago`;
  if (at >= startOfToday - 86_400_000) return `Yesterday at ${time}`;
  if (at >= startOfToday - 6 * 86_400_000) return d.toLocaleDateString(undefined, { weekday: "long" });
  return d.toLocaleDateString(undefined, { day: "numeric", month: "short" });
}

/**
 * What Start does with an uninstall plan: start it at once (the app's own uninstaller asks its
 * own questions), ask first (a packaged app is removed with no window of its own, and a match by
 * name or by where the uninstaller sits could be another program), or fall back to Windows'
 * Installed apps.
 */
export function uninstallStep(plan: Pick<UninstallPlan, "kind" | "matchedBy" | "token">): "run" | "confirm" | "settings" {
  if (!plan.token || plan.kind === "none") return "settings";
  if (plan.kind === "store") return "confirm";
  // The install folder and the icon name this very program; the rest are good guesses.
  return plan.matchedBy === "folder" || plan.matchedBy === "icon" ? "run" : "confirm";
}
