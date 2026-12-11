// Which build this is (app.config.js, MOLI_VARIANT):
// - « direct » (default): the APK a house hands out itself, wall tablet
//   included, updated by the house (src/update.ts);
// - « play »: the phone app sold through Google Play. Play updates it, and
//   its rules leave out what a phone does not need: no wall tablet (camera,
//   device admin), no updates of its own, no location in the background.
import Constants from "expo-constants";

export const play = Constants.expoConfig?.extra?.variant === "play";
