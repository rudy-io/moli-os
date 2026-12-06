// The phone's Bluetooth, relayed for Matter pairing (android/…/MoliBleModule.kt):
// absent on iOS and in a build without the module, where `MoliBle` is null.
// It only moves bytes: Moli runs the protocol and keeps every key.
import { requireOptionalNativeModule } from "expo";

/** What the phone tells the page (`moli-native-ble` events); bytes in base64. */
export type BleEvent =
  | { type: "connected"; advert: string | null }
  | { type: "written" }
  | { type: "listening" }
  | { type: "indication"; data: string }
  | { type: "closed"; reason?: string };

type Subscription = { remove(): void };

export type MoliBleModule = {
  /** This phone has Bluetooth Low Energy. */
  available(): boolean;
  /** Scans for the Matter device advertising `discriminator` (`short`: only
   *  its upper four bits are known), connects and opens its Matter service. */
  connect(discriminator: number, short: boolean): void;
  /** Writes these bytes (base64) to the device, with a response. */
  write(data: string): void;
  /** Turns the device's indications on. */
  listen(): void;
  close(): void;
  addListener(event: "onBle", listener: (e: BleEvent) => void): Subscription;
};

export const MoliBle = requireOptionalNativeModule<MoliBleModule>("MoliBle");
