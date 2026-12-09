import { useCallback, useEffect, useRef, useState } from "react";
import { Check, Gauge, Globe, Loader2 } from "lucide-react";
import { Button } from "./ui/button";
import { displayName, flagOf, sameEntry, transportOf, type Server } from "../lib/vless";
import { pingServers } from "../lib/ipc";
import { cn } from "../lib/utils";
import { useI18n } from "../i18n";

/** Latencies are worth re-measuring after this long. */
const PING_TTL_MS = 60_000;

type Pings = Map<string, number | null>;

const keyOf = (s: Server) => `${s.address}:${s.port}`;

// Measured once per app session and shared between openings of the list.
let cache: { at: number; pings: Pings } | null = null;

function LatencyBadge({ ms, pending }: { ms: number | null | undefined; pending: boolean }) {
  const { t } = useI18n();
  if (pending && ms === undefined) {
    return <span className="h-1.5 w-8 animate-pulse rounded-full bg-fg-muted/20" aria-hidden />;
  }
  if (ms === undefined) return null;
  if (ms === null) {
    return <span className="text-[11px] text-danger/80">{t("health.down")}</span>;
  }
  const tone = ms < 150 ? "bg-ok" : ms < 400 ? "bg-warn" : "bg-danger";
  return (
    <span className="flex items-center gap-1.5 text-[11px] text-fg-muted tabular-nums">
      <span className={cn("size-1.5 rounded-full", tone)} aria-hidden />
      {t("health.ms", { ms })}
    </span>
  );
}

function Flag({ server }: { server: Server }) {
  const flag = flagOf(server);
  return (
    <span className="grid w-6 shrink-0 place-items-center text-[17px] leading-none" aria-hidden>
      {flag ?? <Globe className="h-3.5 w-3.5 text-fg-muted" />}
    </span>
  );
}

/**
 * Subscription servers, picked straight from the home screen. Lives inside the
 * connection card and slides open below its status row.
 */
export function ServerPicker({ open, servers, current, switching, onSelect }: {
  open: boolean;
  servers: Server[];
  current: Server;
  /** The entry being switched to, while the connection restarts. */
  switching: Server | null;
  onSelect: (server: Server) => void;
}) {
  const { t } = useI18n();
  const [pings, setPings] = useState<Pings>(() => cache?.pings ?? new Map());
  const [measuring, setMeasuring] = useState(false);
  const listRef = useRef<HTMLDivElement>(null);

  const measure = useCallback(async () => {
    setMeasuring(true);
    try {
      const results = await pingServers(servers);
      const next: Pings = new Map(servers.map((s, i) => [keyOf(s), results[i] ?? null]));
      cache = { at: Date.now(), pings: next };
      setPings(next);
    } catch {
      // A failed measurement only leaves the badges empty.
    } finally {
      setMeasuring(false);
    }
  }, [servers]);

  useEffect(() => {
    if (!open) return;
    if (!cache || Date.now() - cache.at > PING_TTL_MS) void measure();
    // Bring the current server into view once the panel has started to open.
    const id = window.setTimeout(() => {
      listRef.current
        ?.querySelector<HTMLElement>("[aria-checked='true']")
        ?.scrollIntoView({ block: "nearest" });
    }, 120);
    return () => window.clearTimeout(id);
  }, [open, measure]);

  return (
    <div
      className={cn(
        "grid transition-[grid-template-rows,opacity] duration-200 ease-out",
        open ? "grid-rows-[1fr] opacity-100" : "grid-rows-[0fr] opacity-0",
      )}
      inert={!open}
    >
      <div className="min-h-0 overflow-hidden">
        <div className="border-t border-border">
          <div className="flex h-9 items-center justify-between pr-2 pl-4">
            <span className="text-[11px] font-medium tracking-wide text-fg-muted uppercase">
              {t("picker.title", { n: servers.length })}
            </span>
            <Button
              variant="ghost"
              size="sm"
              className="h-7 gap-1.5 px-2 text-[11px] text-fg-muted"
              disabled={measuring}
              onClick={() => void measure()}
              title={t("picker.measure")}
            >
              {measuring ? <Loader2 className="h-3 w-3 animate-spin" /> : <Gauge className="h-3 w-3" />}
              {t("picker.measure")}
            </Button>
          </div>

          <div ref={listRef} role="radiogroup" aria-label={t("picker.title", { n: servers.length })}
            className="thin-scroll max-h-72 overflow-y-auto px-2 pb-2">
            {servers.map((server, index) => {
              const active = sameEntry(server, current);
              const pending = switching !== null && sameEntry(server, switching);
              return (
                <button
                  key={`${keyOf(server)}-${server.label}-${index}`}
                  type="button"
                  role="radio"
                  aria-checked={active}
                  disabled={switching !== null}
                  onClick={() => !active && onSelect(server)}
                  className={cn(
                    "group relative flex h-9 w-full items-center gap-3 rounded-xl px-2 text-left transition-colors",
                    "focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none",
                    active ? "bg-selected" : "hover:bg-bg-elevated",
                    switching !== null && !pending && "opacity-50",
                  )}
                >
                  <Flag server={server} />
                  <span className={cn("min-w-0 flex-1 truncate text-[13px]", active ? "font-medium text-fg" : "text-fg/85")}>
                    {displayName(server)}
                  </span>
                  <span className="hidden shrink-0 text-[9px] tracking-wider text-fg-muted/70 uppercase group-hover:inline">
                    {transportOf(server)}
                  </span>
                  <LatencyBadge ms={pings.get(keyOf(server))} pending={measuring} />
                  <span className="flex w-4 shrink-0 justify-center">
                    {pending ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin text-ok" />
                    ) : active ? (
                      <Check className="h-4 w-4 text-ok" strokeWidth={2.5} />
                    ) : null}
                  </span>
                </button>
              );
            })}
          </div>
        </div>
      </div>
    </div>
  );
}
