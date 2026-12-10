// The app is one for every house: the person types their house's address on
// the first screen (src/house.ts). The store identity (ids, Expo account)
// is the publisher's, not the project's: it comes from `house.json` next to
// this file (never committed; model: house.example.json).
//
// On EAS's servers, house.json is not there (git leaves it out of the upload):
// give it as a file environment variable, MOLI_HOUSE, and Android's Firebase
// file (google-services.json, needed for notifications) as GOOGLE_SERVICES_JSON.
// Locally, both files simply sit next to this one.
//
// A build made for a single house may also preset its address (house.json
// `url`, or MOLI_URL): the first screen is then skipped. Never in a build
// meant for the stores: everyone would get that house's address.
const fs = require("fs");
const path = require("path");

// Each build a higher number than the last (Android's versionCode): the
// house offers an update only to an older app (src/update.ts). Minutes since
// 2026 (MOLI_VERSION_CODE to force one): always growing, far below the limit.
const buildNumber = () =>
  Number(process.env.MOLI_VERSION_CODE) || Math.floor((Date.now() - Date.UTC(2026, 0, 1)) / 60000);

// MOLI_VARIANT=play: the phone app for Google Play (src/variant.ts). Play
// updates it and forbids an app updating itself; a phone needs neither the
// wall tablet (camera, device admin) nor the location in the background,
// which Play reviews apart. Without it: the house's own APK, as before.
const play = process.env.MOLI_VARIANT === "play";
const PLAY_BLOCKED = [
  "android.permission.REQUEST_INSTALL_PACKAGES",
  "android.permission.CAMERA",
  "android.permission.FOREGROUND_SERVICE_CAMERA",
  "android.permission.ACCESS_BACKGROUND_LOCATION",
  "android.permission.FOREGROUND_SERVICE_LOCATION",
  "android.permission.SYSTEM_ALERT_WINDOW",
];

const playPlugins = (plugins) =>
  plugins.map((p) => {
    if (p === "./plugins/with-wall") return "./plugins/with-play";
    if (Array.isArray(p) && p[0] === "expo-location") {
      return [p[0], { ...p[1], isAndroidBackgroundLocationEnabled: false, isAndroidForegroundServiceEnabled: false }];
    }
    return p;
  });

module.exports = ({ config }) => {
  // One number per build, the same in the name people read (1.0.471901).
  const code = buildNumber();
  const file = process.env.MOLI_HOUSE ?? path.join(__dirname, "house.json");
  const house = fs.existsSync(file) ? JSON.parse(fs.readFileSync(file, "utf8")) : {};
  const url = house.url ?? process.env.MOLI_URL ?? null;
  const local = path.join(__dirname, "google-services.json");
  const google = process.env.GOOGLE_SERVICES_JSON ?? (fs.existsSync(local) ? local : null);
  return {
    ...config,
    ...(house.owner && { owner: house.owner }),
    ...(play && { plugins: playPlugins(config.plugins ?? []) }),
    ios: {
      ...config.ios,
      ...(house.bundleId && { bundleIdentifier: house.bundleId }),
      ...(house.appleTeamId && { appleTeamId: house.appleTeamId }),
    },
    android: {
      ...config.android,
      versionCode: code,
      // Android only: iOS keeps its own version.
      version: `1.0.${code}`,
      ...(play && {
        permissions: (config.android?.permissions ?? []).filter((p) => !PLAY_BLOCKED.includes(p)),
        blockedPermissions: PLAY_BLOCKED,
      }),
      ...(house.bundleId && { package: house.bundleId }),
      ...(google && { googleServicesFile: google }),
    },
    extra: {
      ...config.extra,
      // Only when there is one: a null here reached the build as {} (build 7
      // crashed at launch, taking it for an address).
      ...(url && { moliUrl: url }),
      // More domains the dashboard may move to without leaving the app, on
      // top of the house's own and Cloudflare Access's sign-in (e.g. another
      // sign-in page in front of the house).
      allowedSuffixes: house.allowedSuffixes ?? [],
      variant: play ? "play" : "direct",
      // MOLI_WEBVIEW_DEBUG=1: a wall tablet's page can be inspected over adb.
      // Off by default: whoever plugs a laptop into the tablet would get its
      // session, and the house with it.
      webviewDebug: process.env.MOLI_WEBVIEW_DEBUG === "1",
      ...(house.easProjectId && { eas: { projectId: house.easProjectId } }),
    },
  };
};
