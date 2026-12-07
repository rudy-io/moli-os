// The phone's Bluetooth for Matter pairing (modules/moli-ble). The page
// « Ajouter un appareil Matter » asks through `window.MoliNative.bleSend`
// (messages `ble-connect`, `ble-write`, `ble-listen`, `ble-close`); the phone
// answers with `moli-native-ble` events (web/src/maison/lib/matter-pair.js).
// It only relays bytes between the new device and Moli, which runs the
// protocol and keeps every key and the Thread network.
import { useCallback, useEffect } from "react";
import { PermissionsAndroid, Platform } from "react-native";
import { MoliBle, type BleEvent } from "../modules/moli-ble";

export type { BleEvent };

/** This app can relay Bluetooth (Android, with the module and a radio). */
export const bleAvailable = Platform.OS === "android" && MoliBle != null && MoliBle.available();

export type BleMessage = { type?: string; discriminator?: unknown; short?: unknown; data?: unknown };

/** Base64 of a BTP fragment (at most 244 bytes), with room to spare. */
const MAX_DATA = 1024;

/** Scanning and connecting: Android 12+ asks for « nearby devices », before
 *  that Bluetooth scans need the location permission. */
async function allowed(): Promise<boolean> {
  const p = PermissionsAndroid.PERMISSIONS;
  const wanted = Number(Platform.Version) >= 31 ? [p.BLUETOOTH_SCAN, p.BLUETOOTH_CONNECT] : [p.ACCESS_FINE_LOCATION];
  const answers = await PermissionsAndroid.requestMultiple(wanted);
  return wanted.every((name) => answers[name] === PermissionsAndroid.RESULTS.GRANTED);
}

export function useBle(tell: (event: BleEvent) => void) {
  useEffect(() => {
    if (!bleAvailable) return;
    const sub = MoliBle!.addListener("onBle", tell);
    return () => {
      sub.remove();
      MoliBle!.close();
    };
  }, [tell]);

  const onMessage = useCallback(
    async (msg: BleMessage) => {
      if (!bleAvailable) {
        tell({ type: "closed", reason: "unavailable" });
        return;
      }
      if (msg.type === "ble-connect") {
        const discriminator = Number(msg.discriminator);
        if (!Number.isInteger(discriminator) || discriminator < 0 || discriminator > 0xfff) return;
        if (!(await allowed())) {
          tell({ type: "closed", reason: "cancelled" });
          return;
        }
        MoliBle!.connect(discriminator, msg.short === true);
      } else if (msg.type === "ble-write" && typeof msg.data === "string" && msg.data.length <= MAX_DATA) {
        MoliBle!.write(msg.data);
      } else if (msg.type === "ble-listen") {
        MoliBle!.listen();
      } else if (msg.type === "ble-close") {
        MoliBle!.close();
      }
    },
    [tell],
  );

  return { onMessage };
}
