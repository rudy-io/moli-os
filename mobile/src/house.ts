// Which house the app opens: chosen in the app (first screen), like Home
// Assistant's server address. A build made for one house may preset it
// (house.json `url`, or MOLI_URL): the welcome screen is then skipped.
//
// The address lives in the keychain with the pairing (see moli.ts), so that
// background reports know where to go even with the app closed.

import Constants from "expo-constants";
import * as SecureStore from "expo-secure-store";
import NetInfo from "@react-native-community/netinfo";
import { pick, readLocal, wifiName, type Local } from "./address";

const HOUSE = "moli.house";
const LOCAL = "moli.house.local";
/** On its own Wi-Fi a house answers at once: past this, the other address. */
const LOCAL_WAIT = 2500;

/** The address baked into this build, if any (a house's own build). Anything
 * but an address is ignored (build 7 got {} and crashed at launch). */
const RAW_PRESET: unknown = Constants.expoConfig?.extra?.moliUrl;
export const PRESET = typeof RAW_PRESET === "string" ? normalize(RAW_PRESET) : null;

/** Extra domains the dashboard may move to (house.json `allowedSuffixes`). */
const RAW_SUFFIXES: unknown = Constants.expoConfig?.extra?.allowedSuffixes;
const EXTRA_SUFFIXES = Array.isArray(RAW_SUFFIXES) ? RAW_SUFFIXES.filter((s): s is string => typeof s === "string") : [];

/** Cloudflare Access's sign-in pages: a house behind Access sends there first. */
const ACCESS = "cloudflareaccess.com";

export async function savedHouse(): Promise<string | null> {
  try {
    const saved = await SecureStore.getItemAsync(HOUSE);
    return saved ? normalize(saved) : null;
  } catch {
    return null;
  }
}

export async function saveHouse(base: string): Promise<void> {
  await SecureStore.setItemAsync(HOUSE, base, { keychainAccessible: SecureStore.AFTER_FIRST_UNLOCK });
}

export async function forgetHouse(): Promise<void> {
  await SecureStore.deleteItemAsync(HOUSE).catch(() => {});
  await saveLocal(null);
}

/** The address for the house's own Wi-Fi, if one was given (src/address.ts). */
export async function savedLocal(): Promise<Local | null> {
  try {
    return readLocal(await SecureStore.getItemAsync(LOCAL));
  } catch {
    return null;
  }
}

export async function saveLocal(local: Local | null): Promise<void> {
  if (!local) await SecureStore.deleteItemAsync(LOCAL).catch(() => {});
  else await SecureStore.setItemAsync(LOCAL, JSON.stringify(local), { keychainAccessible: SecureStore.AFTER_FIRST_UNLOCK });
}

/** The Wi-Fi's name now; null off Wi-Fi, or when the system keeps it (the
 * location is not allowed). Asked afresh: the last state known may date from
 * another network, or from before the permission. */
export async function currentWifi(): Promise<string | null> {
  const net = await Promise.race([NetInfo.refresh(), new Promise<null>((r) => setTimeout(() => r(null), 3000))]).catch(() => null);
  return net?.type === "wifi" ? wifiName((net.details as { ssid?: string | null } | null)?.ssid) : null;
}

/** The address to reach the house `away` at now: its local one on its Wi-Fi. */
export async function reachAt(away: string): Promise<string> {
  return pick(away, await savedLocal(), currentWifi, async (base) => {
    const abort = new AbortController();
    const timer = setTimeout(() => abort.abort(), LOCAL_WAIT);
    return (await isMoli(base, abort.signal).finally(() => clearTimeout(timer))) === true;
  });
}

/** The house in use: the one chosen in the app, else this build's own. */
export async function currentHouse(): Promise<string | null> {
  return (await savedHouse()) ?? PRESET;
}

/** Domains the app keeps inside itself for this house (whole labels only). */
export function allowedSuffixes(base: string): string[] {
  return [new URL(base).hostname, ACCESS, ...EXTRA_SUFFIXES];
}

