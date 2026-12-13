import { ChevronDown, ChevronRight } from "lucide-react";
import { Fragment, useEffect, useState } from "react";
import { call, useService } from "../../../core/backend";
import type { Anchor } from "../../../dock/ui";
import { FloatingPanel, MenuDivider, MenuItem, usePopup } from "../shared/popups";
import type { QuickMenu as QuickMenuData } from "../types";

const run = (id: string) => call("apps", "quick_menu_run", { id }).catch((e) => console.warn("quick menu:", e));

/**
 * The Start button's right-click menu: the rows of Windows' Win+X menu (names from the system,
 * so in its language), opened above the dock's Start button rather than where Windows would put
 * its own. If the rows can't be read, Windows' menu opens instead.
 */
export function QuickMenu({ anchor, keepOpenOn }: { anchor: Anchor; keepOpenOn: () => Element | null }) {
  const menu = useService<QuickMenuData>("apps", "quick_menu_items");
  const [powerOpen, setPowerOpen] = useState(false);
  const failed = !!menu.error;
  useEffect(() => {
    if (!failed) return;
    usePopup.setState({ open: null });
    call("apps", "quick_menu").catch(() => {});
  }, [failed]);
  const data = menu.data;
  if (!data || failed) return null;
  const last = data.groups.length - 1;
  return (
    <FloatingPanel id="apps-quick-menu" anchor={anchor} width={244} className="py-1" keepOpenOn={keepOpenOn}>
      <div className="g-scroll-y min-h-0 overflow-y-auto">
        {data.groups.map((group, gi) => (
          <Fragment key={gi}>
            {gi > 0 && <MenuDivider />}
            {/* As in Windows: "Shut down or sign out" heads the last group (Desktop). */}
            {gi === last && data.power.length > 0 && (
              <>
                <button
                  type="button"
                  aria-expanded={powerOpen}
                  className="mx-1 flex w-[calc(100%-8px)] items-center gap-2.5 rounded-md px-2.5 py-1.5 text-left text-[13px] text-fg hover:bg-hover"
                  onClick={() => setPowerOpen((v) => !v)}
                >
                  <span className="min-w-0 flex-1 truncate">Shut down or sign out</span>
                  {powerOpen ? <ChevronDown size={14} className="text-dim" /> : <ChevronRight size={14} className="text-dim" />}
                </button>
                {powerOpen && (
                  <div className="pl-3">
                    {data.power.map((it) => (
                      <MenuItem key={it.id} label={it.name} onSelect={() => void run(it.id)} />
                    ))}
                  </div>
                )}
              </>
            )}
            {group.map((it) => (
              <MenuItem key={it.id} label={it.name} onSelect={() => void run(it.id)} />
            ))}
          </Fragment>
        ))}
      </div>
    </FloatingPanel>
  );
}
