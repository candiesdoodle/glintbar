import { Lock, RefreshCw, Wifi, WifiHigh, WifiLow } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { BackendError, call, useService } from "../../../core/backend";
import { describeError } from "../../../core/http";
import { Button, ListRow, Section, Skeleton, TextInput, cx } from "../../../ui";
import type { WifiNetwork } from "../shared/types";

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
export function rowAction(n: WifiNetwork): "leave" | "join" | "password" | "windows" {
  if (n.connected) return "leave";
  if (n.known) return "join";
  if (!n.canJoin) return "windows";
  return n.secured ? "password" : "join";
}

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

  if (!on) return null;

  const act = async (ssid: string, run: () => Promise<unknown>) => {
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
  const join = (n: WifiNetwork, pw?: string) => void act(n.ssid, () => call("system", "wifi_join", { ssid: n.ssid, password: pw }));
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
  const denied = list.error instanceof BackendError && list.error.code === "denied";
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
                subtitle={joining ? (action === "leave" ? "Disconnecting…" : "Connecting…") : networkNote(n)}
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
                  {action === "leave" && (
                    <Button size="sm" onClick={() => void act(n.ssid, () => call("system", "wifi_leave"))}>
                      Disconnect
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
        {list.error && !list.data && (
          <div className="flex flex-col items-start gap-2 px-2 py-1.5 text-[12px] text-dim">
            {denied ? "Windows lists Wi-Fi networks only while location is on, for desktop apps too." : `The network list failed: ${describeError(list.error)}`}
            <div className="flex gap-2">
              {denied && (
                <Button size="sm" onClick={() => call("shell", "open", { target: "ms-settings:privacy-location" }).catch(() => {})}>
                  Location settings
                </Button>
              )}
              <Button size="sm" variant={denied ? "ghost" : "secondary"} onClick={openWindowsList}>
                Windows Wi-Fi list
              </Button>
            </div>
          </div>
        )}
      </div>
    </Section>
  );
}
