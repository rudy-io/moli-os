// The Play build (MOLI_VARIANT=play, src/variant.ts): the wall tablet's
// parts (modules/moli-wall) taken out of the merged manifest. Google Play
// frowns on device admin and a camera service in a phone app, and the
// phone never uses them: the wall tablet keeps the house's own APK.
const { withAndroidManifest } = require("expo/config-plugins");

const REMOVED = {
  receiver: ["expo.modules.moliwall.WallAdminReceiver"],
  activity: ["expo.modules.moliwall.ProvisioningModeActivity", "expo.modules.moliwall.PolicyComplianceActivity"],
  service: ["expo.modules.moliwall.MotionService"],
};

module.exports = function withPlay(config) {
  return withAndroidManifest(config, (cfg) => {
    const manifest = cfg.modResults.manifest;
    manifest.$["xmlns:tools"] = "http://schemas.android.com/tools";
    const app = manifest.application?.[0];
    if (!app) return cfg;
    for (const [tag, names] of Object.entries(REMOVED)) {
      app[tag] = (app[tag] ?? []).filter((e) => !names.includes(e.$["android:name"]));
      for (const name of names) app[tag].push({ $: { "android:name": name, "tools:node": "remove" } });
    }
    return cfg;
  });
};