/** Whether a host is a private address (home network): plain http is fine there. */
export function isLocalHost(host: string): boolean {
  const h = host.replace(/^\[|\]$/g, "").toLowerCase();
  if (h === "localhost" || h.endsWith(".local") || h.endsWith(".lan") || h.endsWith(".home") || !h.includes(".")) {
    return true;
  }
  const ip = h.split(".").map(Number);
  if (ip.length === 4 && ip.every((n) => Number.isInteger(n) && n >= 0 && n <= 255)) {
    const [a, b] = ip;
    return a === 10 || a === 127 || (a === 172 && b >= 16 && b <= 31) || (a === 192 && b === 168) || (a === 100 && b >= 64 && b <= 127);
  }
  return h.startsWith("fd") || h.startsWith("fe80") || h === "::1";
}

/**
 * What the person typed, made an address: `maison.example.org` →
 * `https://maison.example.org`, `192.168.1.x:8790` → `http://…` (a home
 * address has no certificate). Path, query and trailing slash are dropped:
 * the app always opens the dashboard's root.
 */
export function normalize(input: string): string | null {
  let text = input.trim();
  if (!text) return null;
  if (!/^[a-z][a-z0-9+.-]*:\/\//i.test(text)) {
    const host = text.split(/[/:?#]/)[0];
    text = `${isLocalHost(host) ? "http" : "https"}://${text}`;
  }
  try {
    const url = new URL(text);
    if (url.protocol !== "https:" && url.protocol !== "http:") return null;
    if (!url.hostname) return null;
    return `${url.protocol}//${url.host}`;
  } catch {
    return null;
  }
}

export type Probe =
  /** A dashboard answered (home network). */
  | { ok: true; via: "direct" }
  /** Cloudflare Access asks to sign in first: the web view will show it. */
  | { ok: true; via: "access" }
  /** A Moli answered, but only lets in its home network or Access. */
  | { ok: false; why: "refused"; message?: string }
  /** Something else answered. `elsewhere`: it sent us to another address
   *  (another sign-in in front of the house?), the person may know better. */
  | { ok: false; why: "not-moli"; elsewhere: boolean }
  | { ok: false; why: "unreachable" | "insecure" };

/** A Moli tells itself apart by its session answer (crates/moli-api,
 *  `/api/session`): JSON with, among others, `via` and `min_pin`. A page that
 *  merely says « moli » is not one. */
export function looksLikeMoliSession(body: unknown): boolean {
  if (!body || typeof body !== "object") return false;
  const b = body as Record<string, unknown>;
  return typeof b.via === "string" && typeof b.min_pin === "number";
}

/** Asks `base` whether it is a Moli: true, false, or null (no answer). */
export async function isMoli(base: string, signal?: AbortSignal): Promise<boolean | null> {
  try {
    const res = await fetch(`${base}/api/session`, { headers: { accept: "application/json" }, signal });
    if (!res.ok) return false;
    return looksLikeMoliSession(await res.json().catch(() => null));
  } catch {
    return null;
  }
}

/** Knocks at the address before keeping it: is there a Moli, and can we get in? */
export async function probe(base: string): Promise<Probe> {
  const url = new URL(base);
  if (url.protocol === "http:" && !isLocalHost(url.hostname)) return { ok: false, why: "insecure" };
  const abort = new AbortController();
  const timer = setTimeout(() => abort.abort(), 10_000);
  try {
    const res = await fetch(`${base}/`, { headers: { accept: "text/html" }, signal: abort.signal });
    const landed = (() => {
      try {
        return new URL(res.url || base).hostname;
      } catch {
        return url.hostname;
      }
    })();
    const elsewhere = landed !== url.hostname;
    if (landed === ACCESS || landed.endsWith(`.${ACCESS}`)) return { ok: true, via: "access" };
    const text = await res.text().catch(() => "");
    if (res.status === 403) {
      // Moli refuses strangers with a JSON error (crates/moli-api caller.rs).
      try {
        const body = JSON.parse(text) as { error?: string };
        if (typeof body.error === "string") return { ok: false, why: "refused", message: body.error };
      } catch {
        // Not Moli's refusal.
      }
      return { ok: false, why: "not-moli", elsewhere };
    }
    if (res.ok && !elsewhere && (await isMoli(base, abort.signal))) return { ok: true, via: "direct" };
    return { ok: false, why: "not-moli", elsewhere };
  } catch {
    return { ok: false, why: "unreachable" };
  } finally {
    clearTimeout(timer);
  }
}
