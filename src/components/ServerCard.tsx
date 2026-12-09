import { useState } from "react";
import { Check, Download, Loader2, RefreshCw, X } from "lucide-react";
import { Button } from "./ui/button";
import { Field, Input } from "./ui/input";
import { Card } from "./ui/card";
import { NumericInput } from "./ui/numeric-input";
import { displayName, emptyServer, flagOf, sameEntry, transportOf, type Server, type Subscription } from "../lib/vless";
import { parseLink, refreshSubscription, setSubscription, type Status } from "../lib/ipc";
import { cn } from "../lib/utils";
import { useI18n } from "../i18n";

interface ServerCardProps {
  server: Server | null;
  subscription: Subscription | null;
  /** Picks another server of the subscription. */
  onSelect: (server: Server) => void;
  /** Saves a hand-entered server; this turns the subscription off. */
  onSaveManual: (server: Server) => void;
  onStatus: (status: Status) => void;
}

const isSubscriptionUrl = (value: string) => /^https?:\/\//i.test(value.trim());

export function ServerCard({ server, subscription, onSelect, onSaveManual, onStatus }: ServerCardProps) {
  const { t, lang } = useI18n();
  const [editing, setEditing] = useState(server === null);
  const [draft, setDraft] = useState<Server>(server ?? emptyServer());
  const [link, setLink] = useState(subscription?.url ?? "");
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);

  async function load() {
    setError(null);
    if (isSubscriptionUrl(link)) {
      setLoading(true);
      try {
        onStatus(await setSubscription(link.trim()));
        setEditing(false);
      } catch (err) {
        setError(String(err));
      } finally {
        setLoading(false);
      }
      return;
    }
    try {
      setDraft(await parseLink(link));
    } catch (err) {
      setError(String(err));
    }
  }

  async function refresh() {
    setError(null);
    setLoading(true);
    try {
      onStatus(await refreshSubscription());
    } catch (err) {
      setError(String(err));
    } finally {
      setLoading(false);
    }
  }

  function save() {
    if (!draft.address.trim()) return setError(t("server.needAddress"));
    if (!draft.uuid.trim()) return setError(t("server.needUuid"));
    setError(null);
    onSaveManual({ ...draft, label: draft.label.trim() || draft.address.trim() });
    setEditing(false);
  }

  function startEditing() {
    setDraft(server ?? emptyServer());
    setLink(subscription?.url ?? "");
    setError(null);
    setEditing(true);
  }

  const errorLine = error ? <p className="px-4 pb-3 text-xs text-danger">{error}</p> : null;

  if (!editing && server && subscription) {
    const updated = subscription.updated_at
      ? new Date(subscription.updated_at * 1000).toLocaleString(lang, { dateStyle: "short", timeStyle: "short" })
      : "—";
    return (
      <Card
        title={subscription.title || t("server.subscription")}
        aside={
          <div className="-mr-2 flex items-center gap-1">
            <Button
              variant="ghost"
              size="icon"
              className="h-7 w-7"
              aria-label={t("server.refresh")}
              title={t("server.refresh")}
              disabled={loading}
              onClick={() => void refresh()}
            >
              <RefreshCw className={cn("h-3.5 w-3.5", loading && "animate-spin")} />
            </Button>
            <Button variant="ghost" size="sm" className="h-7" onClick={startEditing}>
              {t("server.edit")}
            </Button>
          </div>
        }
      >
        <p className="border-b border-border px-4 py-2 text-[11px] text-fg-muted">
          {t("server.count", { n: subscription.servers.length })} · {t("server.updated", { time: updated })}
        </p>
        {errorLine}
        <div className="thin-scroll max-h-80 overflow-y-auto py-1" role="radiogroup">
          {subscription.servers.map((entry, index) => {
            const active = sameEntry(entry, server);
            return (
              <button
                key={`${entry.label}-${entry.address}-${index}`}
                type="button"
                role="radio"
                aria-checked={active}
                onClick={() => !active && onSelect(entry)}
                className={cn(
                  "flex w-full items-center gap-3 px-4 py-2 text-left transition-colors hover:bg-bg-elevated",
                  active && "bg-bg-elevated",
                )}
              >
                <span className="flex h-4 w-4 shrink-0 items-center justify-center">
                  {active ? <Check className="h-4 w-4 text-ok" strokeWidth={2.5} /> : null}
                </span>
                <span className="w-5 shrink-0 text-center text-[15px] leading-none" aria-hidden>{flagOf(entry)}</span>
                <span className={cn("truncate text-sm", active ? "text-fg" : "text-fg-muted")}>{displayName(entry)}</span>
                <span className="ml-auto shrink-0 rounded-full bg-bg-elevated px-2 py-0.5 text-[10px] tracking-wider text-fg-muted uppercase">
                  {transportOf(entry)}
                </span>
              </button>
            );
          })}
        </div>
      </Card>
    );
  }

  if (!editing && server) {
    return (
      <Card
        title={t("server.title")}
        aside={
          <Button variant="ghost" size="sm" className="-mr-2 h-7" onClick={startEditing}>
            {t("server.edit")}
          </Button>
        }
      >
        <div className="flex min-h-14 items-center gap-3 px-4 py-3">
          <span className="truncate text-sm text-fg">{server.label}</span>
          <span className="truncate font-mono text-xs text-fg-muted">
            {server.address}:{server.port}
          </span>
          <span className="ml-auto shrink-0 rounded-full bg-bg-elevated px-2 py-0.5 text-[10px] tracking-wider text-fg-muted uppercase">
            {transportOf(server)}
          </span>
        </div>
      </Card>
    );
  }

  return (
    <Card
      title={t("server.title")}
      aside={
        server ? (
          <Button
            variant="ghost"
            size="icon"
            className="-mr-2 h-7 w-7"
            aria-label={t("server.cancel")}
            onClick={() => {
              setEditing(false);
              setError(null);
            }}
          >
            <X className="h-3.5 w-3.5" />
          </Button>
        ) : null
      }
    >
      <div className="flex flex-col gap-4 px-4 py-4">
        <Field label={t("server.pasteLink")} hint="https://… · vless://…">
          <div className="flex gap-2">
            <Input
              value={link}
              onChange={(e) => setLink(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && void load()}
              placeholder="https://… / vless://uuid@host:port?…"
              spellCheck={false}
              className="font-mono text-xs"
            />
            <Button
              variant="outline"
              size="sm"
              className="h-9 shrink-0"
              disabled={loading || !link.trim()}
              onClick={() => void load()}
            >
              {loading ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Download className="h-3.5 w-3.5" />}
              {t("server.parse")}
            </Button>
          </div>
        </Field>

        <div className="grid grid-cols-2 gap-x-3 gap-y-4">
          <Field label={t("server.name")}>
            <Input
              value={draft.label}
              onChange={(e) => setDraft({ ...draft, label: e.target.value })}
              placeholder={t("server.namePlaceholder")}
            />
          </Field>
          <Field label={t("server.address")}>
            <Input
              value={draft.address}
              onChange={(e) => setDraft({ ...draft, address: e.target.value })}
              placeholder="198.51.100.7"
              spellCheck={false}
              className="font-mono text-xs"
            />
          </Field>
          <Field label={t("server.port")}>
            <NumericInput
              min={1}
              max={65535}
              value={draft.port}
              onValueChange={(port) => setDraft({ ...draft, port })}
              className="font-mono text-xs"
            />
          </Field>
          <Field label="UUID">
            <Input
              value={draft.uuid}
              onChange={(e) => setDraft({ ...draft, uuid: e.target.value })}
              spellCheck={false}
              className="font-mono text-xs"
            />
          </Field>
          <Field label="SNI">
            <Input
              value={draft.sni}
              onChange={(e) => setDraft({ ...draft, sni: e.target.value })}
              placeholder="www.cloudflare.com"
              spellCheck={false}
              className="font-mono text-xs"
            />
          </Field>
          <Field label="Flow">
            <Input
              value={draft.flow}
              onChange={(e) => setDraft({ ...draft, flow: e.target.value })}
              placeholder="xtls-rprx-vision"
              spellCheck={false}
              className="font-mono text-xs"
            />
          </Field>
          <Field label="Public key" hint="reality">
            <Input
              value={draft.public_key}
              onChange={(e) => setDraft({ ...draft, public_key: e.target.value })}
              spellCheck={false}
              className="font-mono text-xs"
            />
          </Field>
          <Field label="Short id" hint="reality">
            <Input
              value={draft.short_id}
              onChange={(e) => setDraft({ ...draft, short_id: e.target.value })}
              spellCheck={false}
              className="font-mono text-xs"
            />
          </Field>
        </div>

        {error ? <p className="text-xs text-danger">{error}</p> : null}

        <div className="flex items-center justify-end gap-3">
          {subscription ? <p className="mr-auto text-[11px] text-fg-muted">{t("server.manualHint")}</p> : null}
          <Button size="sm" className="h-9" onClick={save}>
            <Check className="h-3.5 w-3.5" />
            {t("server.save")}
          </Button>
        </div>
      </div>
    </Card>
  );
}
