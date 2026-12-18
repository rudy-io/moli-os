// Which of the house's addresses to use (no Expo here: scripts/test-address.mjs
// runs this file as it is).
//
// A house may have two: the one that works from anywhere, and one for its own
// Wi-Fi, where the phone then needs neither VPN nor Internet. The second is
// used only on the Wi-Fi the person named: the same private address, on
// someone else's network, is someone else's machine, and it would be handed
// the phone's token and the house's code.

/** The address for the house's own Wi-Fi, and that Wi-Fi's name. */
export type Local = { base: string; wifi: string };

/** A Wi-Fi's name as the system gives it: Android may quote it, or hide it
 * (« <unknown ssid> ») when the location is not allowed. */
export function wifiName(raw: unknown): string | null {
  if (typeof raw !== "string") return null;
  const name = raw.trim().replace(/^"(.*)"$/, "$1");
  return !name || name === "<unknown ssid>" ? null : name;
}

/** What was kept, if it still makes sense. */
export function readLocal(raw: string | null): Local | null {
  if (!raw) return null;
  try {
    const l = JSON.parse(raw) as Partial<Local>;
    return typeof l?.base === "string" && l.base && typeof l.wifi === "string" && l.wifi ? { base: l.base, wifi: l.wifi } : null;
  } catch {
    return null;
  }
}

/** Whether the phone is on the house's Wi-Fi. An unknown name is a no. */
export function atHome(local: Local | null, wifi: string | null): local is Local {
  return local !== null && wifi !== null && wifi === local.wifi;
}

/** The address to use now: the local one on the house's Wi-Fi, if a Moli
 * answers there; the other everywhere else. */
export async function pick(
  away: string,
  local: Local | null,
  wifi: () => Promise<string | null>,
  answers: (base: string) => Promise<boolean>,
): Promise<string> {
  if (!local || local.base === away) return away;
  if (!atHome(local, await wifi().catch(() => null))) return away;
  return (await answers(local.base).catch(() => false)) ? local.base : away;
}
