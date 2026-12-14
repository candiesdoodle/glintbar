import { Lock, RefreshCw, Wifi, WifiHigh, WifiLow } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { BackendError, call, useService } from "../../../core/backend";
import { useInterval } from "../../../core/useVisible";
import { describeError } from "../../../core/http";
import { Button, ListRow, Section, Skeleton, TextInput, cx } from "../../../ui";
import type { WifiAccess, WifiNetwork } from "../shared/types";

/** Rows shown before "Show all". */
const FIRST = 5;

function signalIcon(signal: number) {
  if (signal >= 65) return Wifi;
  if (signal >= 35) return WifiHigh;
  return WifiLow;
}

export function networkNote(n: WifiNetwork): string {
  if (n.connected) return "Connected";
  if (n.known) return "Saved";
  if (!n.canJoin) return "Sign-in needed";
  return n.secured ? "Secured" : "Open";
}

/** What pressing a network's row does. */
export function rowAction(n: WifiNetwork): "leave" | "saved" | "join" | "password" | "windows" {
  if (n.connected) return "leave";
  // A saved network opens its row: Connect, or Forget (as in Windows' own list).
  if (n.known) return "saved";
  if (!n.canJoin) return "windows";
  return n.secured ? "password" : "join";
}

const openLocation = () => call("shell", "open", { target: "ms-settings:privacy-location" }).catch(() => {});
const openWindowsList = () => call("shell", "open", { target: "ms-availablenetworks:" }).catch(() => {});

/**
 * Networks in range while Wi-Fi is on: press one to join it (saved and open networks at once, a
 * new secured one after its password) or to leave the one in use.
 */
