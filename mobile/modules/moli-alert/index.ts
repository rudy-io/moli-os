// Alerts that open the app by themselves (android/…/MoliAlertModule.kt):
// absent on iOS, where `MoliAlert` is null.
import { requireOptionalNativeModule } from "expo";

export type MoliAlertModule = {
  /** Android lets an alert open Moli full screen (Android 14+ asks once). */
  allowed(): boolean;
  /** Not allowed, and the person was never asked. */
  shouldAsk(): boolean;
  /** Android's page for it; never asked again afterwards. */
  openSettings(): void;
  /** « Later »: never asked again. */
  decline(): void;
};

export const MoliAlert = requireOptionalNativeModule<MoliAlertModule>("MoliAlert");
