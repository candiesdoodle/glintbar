import {
  ArrowUpToLine,
  ChevronRight,
  Download,
  ExternalLink,
  FileText,
  FolderOpen,
  Globe,
  HardDrive,
  LayoutGrid,
  List,
  Lock,
  LogOut,
  Pin,
  PinOff,
  Power,
  Search,
  Settings,
  ShieldCheck,
  Trash2,
  UserCog,
  type LucideIcon,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { call, useService } from "../../../../core/backend";
import { requestKeyboard } from "../../../../dock/overlay";
import type { Anchor } from "../../../../dock/ui";
import { cx } from "../../../../ui";
import { launchEntry, openTarget, reveal } from "../../shared/actions";
import { AppIcon } from "../../shared/AppIcon";
import { closePopup, FloatingPanel } from "../../shared/popups";
import type { AppEntry, EverythingResults, JumpList, Recent, RecentItem, StartAccount, UninstallPlan } from "../../types";
import { ALPHABET, byLetter, defaultPins, movePin, search, uninstallStep, when, type SearchResult } from "./logic";

const WIDTH = 660;
const HEIGHT = 740;
const COLS = 6;
const PIN_ROWS = 3;

export type StartView = "list" | "grid";

export interface StartMenuProps {
  anchor: Anchor;
  keepOpenOn: () => Element | null;
  pins: AppEntry[] | undefined;
  setPins: (pins: AppEntry[]) => void;
  view: StartView;
  setView: (v: StartView) => void;
  onDock: (e: AppEntry) => boolean;
  pinToDock: (e: AppEntry) => void;
  unpinFromDock: (e: AppEntry) => void;
}

const runQuick = (id: string) => call("apps", "quick_menu_run", { id }).catch((e) => console.warn("start:", e));

function done(fn: () => void) {
  closePopup();
  fn();
}

/** A program path an app was started from, for "Open file location" and "Run as administrator". */
const exeOf = (e: AppEntry | undefined) => (e?.exe && e.exe.includes(":\\") ? e.exe : undefined);

type Menu =
  | { kind: "app"; entry: AppEntry; x: number; y: number }
  | { kind: "account"; x: number; y: number }
  | { kind: "power"; x: number; y: number };

/**
 * GlintBar Start: the Windows 11 Start menu's features in GlintBar's look, above the dock's
 * Start button. Search (apps, Settings pages, recent files), its own pins, recommended files,
 * all apps (list or grid, jump by letter), the account, folder shortcuts and power.
 */
export function StartMenu(p: StartMenuProps) {
  const installed = useService<AppEntry[]>("apps", "installed");
  const recent = useService<Recent>("apps", "recent", { limit: 14 });
  const account = useService<StartAccount>("apps", "start_account");
  const apps = useMemo(() => installed.data ?? [], [installed.data]);
  const files = useMemo(() => recent.data?.files ?? [], [recent.data]);

  // The first time, start from Windows' usual pins that this PC has.
  const { pins: savedPins, setPins } = p;
  useEffect(() => {
    if (savedPins === undefined && installed.data) setPins(defaultPins(installed.data));
  }, [savedPins, installed.data, setPins]);
  const pins = savedPins ?? [];
  const isPinned = (e: AppEntry) => pins.some((x) => x.id === e.id);
  const togglePin = (e: AppEntry) => setPins(isPinned(e) ? pins.filter((x) => x.id !== e.id) : [...pins, e]);

  const [q, setQ] = useState("");
  const [sel, setSel] = useState(0);
  const [menu, setMenu] = useState<Menu | null>(null);
  const [allPins, setAllPins] = useState(false);
  const [moreRecent, setMoreRecent] = useState(false);
  const [jump, setJump] = useState(false);
  /** An uninstall waiting for a yes: a packaged app, or a program found by its name only. */
  const [removal, setRemoval] = useState<{ plan: UninstallPlan; entry: AppEntry; busy: boolean; error: string | null } | null>(null);
  const input = useRef<HTMLInputElement>(null);
  const root = useRef<HTMLDivElement>(null);
  const body = useRef<HTMLDivElement>(null);
  const letters = useRef(new Map<string, HTMLElement>());

  useEffect(() => {
    // As in Windows: type right away. Focusing the field makes the dock window focusable.
    input.current?.focus();
    // Said outright: over a full-screen game the page gets no focus event for the field.
    requestKeyboard();
    // The page gets the keyboard a moment later (the dock window takes the foreground): if the
    // field lost the focus on the way, it gets it back.
    const onFocus = () => {
      const a = document.activeElement;
      if (!a || a === document.body) input.current?.focus();
    };
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, []);

  // Everything (when installed, found by Rust): asked a moment after typing stops; while it is
  // just starting up (its database loading), asked again a few times.
  const [ev, setEv] = useState<{ q: string; state: EverythingResults["state"]; items: RecentItem[] } | null>(null);
  useEffect(() => {
    const query = q.trim();
    if (!query || ev?.state === "missing") return;
    let live = true;
    let timer: ReturnType<typeof setTimeout>;
    const ask = (tries: number) => {
      call<EverythingResults>("apps", "everything_search", { query, limit: 30 })
        .then((r) => {
          if (!live) return;
          const items = r.items.map<RecentItem>((it) => ({ name: it.name, target: it.path, kind: it.folder ? "folder" : "file", at: it.modified ?? 0, icon: it.path }));
          setEv({ q: query, state: r.state, items });
          if (r.state === "starting" && tries > 0) timer = setTimeout(() => ask(tries - 1), 800);
        })
        .catch(() => live && setEv({ q: query, state: "missing", items: [] }));
    };
    timer = setTimeout(() => ask(5), 120);
    return () => {
      live = false;
      clearTimeout(timer);
    };
    // ev.state only matters for "missing": no need to ask again on every answer.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [q]);
  const everything = useMemo(() => (ev && ev.q === q.trim() ? ev.items : []), [ev, q]);
  const hasEverything = !!ev && ev.state !== "missing";

  const results = useMemo(() => (q.trim() ? search(q, apps, files, 6, everything) : null), [q, apps, files, everything]);
  useEffect(() => setSel(0), [q]);
  const selected = results?.flat[Math.min(sel, Math.max(0, (results?.flat.length ?? 1) - 1))];

  const openResult = (r: SearchResult, admin = false) =>
    done(() => (r.app ? launchEntry(r.app, { admin: admin && !!exeOf(r.app) }) : openTarget(r.target)));
  const webSearch = () => done(() => openTarget(`https://www.bing.com/search?q=${encodeURIComponent(q.trim())}`));
  const fileSearch = () =>
    done(() =>
      hasEverything
        ? void call("apps", "everything_open", { query: q.trim() }).catch(() => openTarget(`search-ms:query=${encodeURIComponent(q.trim())}`))
        : openTarget(`search-ms:query=${encodeURIComponent(q.trim())}`),
    );

  // After an await: only Start is closed, never a popup the user opened meanwhile.
  const openInstalledApps = () => {
    closePopup("start");
    void runQuick("ms-settings:appsfeatures");
  };
  /** One uninstall at a time: a second click while Windows is asked would start a second uninstaller. */
  const planning = useRef(false);
  /**
   * The app's own uninstaller where Windows knows it, a question first for a packaged app or a
   * match by name, and Windows' Installed apps where nothing was found.
   */
  const uninstall = async (entry: AppEntry) => {
    setMenu(null);
    if (planning.current) return;
    planning.current = true;
    try {
      const plan = await call<UninstallPlan>("apps", "uninstall_plan", { name: entry.name, exe: exeOf(entry), aumid: entry.aumid ?? undefined });
      const step = uninstallStep(plan);
      if (step === "settings") openInstalledApps();
      else if (step === "confirm") setRemoval({ plan, entry, busy: false, error: null });
      else {
        call("apps", "uninstall_run", { token: plan.token }).catch((e) => {
          console.warn("start: uninstall", e);
          openInstalledApps();
        });
        closePopup("start");
      }
    } catch {
      openInstalledApps();
    } finally {
      planning.current = false;
    }
  };
  const confirmRemoval = async () => {
    if (!removal || removal.busy) return;
    const { plan, entry } = removal;
    setRemoval({ ...removal, busy: true, error: null });
    try {
      await call("apps", "uninstall_run", { token: plan.token });
      setRemoval(null);
      // A program's uninstaller takes over; a packaged app is gone and the list reloads.
      if (plan.kind === "program") closePopup("start");
      else {
        // Gone: out of the list (Rust dropped its cached copy), and out of the pins it was in.
        installed.refresh();
        if (isPinned(entry)) setPins(pins.filter((x) => x.id !== entry.id));
        if (p.onDock(entry)) p.unpinFromDock(entry);
      }
    } catch (e) {
      setRemoval((r) => (r ? { ...r, busy: false, error: e instanceof Error && e.message ? e.message : "Windows could not remove it." } : r));
    }
  };

  const onKey = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Escape") {
      if (removal) {
        if (!removal.busy) setRemoval(null);
        e.stopPropagation();
      } else if (menu || jump) {
        setMenu(null);
        setJump(false);
        e.stopPropagation();
      } else if (q) {
        setQ("");
        e.stopPropagation();
      }
      return;
    }
    if (!results) return;
    const n = results.flat.length;
    if (e.key === "ArrowDown" && n) {
      e.preventDefault();
      setSel((s) => (s + 1) % n);
    } else if (e.key === "ArrowUp" && n) {
      e.preventDefault();
      setSel((s) => (s - 1 + n) % n);
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (selected) openResult(selected, e.ctrlKey && e.shiftKey);
      else webSearch();
    }
  };

  const openMenu = (m: Menu) => setMenu(m);
  const at = (el: Element, below = false) => {
    const r = el.getBoundingClientRect();
    const o = root.current?.getBoundingClientRect();
    return { x: r.left - (o?.left ?? 0), y: (below ? r.bottom : r.top) - (o?.top ?? 0) };
  };
  const appMenuAt = (entry: AppEntry, ev: React.MouseEvent) => {
    ev.preventDefault();
    const o = root.current?.getBoundingClientRect();
    openMenu({ kind: "app", entry, x: ev.clientX - (o?.left ?? 0), y: ev.clientY - (o?.top ?? 0) });
  };

  const groups = useMemo(() => byLetter(apps), [apps]);
  const present = new Set(groups.map((g) => g.letter));
  const goLetter = (l: string) => {
    setJump(false);
    const el = letters.current.get(l);
    if (el && body.current) body.current.scrollTo({ top: el.offsetTop - 8, behavior: "smooth" });
  };

  // Pins: drag one onto another to move it there.
  const dragFrom = useRef<number | null>(null);
  const visiblePins = allPins ? pins : pins.slice(0, COLS * PIN_ROWS);
  const shownFiles = moreRecent ? files : files.slice(0, 6);

  return (
    <FloatingPanel id="apps-start" anchor={p.anchor} width={WIDTH} keepOpenOn={p.keepOpenOn}>
      <div
        ref={root}
        className="relative flex min-h-0 shrink flex-col"
        style={{ height: HEIGHT }}
        onPointerDown={(e) => {
          if (menu && !(e.target as Element).closest("[data-start-menu]")) setMenu(null);
        }}
      >
        <div className="px-5 pt-5 pb-3">
          <label className="flex h-10 items-center gap-2.5 rounded-xl border border-card-line bg-input px-3.5 focus-within:border-accent">
            <Search size={15} className="shrink-0 text-faint" />
            <input
              ref={input}
              value={q}
              onChange={(e) => setQ(e.target.value)}
              onKeyDown={onKey}
              placeholder="Search apps, settings and documents"
              aria-label="Search"
              spellCheck={false}
              className="min-w-0 flex-1 bg-transparent text-[13.5px] text-fg outline-none placeholder:text-faint"
            />
          </label>
        </div>

        {results ? (
          <div className="flex min-h-0 flex-1 gap-3 px-5 pb-4">
            <div className="g-scroll-y min-h-0 min-w-0 flex-1 overflow-y-auto pr-1" role="listbox" aria-label="Results">
              {results.best && (
                <>
                  <Heading>Best match</Heading>
                  <ResultRow r={results.best} big active={selected === results.best} onHover={() => setSel(0)} onOpen={() => openResult(results.best!)} onMenu={appMenuAt} />
                </>
              )}
              {(
                [
                  ["Apps", results.apps],
                  ["Settings", results.settings],
                  ["Documents", results.files],
                  ["Files", results.everything],
                ] as const
              ).map(([title, list]) =>
                list.length ? (
                  <div key={title}>
                    <Heading>{title}</Heading>
                    {list.map((r) => (
                      <ResultRow key={r.key} r={r} active={selected === r} onHover={() => setSel(results.flat.indexOf(r))} onOpen={() => openResult(r)} onMenu={appMenuAt} />
                    ))}
                  </div>
                ) : null,
              )}
              {results.flat.length === 0 && (
                <div className="px-2.5 py-6 text-center text-[13px] text-dim">
                  {ev?.state === "starting" ? "Starting Everything…" : hasEverything ? "No apps, settings or files match." : "No apps, settings or recent files match."}
                </div>
              )}
              <Heading>More</Heading>
              <Row icon={<FolderOpen size={15} />} label={hasEverything ? `Search in Everything for “${q.trim()}”` : `Search files for “${q.trim()}”`} onClick={fileSearch} />
              <Row icon={<Globe size={15} />} label={`Search the web for “${q.trim()}”`} onClick={webSearch} />
            </div>
            {selected && (
              <Detail
                r={selected}
                pinned={!!selected.app && isPinned(selected.app)}
                onDock={selected.app ? p.onDock(selected.app) : false}
                onOpen={(admin) => openResult(selected, admin)}
                onPin={() => selected.app && togglePin(selected.app)}
                onDockToggle={() => selected.app && (p.onDock(selected.app) ? p.unpinFromDock(selected.app) : p.pinToDock(selected.app))}
                onUninstall={() => selected.app && void uninstall(selected.app)}
              />
            )}
          </div>
        ) : (
          <div ref={body} className="g-scroll-y relative min-h-0 flex-1 overflow-y-auto px-5 pb-4">
            <SectionHead title="Pinned" action={pins.length > COLS * PIN_ROWS ? (allPins ? "Show less" : "Show all") : undefined} onAction={() => setAllPins((v) => !v)} />
            {pins.length === 0 ? (
              <div className="rounded-xl border border-dashed border-card-line px-4 py-5 text-center text-[12.5px] text-dim">
                Right-click an app below and choose Pin to Start.
              </div>
            ) : (
              <div className="grid gap-1" style={{ gridTemplateColumns: `repeat(${COLS}, minmax(0, 1fr))` }}>
                {visiblePins.map((e, i) => (
                  <button
                    key={e.id}
                    type="button"
                    draggable
                    onDragStart={() => (dragFrom.current = i)}
                    onDragOver={(ev) => ev.preventDefault()}
                    onDrop={() => {
                      if (dragFrom.current !== null) setPins(movePin(pins, dragFrom.current, i));
                      dragFrom.current = null;
                    }}
                    onClick={() => done(() => launchEntry(e))}
                    onContextMenu={(ev) => appMenuAt(e, ev)}
                    title={e.name}
                    className="flex flex-col items-center gap-2 rounded-xl px-1 pt-3 pb-2.5 hover:bg-hover"
                  >
                    <AppIcon source={e.icon} name={e.name} size={34} kind={e.kind} />
                    <span className="line-clamp-2 w-full text-center text-[11.5px] leading-tight text-fg">{e.name}</span>
                  </button>
                ))}
              </div>
            )}

            {files.length > 0 && (
              <>
                <SectionHead title="Recommended" action={files.length > 6 ? (moreRecent ? "Less" : "More") : undefined} onAction={() => setMoreRecent((v) => !v)} />
                <div className="grid grid-cols-2 gap-1">
                  {shownFiles.map((f) => (
                    <FileRow key={f.target} f={f} />
                  ))}
                </div>
              </>
            )}

            <div className="mt-5 mb-2 flex items-center justify-between">
              <h2 className="text-[13px] font-semibold text-fg">All</h2>
              <div role="group" aria-label="View" className="flex gap-0.5 rounded-lg bg-track p-0.5">
                {(
                  [
                    ["list", List, "List"],
                    ["grid", LayoutGrid, "Grid"],
                  ] as const
                ).map(([v, Icon, label]) => (
                  <button
                    key={v}
                    type="button"
                    aria-pressed={p.view === v}
                    aria-label={label}
                    onClick={() => p.setView(v)}
                    className={cx("grid h-7 w-8 place-items-center rounded-md", p.view === v ? "bg-accent text-white" : "text-dim hover:bg-hover")}
                  >
                    <Icon size={14} />
                  </button>
                ))}
              </div>
            </div>
            {installed.loading && !apps.length && <div className="px-2 py-4 text-[12.5px] text-dim">Loading apps…</div>}
            {groups.map((g) => (
              <div key={g.letter}>
                <button
                  type="button"
                  ref={(el) => {
                    if (el) letters.current.set(g.letter, el);
                  }}
                  onClick={() => setJump(true)}
                  aria-label={`${g.letter}: jump to a letter`}
                  className="mt-1 mb-0.5 rounded-md px-2.5 py-1 text-[12px] font-semibold text-accent hover:bg-hover"
                >
                  {g.letter}
                </button>
                {p.view === "grid" ? (
                  <div className="grid gap-1" style={{ gridTemplateColumns: `repeat(${COLS}, minmax(0, 1fr))` }}>
                    {g.apps.map((e) => (
                      <button
                        key={e.id}
                        type="button"
                        title={e.name}
                        onClick={() => done(() => launchEntry(e))}
                        onContextMenu={(ev) => appMenuAt(e, ev)}
                        className="flex flex-col items-center gap-1.5 rounded-xl px-1 py-2 hover:bg-hover"
                      >
                        <LazyIcon source={e.icon} name={e.name} size={30} />
                        <span className="w-full truncate text-center text-[11px] text-fg">{e.name}</span>
                      </button>
                    ))}
                  </div>
                ) : (
                  g.apps.map((e) => (
                    <button
                      key={e.id}
                      type="button"
                      onClick={() => done(() => launchEntry(e))}
                      onContextMenu={(ev) => appMenuAt(e, ev)}
                      className="flex w-full items-center gap-3 rounded-lg px-2.5 py-1.5 text-left hover:bg-hover"
                    >
                      <LazyIcon source={e.icon} name={e.name} size={24} />
                      <span className="min-w-0 flex-1 truncate text-[13px] text-fg">{e.name}</span>
                    </button>
                  ))
                )}
              </div>
            ))}
          </div>
        )}

        <footer className="flex items-center justify-between border-t border-line bg-track/40 px-4 py-2">
          <button
            type="button"
            onClick={(e) => openMenu({ kind: "account", ...at(e.currentTarget) })}
            className="flex min-w-0 items-center gap-2.5 rounded-lg px-2 py-1.5 hover:bg-hover"
          >
            {account.data?.picture ? (
              <AppIcon source={account.data.picture} name={account.data.name} size={30} className="rounded-full" />
            ) : (
              <span className="grid h-[30px] w-[30px] place-items-center rounded-full bg-accent text-[13px] font-semibold text-white">
                {(account.data?.name ?? "?").charAt(0).toUpperCase()}
              </span>
            )}
            <span className="truncate text-[13px] text-fg">{account.data?.name ?? ""}</span>
          </button>
          <div className="flex items-center gap-0.5">
            <IconButton icon={FileText} label="Documents" onClick={() => done(() => openTarget("shell:Personal"))} />
            <IconButton icon={Download} label="Downloads" onClick={() => done(() => openTarget("shell:Downloads"))} />
            <IconButton icon={Settings} label="Settings" onClick={() => done(() => openTarget("ms-settings:"))} />
            <IconButton icon={HardDrive} label="File Explorer" onClick={() => done(() => openTarget("shell:MyComputerFolder"))} />
            <span className="mx-1.5 h-5 w-px bg-line" aria-hidden="true" />
            <IconButton icon={Power} label="Power" onClick={(e) => openMenu({ kind: "power", ...at(e.currentTarget) })} />
          </div>
        </footer>

        {jump && (
          <div className="absolute inset-0 z-10 grid place-items-center bg-black/55" onClick={() => setJump(false)}>
            <div className="grid grid-cols-7 gap-1.5" aria-label="Jump to a letter">
              {ALPHABET.map((l) => (
                <button
                  key={l}
                  type="button"
                  disabled={!present.has(l)}
                  onClick={(e) => {
                    e.stopPropagation();
                    goLetter(l);
                  }}
                  className="h-10 w-10 rounded-lg text-[15px] font-semibold text-fg enabled:hover:bg-hover disabled:text-faint"
                >
                  {l}
                </button>
              ))}
            </div>
          </div>
        )}

        {removal && (
          <div className="absolute inset-0 z-20 grid place-items-center bg-black/55" onClick={() => !removal.busy && setRemoval(null)}>
            <div
              role="alertdialog"
              aria-label={`Uninstall ${removal.plan.title || removal.entry.name}`}
              aria-describedby="start-uninstall-note"
              className="w-[340px] rounded-xl border border-card-line bg-card p-4 shadow-[var(--g-card-shadow)]"
              onClick={(e) => e.stopPropagation()}
              onKeyDown={(e) => {
                // Esc closes the question, not Start (a removal under way is left to finish).
                if (e.key !== "Escape") return;
                e.stopPropagation();
                if (!removal.busy) setRemoval(null);
              }}
            >
              <div className="text-[14px] font-semibold text-fg">Uninstall {removal.plan.title || removal.entry.name}?</div>
              <div id="start-uninstall-note" className="mt-1.5 text-[12.5px] text-dim">
                {removal.plan.kind === "store"
                  ? "Windows removes this app and its data for your account."
                  : `Windows lists this as "${removal.plan.title}". Its uninstaller will start.`}
              </div>
              {removal.error && <div className="mt-2 text-[12px] text-warn">{removal.error}</div>}
              <div className="mt-3.5 flex justify-end gap-2">
                {/* Focus starts on Cancel: Enter straight away must not uninstall. */}
                <button type="button" autoFocus disabled={removal.busy} onClick={() => setRemoval(null)} className="h-8 rounded-lg bg-input px-3 text-[13px] text-fg hover:bg-hover disabled:opacity-40">
                  Cancel
                </button>
                <button
                  type="button"
                  disabled={removal.busy}
                  onClick={() => void confirmRemoval()}
                  className="h-8 rounded-lg bg-bad/15 px-3 text-[13px] font-medium text-bad hover:bg-bad/25 disabled:opacity-40"
                >
                  {removal.busy ? "Uninstalling…" : "Uninstall"}
                </button>
              </div>
            </div>
          </div>
        )}

        {menu && (
          <ContextMenu menu={menu} width={WIDTH} height={HEIGHT}>
            {menu.kind === "app" && (
              <AppMenuRows
                entry={menu.entry}
                pinned={isPinned(menu.entry)}
                first={pins[0]?.id === menu.entry.id}
                onDock={p.onDock(menu.entry)}
                onPin={() => togglePin(menu.entry)}
                onFront={() => setPins(movePin(pins, pins.findIndex((x) => x.id === menu.entry.id), 0))}
                onDockToggle={() => (p.onDock(menu.entry) ? p.unpinFromDock(menu.entry) : p.pinToDock(menu.entry))}
                close={() => setMenu(null)}
                onUninstall={() => void uninstall(menu.entry)}
              />
            )}
            {menu.kind === "account" && (
              <>
                <MenuRow icon={UserCog} label="Change account settings" onClick={() => done(() => void runQuick("ms-settings:yourinfo"))} />
                <MenuRow icon={Lock} label="Lock" onClick={() => done(() => void runQuick("power:lock"))} />
                <MenuRow icon={LogOut} label="Sign out" onClick={() => done(() => void runQuick("power:signout"))} />
              </>
            )}
            {menu.kind === "power" &&
              (account.data?.power ?? []).map((it) => <MenuRow key={it.id} icon={Power} label={it.name} onClick={() => done(() => void runQuick(it.id))} />)}
          </ContextMenu>
        )}
      </div>
    </FloatingPanel>
  );
}

/**
 * All apps can be hundreds of rows: an icon is only asked for once its row scrolls near the
 * view, so opening Start costs a screenful of icon lookups, not one per installed app.
 */
function LazyIcon({ source, name, size }: { source: string; name: string; size: number }) {
  const ref = useRef<HTMLSpanElement>(null);
  const [seen, setSeen] = useState(false);
  useEffect(() => {
    const el = ref.current;
    if (!el || seen) return;
    const io = new IntersectionObserver(
      (entries) => {
        if (entries.some((x) => x.isIntersecting)) {
          setSeen(true);
          io.disconnect();
        }
      },
      { rootMargin: "200px 0px" },
    );
    io.observe(el);
    return () => io.disconnect();
  }, [seen]);
  return (
    <span ref={ref} className="grid shrink-0 place-items-center" style={{ width: size, height: size }}>
      {seen ? <AppIcon source={source} name={name} size={size} /> : <span className="rounded-[22%] bg-track" style={{ width: size * 0.86, height: size * 0.86 }} />}
    </span>
  );
}

function Heading({ children }: { children: ReactNode }) {
  return <div className="px-2.5 pt-3 pb-1 text-[11.5px] font-semibold text-dim">{children}</div>;
}

function SectionHead({ title, action, onAction }: { title: string; action?: string; onAction: () => void }) {
  return (
    <div className="mt-2 mb-1.5 flex items-center justify-between first:mt-0">
      <h2 className="text-[13px] font-semibold text-fg">{title}</h2>
      {action && (
        <button type="button" onClick={onAction} className="flex items-center gap-0.5 rounded-md px-2 py-1 text-[12px] text-accent hover:bg-hover">
          {action}
          <ChevronRight size={13} />
        </button>
      )}
    </div>
  );
}

function Row({ icon, label, onClick }: { icon: ReactNode; label: string; onClick: () => void }) {
  return (
    <button type="button" onClick={onClick} className="flex w-full items-center gap-3 rounded-lg px-2.5 py-2 text-left text-[13px] text-fg hover:bg-hover">
      <span className="grid w-6 place-items-center text-dim">{icon}</span>
      <span className="min-w-0 flex-1 truncate">{label}</span>
    </button>
  );
}

function ResultIcon({ r, size }: { r: SearchResult; size: number }) {
  if (r.kind === "setting") {
    return (
      <span className="grid shrink-0 place-items-center rounded-lg bg-track text-dim" style={{ width: size, height: size }}>
        <Settings size={Math.round(size * 0.55)} />
      </span>
    );
  }
  return <AppIcon source={r.icon} name={r.name} size={size} kind={r.kind === "file" ? (r.file?.kind === "folder" ? "folder" : "file") : "app"} />;
}

function ResultRow({
  r,
  big,
  active,
  onHover,
  onOpen,
  onMenu,
}: {
  r: SearchResult;
  big?: boolean;
  active: boolean;
  onHover: () => void;
  onOpen: () => void;
  onMenu: (e: AppEntry, ev: React.MouseEvent) => void;
}) {
  return (
    <button
      type="button"
      role="option"
      aria-selected={active}
      onMouseEnter={onHover}
      onClick={onOpen}
      onContextMenu={(ev) => (r.app ? onMenu(r.app, ev) : ev.preventDefault())}
      className={cx("flex w-full items-center gap-3 rounded-lg px-2.5 text-left", big ? "py-2.5" : "py-1.5", active ? "bg-accent/20" : "hover:bg-hover")}
    >
      <ResultIcon r={r} size={big ? 36 : 24} />
      <span className="flex min-w-0 flex-col">
        <span className={cx("truncate text-fg", big ? "text-[14px] font-semibold" : "text-[13px]")}>{r.name}</span>
        <span className="truncate text-[11.5px] text-dim">{r.sub}</span>
      </span>
    </button>
  );
}

function Detail({
  r,
  pinned,
  onDock,
  onOpen,
  onPin,
  onDockToggle,
  onUninstall,
}: {
  r: SearchResult;
  pinned: boolean;
  onDock: boolean;
  onOpen: (admin: boolean) => void;
  onPin: () => void;
  onDockToggle: () => void;
  onUninstall: () => void;
}) {
  const a = r.app;
  const exe = exeOf(a);
  const jump = useService<JumpList>("apps", "jump_list", { aumid: a?.aumid ?? undefined, exe: a?.exe ?? undefined, limit: 5 }, { enabled: !!a });
  const location = r.kind === "file" ? r.target : exe;
  const recentRows = jump.data ? [...jump.data.pinned, ...jump.data.recent].slice(0, 5) : [];
  return (
    <aside className="g-scroll-y flex w-[236px] shrink-0 flex-col overflow-y-auto rounded-xl border border-card-line bg-track/40 px-3 py-4">
      <div className="flex flex-col items-center gap-1.5 border-b border-line pb-3 text-center">
        <ResultIcon r={r} size={52} />
        <div className="mt-1 line-clamp-2 text-[14.5px] font-semibold text-fg">{r.name}</div>
        <div className="text-[11.5px] text-dim">{r.kind === "app" ? "App" : r.kind === "setting" ? "Settings" : r.file?.kind === "folder" ? "Folder" : "File"}</div>
      </div>
      <div className="flex flex-col pt-2">
        <MenuRow icon={ExternalLink} label="Open" onClick={() => onOpen(false)} />
        {exe && <MenuRow icon={ShieldCheck} label="Run as administrator" onClick={() => onOpen(true)} />}
        {location && <MenuRow icon={FolderOpen} label="Open file location" onClick={() => done(() => reveal(location))} />}
        {a && <MenuRow icon={pinned ? PinOff : Pin} label={pinned ? "Unpin from Start" : "Pin to Start"} onClick={onPin} />}
        {a && <MenuRow icon={onDock ? PinOff : Pin} label={onDock ? "Unpin from dock" : "Pin to dock"} onClick={onDockToggle} />}
        {a && <MenuRow icon={Trash2} label="Uninstall" danger onClick={onUninstall} />}
      </div>
      {recentRows.length > 0 && (
        <>
          <div className="px-2 pt-3 pb-1 text-[11.5px] font-semibold text-dim">Recent</div>
          {recentRows.map((it) => (
            <button
              key={it.title + it.target + (it.args ?? "")}
              type="button"
              onClick={() => done(() => openTarget(it.target, it.args))}
              className="flex items-center gap-2 truncate rounded-md px-2 py-1.5 text-left text-[12.5px] text-fg hover:bg-hover"
            >
              <AppIcon source={it.icon || a?.icon} name={it.title} size={16} kind="file" />
              <span className="truncate">{it.title}</span>
            </button>
          ))}
        </>
      )}
    </aside>
  );
}

function FileRow({ f }: { f: RecentItem }) {
  return (
    <button
      type="button"
      onClick={() => done(() => openTarget(f.target))}
      onContextMenu={(e) => {
        e.preventDefault();
        done(() => reveal(f.target));
      }}
      title={`${f.target}\nRight-click: open file location`}
      className="flex min-w-0 items-center gap-3 rounded-lg px-2.5 py-2 text-left hover:bg-hover"
    >
      <AppIcon source={f.icon} name={f.name} size={30} kind={f.kind === "folder" ? "folder" : "file"} />
      <span className="flex min-w-0 flex-col">
        <span className="truncate text-[12.5px] text-fg">{f.name}</span>
        <span className="truncate text-[11px] text-dim">{when(f.at)}</span>
      </span>
    </button>
  );
}

function IconButton({ icon: Icon, label, onClick }: { icon: LucideIcon; label: string; onClick: (e: React.MouseEvent<HTMLButtonElement>) => void }) {
  return (
    <button type="button" aria-label={label} title={label} onClick={onClick} className="grid h-9 w-9 place-items-center rounded-lg text-dim hover:bg-hover hover:text-fg">
      <Icon size={17} />
    </button>
  );
}

function MenuRow({ icon: Icon, label, danger, onClick }: { icon: LucideIcon; label: string; danger?: boolean; onClick: () => void }) {
  return (
    <button
      type="button"
      onClick={onClick}
      className={cx("flex w-full items-center gap-2.5 rounded-md px-2.5 py-1.5 text-left text-[13px] hover:bg-hover", danger ? "text-bad" : "text-fg")}
    >
      <Icon size={14} className={danger ? "text-bad" : "text-dim"} />
      <span className="min-w-0 flex-1 truncate">{label}</span>
    </button>
  );
}

const MENU_W = 236;

function ContextMenu({ menu, width, height, children }: { menu: Menu; width: number; height: number; children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  const [h, setH] = useState(0);
  useEffect(() => setH(ref.current?.offsetHeight ?? 0), [menu]);
  // App menus open at the pointer; the footer's menus grow upwards from their button.
  const up = menu.kind !== "app" || menu.y + h > height - 8;
  const left = Math.max(8, Math.min(menu.x, width - MENU_W - 8));
  const top = up ? Math.max(8, menu.y - h - 4) : menu.y;
  return (
    <div
      ref={ref}
      data-start-menu
      role="menu"
      className="g-panel absolute z-20 flex flex-col p-1 shadow-xl"
      style={{ left, top, width: MENU_W, visibility: h ? "visible" : "hidden" }}
    >
      {children}
    </div>
  );
}

function AppMenuRows({
  entry,
  pinned,
  first,
  onDock,
  onPin,
  onFront,
  onDockToggle,
  close,
  onUninstall,
}: {
  entry: AppEntry;
  pinned: boolean;
  first: boolean;
  onDock: boolean;
  onPin: () => void;
  onFront: () => void;
  onDockToggle: () => void;
  close: () => void;
  onUninstall: () => void;
}) {
  const exe = exeOf(entry);
  const jump = useService<JumpList>("apps", "jump_list", { aumid: entry.aumid ?? undefined, exe: entry.exe ?? undefined, limit: 5 });
  const recentRows = jump.data ? [...jump.data.pinned, ...jump.data.recent].slice(0, 5) : [];
  const then = (fn: () => void) => () => {
    close();
    fn();
  };
  return (
    <>
      <div className="flex items-center gap-2 px-2.5 pt-1.5 pb-1">
        <AppIcon source={entry.icon} name={entry.name} size={18} />
        <span className="truncate text-[12.5px] font-semibold text-fg">{entry.name}</span>
      </div>
      {recentRows.length > 0 && (
        <>
          <div className="px-2.5 pt-1.5 pb-0.5 text-[10.5px] font-semibold tracking-wide text-dim uppercase">Recent</div>
          {recentRows.map((it) => (
            <button
              key={it.title + it.target + (it.args ?? "")}
              type="button"
              onClick={() => done(() => openTarget(it.target, it.args))}
              className="flex items-center gap-2.5 truncate rounded-md px-2.5 py-1.5 text-left text-[12.5px] text-fg hover:bg-hover"
            >
              <AppIcon source={it.icon || entry.icon} name={it.title} size={14} kind="file" />
              <span className="truncate">{it.title}</span>
            </button>
          ))}
          <div className="my-1 border-t border-line" />
        </>
      )}
      <MenuRow icon={pinned ? PinOff : Pin} label={pinned ? "Unpin from Start" : "Pin to Start"} onClick={then(onPin)} />
      {pinned && !first && <MenuRow icon={ArrowUpToLine} label="Move to front" onClick={then(onFront)} />}
      <MenuRow icon={onDock ? PinOff : Pin} label={onDock ? "Unpin from dock" : "Pin to dock"} onClick={then(onDockToggle)} />
      <div className="my-1 border-t border-line" />
      {exe && <MenuRow icon={ShieldCheck} label="Run as administrator" onClick={() => done(() => launchEntry(entry, { admin: true }))} />}
      {exe && <MenuRow icon={FolderOpen} label="Open file location" onClick={() => done(() => reveal(exe))} />}
      <MenuRow icon={Trash2} label="Uninstall" danger onClick={onUninstall} />
    </>
  );
}
