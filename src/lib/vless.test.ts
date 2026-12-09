import { describe, expect, it } from "vitest";
import { displayName, flagOf, emptyServer, sameEntry, transportOf } from "./vless";

const server = (label: string, extra: Partial<ReturnType<typeof emptyServer>> = {}) => ({
  ...emptyServer(),
  label,
  address: "198.51.100.7",
  ...extra,
});

describe("server labels", () => {
  it("splits the flag off the name", () => {
    expect(displayName(server("🇫🇮 Finland"))).toBe("Finland");
    expect(flagOf(server("🇫🇮 Finland"))).toBe("🇫🇮");
    expect(flagOf(server("🇪🇺 EU | LTE"))).toBe("🇪🇺");
  });

  it("copes with names that have no flag", () => {
    expect(flagOf(server("Home"))).toBeNull();
    expect(displayName(server(""))).toBe("198.51.100.7");
  });
});

describe("subscription entries", () => {
  it("match by name first, then by endpoint", () => {
    expect(sameEntry(server("A"), server("A", { address: "203.0.113.1" }))).toBe(true);
    expect(sameEntry(server("A"), server("B"))).toBe(true);
    expect(sameEntry(server("A"), server("B", { port: 8443 }))).toBe(false);
  });

  it("label their transport", () => {
    expect(transportOf(server("x", { public_key: "k" }))).toBe("reality");
    expect(transportOf(server("x", { params: { type: "xhttp", security: "tls" } }))).toBe("xhttp");
  });
});
