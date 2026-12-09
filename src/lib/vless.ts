export interface Server {
  label: string;
  address: string;
  port: number;
  uuid: string;
  flow: string;
  sni: string;
  public_key: string;
  short_id: string;
  fingerprint: string;
  /** Share-link parameters beyond the flat fields (transport, path, host…). */
  params?: Record<string, string>;
}

export interface Subscription {
  url: string;
  title: string;
  servers: Server[];
  /** Unix seconds of the last successful refresh. */
  updated_at: number;
  interval_hours: number;
}

export function emptyServer(): Server {
  return {
    label: "",
    address: "",
    port: 443,
    uuid: "",
    flow: "",
    sni: "",
    public_key: "",
    short_id: "",
    fingerprint: "chrome",
  };
}

/** Same rule as the backend: a subscription entry keeps its name across refreshes. */
export function sameEntry(a: Server, b: Server): boolean {
  if (a.label && a.label === b.label) return true;
  return a.address === b.address && a.port === b.port;
}

/** Short transport badge: "reality", "xhttp", "ws"… */
export function transportOf(server: Server): string {
  const type = server.params?.type;
  if (type && type !== "tcp" && type !== "raw") return type;
  const security = server.params?.security ?? (server.public_key ? "reality" : "tls");
  return security === "none" ? "tcp" : security;
}

// WebView2 on Windows has no flag glyphs and prints "🇵🇱" as the letters "PL".
const FLAG = /[\u{1F1E6}-\u{1F1FF}]{2}\s*/gu;

/** The name without its flag emoji. */
export function displayName(server: Server): string {
  return server.label.replace(FLAG, "").trim() || server.address;
}

/** The flag emoji at the start of a provider's label, e.g. "🇫🇮" from "🇫🇮 Finland". */
export function flagOf(server: Server): string | null {
  return server.label.match(/[\u{1F1E6}-\u{1F1FF}]{2}/u)?.[0] ?? null;
}
