// The Moli app's version, and Google Play's update waiting for it, told by
// the app (mobile/src/play-update.ts). Before the page loads:
//   window.MoliNative.appVersion = '1.0.471901'
//   window.MoliNative.appUpdate = null | <versionCode on Play>
//   window.MoliNative.updateApp()            — Play's own update screen
// then a `moli-native-app` event on `window`, { detail: { version, update } },
// each time the app asks Play again. In a browser: nothing (null).

export const EVENT = 'moli-native-app';

/** `{ version, update }` from the app, or null outside it. */
export function appInfo(win = globalThis.window) {
  const n = win?.MoliNative;
  if (!n || typeof n.appVersion !== 'string' || !n.appVersion) return null;
  const update = typeof n.appUpdate === 'number' && n.appUpdate > 0 ? n.appUpdate : null;
  return { version: n.appVersion, update, canUpdate: update !== null && typeof n.updateApp === 'function' };
}

/** Opens Play's update screen; false when the app cannot. */
export function updateApp(win = globalThis.window) {
  const n = win?.MoliNative;
  if (typeof n?.updateApp !== 'function') return false;
  n.updateApp();
  return true;
}
