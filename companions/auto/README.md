# Moli Auto

**FR** — Compagnon Android pour écran d’autoradio, avec tableau de bord 3D local, GPS, bibliothèque d’applications, musique, maison et garage. Application Android autonome, pas une application projetée dans Android Auto ni un système de contrôle du véhicule. Android 10 minimum, écran paysage, WebView récent avec WebGL. Aucun équipement ni modèle d’autoradio particulier n’est requis.

**EN** — A standalone Android companion for head-unit displays: local 3D dashboard, GPS, apps, music, home and garage. This is not a projected Android Auto app or a vehicle control system. Requires Android 10+, a landscape display and a recent WebView with WebGL. No particular vehicle or head-unit vendor is required.

## Installation / Install

1. Dans [Actions → auto](https://github.com/rudy-io/moli-os/actions/workflows/auto.yml), choisir une exécution verte de la branche souhaitée et télécharger `moli-auto-debug`. / Select a green run for the desired branch and download `moli-auto-debug`.
2. Extraire `app-debug.apk`, le transférer selon votre méthode habituelle puis autoriser l’installation pour cette source sur l’appareil. Ou utiliser `adb install -r app-debug.apk` sur **votre appareil explicitement sélectionné**. / Extract the APK and install it using your normal sideloading method, or use ADB on your explicitly selected device.
3. Ouvrir Moli Auto puis ⚙. Recopier les champs utiles de [`config.example.json`](config.example.json), remplacer l’URL par celle de votre Moli accessible en HTTPS, et saisir séparément le jeton véhicule fourni par votre instance. Le champ jeton vide conserve le précédent ; `-` l’efface. Changer l’URL efface l’ancien jeton. / Open the app and its settings, enter your HTTPS Moli URL and vehicle token separately. Blank token keeps the previous one; `-` clears it. Changing the server URL clears the old token.
4. Choisir `language: "fr"` ou `"en"`. Les paquets d’applications, les points partagés et leurs libellés sont propres à votre installation. / Select the language and configure app package names and shared point labels for your installation.

L’APK de CI est une version de développement installable, signée avec une clé debug éphémère. Deux exécutions peuvent avoir des signatures différentes : pour une mise à jour durable, construisez et signez vos APK avec **votre propre clé conservée dans un coffre**. Une désinstallation nécessaire en cas de signature différente efface les données locales. La CI ne publie rien sur un store. / CI produces an installable debug APK with an ephemeral development key. For durable updates, build and sign using your own securely stored key. Different CI signatures can require uninstalling first, which removes local data. No store publication is performed.

## Configuration et contrat / Configuration and contract

Le jeton reste dans le stockage natif chiffré AES-GCM, avec clé Android Keystore ; il n’est jamais transmis au JavaScript. Les sauvegardes cloud et transferts Android sont exclus. Configuration, préférences, journal et modèle sont locaux. Aucun serveur n’est configuré par défaut. / The token is encrypted using Android Keystore and is never exposed to JavaScript. Cloud backup and device transfer are excluded. Configuration, preferences, journal and model remain local. No server is configured by default.

Le backend doit proposer l’API véhicules Moli :

```text
GET  /api/car/{token}/dashboard
POST /api/car/{token}/action/{id}   body: {}
```

Le dashboard accepte `car` directement comme mapping de mesures ou `car.points`, `shared` comme mapping d’identifiants vers valeurs et `actions: [{id,name}]`. Mesures reconnues : `speed` (km/h), `odometer` (km), `coolant` (°C), `adapter_voltage` (V), `vidange_km_left` (km). Aucune télémétrie OBD n’est fabriquée ou collectée directement : une intégration backend doit fournir ces points. Aucun point maison n’est découvert ou autorisé automatiquement. / The dashboard accepts a flat `car` mapping or `car.points`, a `shared` value mapping and `actions: [{id,name}]`. Recognized measurements are listed above. A backend integration must supply OBD telemetry; the app neither invents nor directly collects it. Home points and actions must be explicitly shared by the backend.

Les mesures serveur expirent après 20 secondes ; la vitesse exige aussi `car_meta.speed: {ts: unixMs, online: true}` avec un horodatage source frais. Un ancien zéro ou une API sans métadonnées ne déverrouille jamais les fonctions à l’arrêt. Le GPS local précis prime pendant 4 secondes. Une valeur inconnue reste « — ». Les actions sont limitées aux identifiants annoncés, confirmées dans une boîte native, sans relance automatique. Une confirmation expire après cinq secondes en file ou lorsque l’application passe en arrière-plan. `202` affiche une demande en attente, jamais un succès. La garde et les permissions du serveur restent applicables. / Server measurements expire after 20 seconds; speed also requires fresh source metadata in `car_meta.speed: {ts: unixMs, online: true}`. Old zero-speed values and legacy responses without metadata never unlock parked features. Accurate local GPS takes priority for 4 seconds. Unknown values remain unknown. Actions require a native confirmation, are limited to advertised IDs, and are never automatically retried. Queued confirmations expire after five seconds or when the app leaves the foreground. HTTP 202 is pending approval, not success. Server permissions and guard rules remain authoritative.

`shared` dans la configuration est une liste `{id,name,unit}`. L’écran principal montre jusqu’à quatre points ; l’écran Maison les liste tous. `inside_temperature` est une convention d’exemple, pas un identifiant requis. / Configure shared points using `{id,name,unit}`. The dashboard shows up to four; the Home screen lists all of them. `inside_temperature` is an example convention, not a required identifier.

`apps` associe navigation, musique, téléphone, radio, diagnostic et VPN à des noms de paquets Android. La bibliothèque liste les applications installées. La session musicale configurée est préférée ; une session active sert de repli. Aucun compte de service musical n’est fourni. / `apps` maps navigation, music, phone, radio, diagnostics and VPN to installed Android package names. The app library lists installed launchers. Music prefers the configured app and falls back to another active session. No music service account is provided.

Le copilote est désactivé par défaut. Pour l’activer : `copilot.enabled: true`, un `url` HTTPS (ou HTTP **uniquement** sur `127.0.0.1`/`localhost`) et un `model` installé sur ce serveur. Contrat Ollama `POST /api/chat`, réponse non streamée. Le serveur reçoit la question et les mesures affichées, jamais le jeton, les coordonnées GPS, le journal ou les titres musicaux. Le modèle donne des conseils : il n’a aucun outil ni accès aux actions. La dictée Android peut utiliser un fournisseur distant selon vos réglages. / Copilot is opt-in and requires an Ollama-compatible server and installed model. Only questions and displayed measurements are sent. It has no action tools. Android speech recognition may use a remote provider depending on system settings.

## Permissions et accueil / Permissions and home app

- **GPS** : autorisation facultative dans Connexions ; utilisé au premier plan pour la vitesse, jamais envoyé au serveur. / Optional foreground permission; speed only, never sent to the server.
- **Sessions multimédia** : Android utilise l’accès aux notifications pour autoriser MediaSession. L’application consulte les sessions musicales ; elle ne lit, ne conserve et ne transmet pas les notifications. / Android notification-listener access is required for MediaSession; notification contents are not read, stored or transmitted.
- **Wi-Fi / Bluetooth** : état local uniquement ; SSID et Bluetooth peuvent rester indisponibles selon les permissions Android. « Mémoriser ce Wi-Fi téléphone » conserve uniquement le SSID courant localement. / Local connectivity status only. Availability depends on Android permissions; remembering phone Wi-Fi stores the current SSID locally.
- **Accueil** : l’installation ne choisit pas Moli comme accueil. « Choisir l’accueil Android » ouvre le choix système. Le retour Android quitte le panneau puis l’application. / Installation never selects Moli as the home app. The explicit button opens the system chooser; Back closes a panel, then the app.
- **Renvoi accueil optionnel** : pour les boutons matériels d’équipements particuliers, configurez le nom exact du paquet et de l’activité dans `homeRedirect`, puis activez volontairement le service dans les réglages Accessibilité. Il reste désactivé par défaut, ne lit pas le contenu d’écran et ne réagit qu’à cette activité précise. / Optional hardware-home compatibility requires both exact target configuration and explicit Accessibility activation; disabled by default, with no screen-content access.
- **Relance d’applications** : `wakeApps` est vide par défaut. Les paquets explicitement ajoutés sont ouverts lorsque Moli Auto est ouvert ; aucun service au démarrage ni réveil automatique n’est installé. / Explicitly listed apps can be opened when Moli Auto launches. The default list is empty; there is no boot receiver or background wake service.

Configurer et interagir avec les fonctions complexes uniquement à l’arrêt. Journal, questions et sons sont bloqués lorsque la vitesse connue n’est pas à l’arrêt ; une vitesse inconnue ne déverrouille pas ces fonctions. Ces contrôles ne sont pas un système de sécurité automobile certifié. Aucun essai sur un autoradio ou une maison réelle n’est réalisé par la CI. / Configure and use complex features while parked. Unknown speed never unlocks the journal, copilot or toys. These controls are not a certified automotive safety system. CI does not test a real head unit or home.

## Modèle 3D et licences / 3D model and licensing

Le véhicule par défaut est une géométrie procédurale originale, sans marque. Rotation tactile, ambiance jour/nuit, choix de couleur d’interface et animation de route sont locaux. Les sons sont des tonalités originales générées pendant le build. Les polices sont celles du système. Aucun modèle, photo, capture, fonte ou son d’une installation particulière n’est inclus. / The default vehicle is original unbranded procedural geometry. Rotation, themes and road animation are local. Sounds are original build-generated tones; fonts are system fonts.

Ambiance → Importer un modèle GLB accepte un fichier local GLB 2.0 autonome, jusqu’à 12 Mo, sans ressources externes ni extensions requises. Le véhicule doit être orienté vers -Z ; il est centré et mis à l’échelle. Le modèle importé reste dans le stockage privé de l’application. Les décodeurs Draco/KTX et les ressources distantes ne sont pas inclus. « Modèle générique » revient au véhicule fourni. Vérifiez vos droits avant d’importer ou de redistribuer un modèle. / Import a self-contained local GLB 2.0 (max 12 MB, no external resources or required extensions), oriented toward -Z. It is centered and scaled locally. Draco/KTX decoders and remote resources are not included. Generic model restores the included vehicle.

Code sous la licence du dépôt. [Three.js](https://github.com/mrdoob/three.js/tree/r180) 0.180.0 sous MIT, installé depuis npm et épinglé par le verrouillage ; son texte de licence est copié dans les assets de l’APK. AndroidX WebKit et Kotlin sont sous Apache-2.0. Esbuild et Playwright sont des outils de construction/test, non distribués dans l’APK. / Project license applies to the app code; third-party licenses are preserved as described above.

## Build et tests / Build and tests

Node 24, JDK 17, Gradle 8.10.2, Android SDK 34 et Build Tools 34.0.0. Depuis `companions/auto` :

```sh
npm ci --ignore-scripts --no-audit --no-fund
npm test
npm run build
npx --no-install playwright install chromium
npm run test:ui
gradle --no-daemon -p android testDebugUnitTest assembleDebug lintDebug
```

Configurer `ANDROID_HOME` et `GRADLE_USER_HOME` vers votre SDK/cache. Les builds locaux doivent utiliser un disque de développement. APK : `android/app/build/outputs/apk/debug/app-debug.apk`. Version release non signée : `gradle -p android assembleRelease`, puis signer avec vos outils Android et votre propre clé. / Set the SDK and Gradle cache paths. The debug APK path is shown above; release builds require your own signing process.

Les tests vérifient le contrat de données, la fraîcheur, les actions en attente, les entrées non fiables et la politique d’URL ; le smoke navigateur parcourt l’interface FR/EN avec données fictives et produit `.artifacts/auto-demo-fr.png` et `auto-demo-en.png`. Le build Android et lint vérifient l’intégration native, sans prétendre tester GPS, session musicale, Keystore, import de modèle, accessibilité ou dictée sur du matériel. / Tests cover data policy and browser interactions; hardware and Android runtime permissions still require device acceptance testing.

Pour une démonstration navigateur, servir `dist/` localement puis ouvrir `/?demo=1` (ou `&lang=en`). Le bandeau indique les données fictives et les actions restent simulées. Sans ce paramètre, aucune donnée n’est inventée. / A browser demo requires the explicit `demo=1` query; simulated actions never contact a server.

## Retour arrière / Rollback

Choisir un autre accueil dans les réglages Android, désactiver le service d’accessibilité optionnel et l’accès multimédia, puis désinstaller si souhaité. La désinstallation supprime configuration, jeton, journal et modèle locaux ; conserver auparavant les éléments que vous souhaitez réutiliser. Révoquer le jeton véhicule côté Moli si l’appareil ne doit plus y accéder. Revenir à un APK précédent nécessite une signature compatible ; ne pas effacer l’appareil pour contourner un conflit. / Select another home app, disable optional access permissions and uninstall if desired. Uninstall removes local data. Revoke the server-side vehicle token if the device should no longer have access. Previous APKs require compatible signing.