export function WifiSection({ on, onChanged }: { on: boolean; onChanged: () => void }) {
  const list = useService<WifiNetwork[]>("system", "wifi_networks", { scan: false }, { refreshMs: 10_000, enabled: on });
  const [open, setOpen] = useState<string | null>(null);
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState<string | null>(null);
  const [busyNote, setBusyNote] = useState("Connecting…");
  const [note, setNote] = useState<string | null>(null);
  const [all, setAll] = useState(false);
  const [looking, setLooking] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const refresh = list.refresh;

  /** Asks the adapter to look again; its results arrive a few seconds later. */
  const scan = () => {
    setLooking(true);
    call("system", "wifi_networks", { scan: true }).catch(() => {});
    clearTimeout(timer.current);
    timer.current = setTimeout(() => {
      setLooking(false);
      refresh();
    }, 3500);
  };
  useEffect(() => {
    if (on) scan();
    return () => clearTimeout(timer.current);
    // Once per switch-on: `scan` only uses stable setters and `refresh`.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [on]);

  // Windows withholds the list while this app may not use location. Keep asking quietly: the
  // list appears by itself once that changes (in Settings, or through Windows' prompt below).
  const denied = on && list.error instanceof BackendError && list.error.code === "denied" && !list.data;
  const [asking, setAsking] = useState(false);
  const [access, setAccess] = useState<WifiAccess["status"] | null>(null);
  useInterval(refresh, denied && !asking ? 4000 : null);
  useEffect(() => {
    if (!denied) return;
    call<WifiAccess>("system", "wifi_access", { ask: false })
      .then((a) => setAccess(a.status))
      .catch(() => setAccess(null));
    const onFocus = () => refresh();
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [denied, refresh]);
  /** Windows' own prompt; where it has none to show, its Location page. */
  const allow = async () => {
    setAsking(true);
    try {
      const a = await call<WifiAccess>("system", "wifi_access", { ask: true });
      setAccess(a.status);
      if (!a.allowed) openLocation();
    } catch {
      openLocation();
    } finally {
      setAsking(false);
      scan();
    }
  };

  if (!on) return null;

  const act = async (ssid: string, run: () => Promise<unknown>, doing = "Working…") => {
    setBusyNote(doing);
    setBusy(ssid);
    setNote(null);
    try {
      await run();
      setOpen(null);
      setPassword("");
    } catch (e) {
      setNote(e instanceof BackendError && e.message ? e.message : describeError(e));
    } finally {
      setBusy(null);
      refresh();
      onChanged();
    }
  };
  const join = (n: WifiNetwork, pw?: string) => void act(n.ssid, () => call("system", "wifi_join", { ssid: n.ssid, password: pw }), "Connecting…");
  const press = (n: WifiNetwork) => {
    setNote(null);
    setPassword("");
    const action = rowAction(n);
    if (action === "join") {
      setOpen(null);
      join(n);
    } else setOpen(open === n.ssid ? null : n.ssid);
  };

  const networks = list.data ?? [];
  const shown = all ? networks : networks.slice(0, FIRST);
  return (
    <Section
      title={
        <span className="flex items-center justify-between">
          Wi-Fi networks
          <button type="button" title="Look again" aria-label="Look for networks again" onClick={scan} className="rounded p-0.5 text-faint hover:text-fg">
            <RefreshCw size={12} className={cx(looking && "animate-spin")} />
          </button>
        </span>
      }
      className="mt-3 mb-0"
    >
      <div className="-mx-2 py-1">
        {list.loading && !list.data && !list.error && (
          <div className="flex flex-col gap-2 px-2 py-1.5">
            <Skeleton className="h-4 w-44" />
            <Skeleton className="h-4 w-32" />
          </div>
        )}
        {shown.map((n) => {
          const action = rowAction(n);
          const joining = busy === n.ssid;
          return (
            <div key={n.ssid}>
              <ListRow
                icon={signalIcon(n.signal)}
                title={n.ssid}
                subtitle={joining ? busyNote : networkNote(n)}
                onClick={busy ? undefined : () => press(n)}
                className={cx(n.connected && "[&>svg]:text-accent", joining && "animate-pulse")}
                right={n.secured ? <Lock size={12} aria-label="Secured" /> : ""}
              />
              {open === n.ssid && !joining && (
                <div className="flex items-center gap-2 px-2 pt-0.5 pb-2">
                  {action === "password" && (
                    <>
                      <TextInput
                        type="password"
                        autoFocus
                        value={password}
                        placeholder="Password"
                        aria-label={`Password for ${n.ssid}`}
                        onChange={(e) => setPassword(e.target.value)}
                        onKeyDown={(e) => {
                          if (e.key === "Enter" && password.length >= 8) join(n, password);
                        }}
                      />
                      <Button size="sm" variant="primary" disabled={password.length < 8} onClick={() => join(n, password)}>
                        Connect
                      </Button>
                    </>
                  )}
                  {action === "saved" && (
                    <Button size="sm" variant="primary" onClick={() => join(n)}>
                      Connect
                    </Button>
                  )}
                  {action === "leave" && (
                    <Button size="sm" onClick={() => void act(n.ssid, () => call("system", "wifi_leave"), "Disconnecting…")}>
                      Disconnect
                    </Button>
                  )}
                  {n.known && (action === "saved" || action === "leave") && (
                    <Button
                      size="sm"
                      variant="ghost"
                      title="Remove the saved password; joining again asks for it"
                      onClick={() => void act(n.ssid, () => call("system", "wifi_forget", { ssid: n.ssid }), "Forgetting…")}
                    >
                      Forget
                    </Button>
                  )}
                  {action === "windows" && (
                    <>
                      <span className="min-w-0 flex-1 text-[11.5px] text-dim">This network signs in with an account.</span>
                      <Button size="sm" onClick={openWindowsList}>
                        Open in Windows
                      </Button>
                    </>
                  )}
                </div>
              )}
            </div>
          );
        })}
        {networks.length > FIRST && (
          <button type="button" onClick={() => setAll(!all)} className="w-full rounded-lg px-2 py-1.5 text-left text-[12px] text-dim hover:bg-hover hover:text-fg">
            {all ? "Show fewer" : `Show all ${networks.length}`}
          </button>
        )}
        {list.data && networks.length === 0 && <div className="px-2 py-1.5 text-[12px] text-dim">No networks in range.</div>}
        {note && <div className="px-2 py-1.5 text-[12px] text-warn">{note}</div>}
        {denied && (
          <div className="flex flex-col items-start gap-2 px-2 py-1.5 text-[12px] text-dim">
            <span>
              Windows shows Wi-Fi networks only to apps that may use location.{" "}
              {access === "off"
                ? "Location is off for this PC, or switched off by a policy. Windows' own list still works."
                : access === "denied"
                  ? "Turn on Location services, and Let desktop apps access your location, in Settings."
                  : "Allow it here; the list appears as soon as Windows agrees."}
            </span>
            <div className="flex flex-wrap gap-2">
              {access === "off" ? (
                <Button size="sm" variant="primary" onClick={openWindowsList}>
                  Windows Wi-Fi list
                </Button>
              ) : (
                <Button size="sm" variant="primary" disabled={asking} onClick={() => void allow()}>
                  {asking ? "Waiting for Windows…" : "Allow access"}
                </Button>
              )}
              <Button size="sm" onClick={scan}>
                Try again
              </Button>
              <Button size="sm" variant="ghost" onClick={openLocation}>
                Location settings
              </Button>
              {access !== "off" && (
                <Button size="sm" variant="ghost" onClick={openWindowsList}>
                  Windows Wi-Fi list
                </Button>
              )}
            </div>
          </div>
        )}
        {list.error && !list.data && !denied && (
          <div className="flex flex-col items-start gap-2 px-2 py-1.5 text-[12px] text-dim">
            The network list failed: {describeError(list.error)}
            <div className="flex gap-2">
              <Button size="sm" onClick={scan}>
                Try again
              </Button>
              <Button size="sm" variant="ghost" onClick={openWindowsList}>
                Windows Wi-Fi list
              </Button>
            </div>
          </div>
        )}
      </div>
    </Section>
  );
}
