// The TV of the Salon page (`home.json` › `salon.tv`): the name of the app
// on screen and what plays, for the Salon page and the Accueil's « Télécommande »
// card. Pure functions, tested in tv.test.js; `t` is passed in.

/** Android TV packages: brands keep their name, the others are words
 *  (keys, translated when shown). */
export const APPS = {
  'com.netflix.ninja': 'Netflix',
  'com.google.android.youtube.tv': 'YouTube',
  'org.jellyfin.androidtv': 'Jellyfin',
  'com.disney.disneyplus': 'Disney+',
  'com.amazon.amazonvideo.livingroom': 'Prime Video',
  'com.limelight': 'Moonlight',
  'tv.molotov.app': 'Molotov',
  'org.droidtv.playtv': 'salon.app.chaines',
  // Philips: the settings and source menus, drawn over what plays.
  'org.droidtv.tvsystemui': 'salon.app.menu',
  'com.google.android.tvlauncher': 'salon.app.accueil',
  'com.google.android.apps.tv.launcherx': 'salon.app.accueil',
};

/** The name of a known package, translated if it is a word. */
export const appLabel = (pkg, t) => (APPS[pkg]?.startsWith('salon.') ? t(APPS[pkg]) : APPS[pkg]);

/** The apps a device lists itself (an Apple TV's or an Android TV's `apps`,
 *  « name=id » a line), each once; `null` when it lists none. */
export function listedApps(raw) {
  if (typeof raw !== 'string' || !raw.trim()) return null;
  // Each app once: a key seen twice would stop the page.
  const ids = new Set();
  return raw
    .split('\n')
    .map((line) => {
      const at = line.lastIndexOf('=');
      return at > 0 ? { id: line.slice(at + 1), name: line.slice(0, at) } : null;
    })
    .filter((a) => a && !ids.has(a.id) && ids.add(a.id));
}

/** The name of the app on screen (`app`), from the TV's own list, else the
 *  known packages, else « une application »; `null` without an app. */
export function appName(app, listed, t) {
  if (!app) return null;
  return listed?.find((a) => a.id === app)?.name ?? appLabel(app, t) ?? t('salon.une_application');
}

/** What the TV shows, in a few words, for a small card: the app (as Cast
 *  says it, else the one on screen) and the title, « en pause » when paused.
 *  `null` when the TV is off or says nothing of what it shows. */
export function nowPlaying({ on, title, castApp, app, paused }) {
  if (!on) return null;
  const words = [castApp ?? app, title].filter((w) => typeof w === 'string' && w.trim());
  if (!words.length) return null;
  return { line: words.join(' · '), paused: !!paused };
}

/** Where the Salon's TV is, for the Accueil's « Télécommande » card, once the
 *  house has more than one TV (the card drives that one only, and would read
 *  as any TV's otherwise): its room, else its name. `null` with one TV or none.
 *  `tvs`: the ids of the house's TVs, `tv` the Salon's. */
export function remotePlace(tvs, tv, room, name) {
  if (!tv) return null;
  const all = new Set([...(tvs ?? []), tv]);
  if (all.size < 2) return null;
  return [room, name].find((w) => typeof w === 'string' && w.trim()) ?? null;
}
