# Moli TV

Download the installable debug APK from a green [TV Actions run](https://github.com/rudy-io/moli-os/actions/workflows/tv.yml), artifact `moli-tv-debug`.
Extract it and use `adb install -r app-debug.apk`. Each CI build uses its own debug
signing key; maintain your own local signing key for repeatable updates. Android
does not allow a differently signed APK to replace an app while preserving data.
No store publication is configured.

[Français](README.md)

Android TV 13+ companion (`org.moli.tv`): photos, 3D floor plans, energy,
temperature, public announcements and visual voice avatar. Assets are bundled;
the native gateway only allows GET requests. It cannot command devices.

## Start

Build the APK or download the `tv` CI artifact, install it, open **Moli Ambient**.
Save `{"baseUrl":"http://moli.local:8790"}` with your own trusted LAN server origin.
Select **Preview**, then choose Moli in Android screensaver settings. Installation
does not change your screensaver. **Synthetic demo** needs no configuration and
never connects to your home, Google or a camera.

[examples/display.json](examples/display.json) documents optional language (`fr`
or `en`), energy meter id, temperature points and allowed voice devices. Missing
or stale readings stay unknown. Up to 32 living floors rotate in pairs every
45 seconds, keeping at most two WebGL contexts. Public announcements exclude
personal recipients. Voice and gestures are visual only: no microphone/audio
commands. Required server events are listed in [SERVER.md](SERVER.md).

## Optional photos and cameras

Local JPEG/PNG files can be provisioned into private `files/photos/` using
`adb shell run-as org.moli.tv` with the debug APK. Put one filename per line in
`files/photo-feed.txt`. Originals remain unchanged; display copies apply EXIF
orientation and a 2048-pixel bound. There is no graphical file importer in the
non-debuggable release build yet. Dashboard and demo have native setup UI.

The optional [photo service](service/README.md) provides Google Photos Picker
selection using your own OAuth project and Cloudflare Access deployment. No
automatic library-wide access. Sources are configurable (1–8 stable ids/labels).
The optional [camera cache](cameras/README.md) shows up to three cameras and never
wakes a battery camera merely because the TV requests an image. It uses a trusted
isolated LAN with an explicit client allowlist; never publish it on the Internet.

## Build, test and rollback

Java 17, Android SDK 34 / build-tools 34.0.0, Gradle 8.10.2, Node 24, Python 3.12.
Set `ANDROID_HOME` and `GRADLE_USER_HOME`. From `companions/tv`:

```sh
npm ci --no-audit --no-fund --prefix web
npm test --prefix web
npm run build --prefix web
python scripts/test.py
gradle --no-daemon :app:assembleDebug :app:lintDebug
python -m venv .venv
# Activate the virtual environment before installing dependencies.
pip install -r service/requirements-dev.txt
(cd service && python -m pytest -q)
(cd cameras && python -m unittest -q)
node scripts/capture-demo.mjs
```

APK: `app/build/outputs/apk/debug/app-debug.apk`. The last command requires Chrome
(`CHROME_BIN` can override its path), creates an isolated headless browser and
loopback fixture server, checks rendered demo state and writes two screenshots
under `out/`. CI pins actions and checks Gradle/Java-test downloads.

WebGL-capable WebView is required. Tests and compilation do not certify a TV
model. Cloudflare/PIN sessions are not implemented in the TV gateway; use an
appropriate trusted LAN path, never embed secrets in the APK or URL. The optional
legacy native overlay remains disabled by default and requires Android permission.
That legacy overlay requires an explicit `powerMeter`: automatic `total`/`grid`
selection belongs to the Web screensaver dashboard.

Keep the previous APK and record the selected screensaver before installing.
Rollback: choose the previous screensaver, stop Moli, restore the saved APK.
Do not clear app data: this preserves the photo key and local copies. Builds do
not deploy servers, change Google accounts or operate physical devices.
