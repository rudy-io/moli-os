// The Play build's updates (Google Play's in-app updates, modules/moli-app):
// at each opening, Moli asks Play whether a newer build is there. A newer
// one is offered once a day; « Mettre à jour » opens Play's own screen, which
// downloads it, installs it and opens Moli again. The page is told the app's
// version and whether an update waits (`moli-native-app` on `window`), to
// show them at the bottom of the home page.

import { useCallback, useEffect, useRef, useState } from "react";
import { Alert, AppState } from "react-native";
import * as SecureStore from "expo-secure-store";
import Constants from "expo-constants";
import { MoliApp } from "../modules/moli-app";
import { t } from "./texts";
import { play } from "./variant";

/** Asked Play again at most this often (and at each opening past it). */
const EVERY = 3600 * 1000;
/** Declined: offered again after this long (the page keeps its button). */
const DECLINED_FOR = 24 * 3600 * 1000;
const DECLINED = "moli.playupdate.declined";

export type AppInfo = { version: string; update: number | null };

/** The name people read: the build's own, else the config's. */
export function appVersion(): string {
  try {
    const v = MoliApp?.versionName();
    if (v) return v;
  } catch {}
  return Constants.expoConfig?.android?.version ?? Constants.expoConfig?.version ?? "";
}

/** Play's screen for the update; false when nothing is there. */
export async function startPlayUpdate(): Promise<boolean> {
  if (!play || !MoliApp) return false;
  try {
    return await MoliApp.startPlayUpdate();
  } catch {
    return false;
  }
}

export function usePlayUpdate(tell: (info: AppInfo) => void) {
  const [info, setInfo] = useState<AppInfo>({ version: appVersion(), update: null });
  const asked = useRef(0);
  const offered = useRef(false);

  const check = useCallback(async () => {
    if (!play || !MoliApp) return;
    if (Date.now() - asked.current < EVERY) return;
    asked.current = Date.now();
    let found: { available: boolean; versionCode: number };
    try {
      found = await MoliApp.playUpdate();
    } catch {
      return;
    }
    const next = { version: appVersion(), update: found.available ? found.versionCode : null };
    setInfo(next);
    if (!found.available || offered.current) return;
    const declined = Number((await SecureStore.getItemAsync(DECLINED).catch(() => null)) ?? 0);
    if (Date.now() - declined < DECLINED_FOR) return;
    offered.current = true;
    Alert.alert(t.updateTitle, t.updatePlayText, [
      {
        text: t.later,
        style: "cancel",
        onPress: () => SecureStore.setItemAsync(DECLINED, String(Date.now())).catch(() => {}),
      },
      { text: t.updatePlayInstall, onPress: () => startPlayUpdate() },
    ]);
  }, []);

  useEffect(() => {
    check();
    const sub = AppState.addEventListener("change", (s) => {
      if (s === "active") check();
    });
    return () => sub.remove();
  }, [check]);

  useEffect(() => tell(info), [info, tell]);
  return info;
}
