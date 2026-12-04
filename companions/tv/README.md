# Moli TV

[English](README.en.md)

Compagnon **Android TV 13+** (`org.moli.tv`) : économiseur d’écran avec photos,
plan 3D, énergie, températures, annonces publiques et avatar vocal. L’affichage
est embarqué. Aucun cloud nécessaire au tableau de bord. La télé lit Moli,
elle ne commande aucun appareil.

## Démarrer

Installer l’APK construit ci-dessous ou fourni par la [CI TV](https://github.com/rudy-io/moli-os/actions/workflows/tv.yml), ouvrir **Moli
Veille**, enregistrer `{"baseUrl":"http://moli.local:8790"}` avec l’origine de
votre serveur LAN. Aucun mot de passe ici. Ouvrir **Aperçu**, puis sélectionner
Moli dans les réglages Android de l’économiseur. L’installation ne change jamais
ce réglage. **Démo fictive** marche sans configuration et sans contact avec Moli,
Google ou une caméra : les niveaux, relevés et paysages sont inventés.

[examples/display.json](examples/display.json) décrit les options : `language`
(`fr`/`en`), `powerMeter` (id compteur), `indoor`/`outdoor` (device, point, label),
`voice` (satellite et sorties autorisées). Sans compteur explicite, le premier
`total` ou `grid` est choisi. Valeurs absentes/périmées : tiret, jamais zéro inventé.
Une jauge historique facultative accepte `energyGauge` : `lowWatts`, `highWatts`,
`measuredAt` (ms), `sampleDays`, calculés sur vos propres données.

Jusqu’à 32 niveaux habitables défilent par paires toutes les 45 secondes, avec
deux contextes 3D maximum. À la sortie, les lectures et rendus sont arrêtés.
Les annonces personnelles sont exclues. Voix et gestes nécessitent les événements
de [SERVER.md](SERVER.md), sans activer de micro ni de sortie audio.

## Photos et caméras optionnelles

**Photos locales** : avec l’APK debug, déposer vos JPEG/PNG dans le stockage privé
`files/photos/` via `adb shell run-as org.moli.tv`, puis écrire les noms, un par
ligne, dans `files/photo-feed.txt`. Pas de parcours automatique de photothèque.
Exemple : `adb shell run-as org.moli.tv mkdir -p files/photos`, `adb push <photo>
/data/local/tmp/import.jpg`, puis `adb shell run-as org.moli.tv cp
/data/local/tmp/import.jpg files/photos/import.jpg`. L’original reste intact ;
orientation EXIF appliquée et affichage limité à 2048 pixels. Les compositions
respectent les proportions ; un transfert échoué conserve les anciennes images.
Le release non debuggable n’a pas encore d’importeur de fichiers graphique.

**Google Photos Picker** : [service photo](service/README.md), projet OAuth et
Cloudflare Access de votre installation, sélection explicite par chaque personne,
aucun accès automatique à une bibliothèque entière.

**Caméras** : [cache optionnel](cameras/README.md), trois images maximum. Ajouter
`cameras.baseUrl` à la config TV après configuration du cache. Une lecture TV ne
réveille jamais une caméra sur batterie. Cache HTTP sur LAN isolé de confiance
avec liste de clients explicite ; ne pas l’exposer à Internet.

## Construire et vérifier

Java 17, Android SDK 34 et build-tools 34.0.0, Gradle 8.10.2, Node 24, Python 3.12.
Définir `ANDROID_HOME` et `GRADLE_USER_HOME`. Sous Windows, sources, SDK et caches
restent sur le disque de développement. Depuis `companions/tv` :

```text
npm ci --no-audit --no-fund --prefix web
npm test --prefix web
npm run build --prefix web
python scripts/test.py
gradle --no-daemon :app:assembleDebug :app:lintDebug
python -m venv .venv
# Activer .venv, puis :
pip install -r service/requirements-dev.txt
cd service
python -m pytest -q
cd ../cameras
python -m unittest -q
```

APK : `app/build/outputs/apk/debug/app-debug.apk`. `scripts/build.ps1 -Gradle
<chemin-gradle>` automatise web + APK/lint. CI dédiée : actions épinglées et
SHA-256 vérifiés pour Gradle et la dépendance JSON des tests Java. Aucun test
n’utilise d’identifiants réels.

Sur la page Actions, ouvrir une exécution verte et télécharger `moli-tv-debug`.
Extraire l’APK puis l’installer par `adb install -r app-debug.apk`. Il est signé
avec la clé debug de cette compilation : conserver sa propre clé de signature
locale pour des mises à jour régulières. Une autre clé ne peut pas remplacer
l’installation existante en conservant ses données. Aucune publication en store.

Chrome installé : `node scripts/capture-demo.mjs` (`CHROME_BIN` facultatif) ouvre
son propre navigateur sans session, vérifie les plans et relevés fictifs, écrit
`out/demo-en.png` et `out/demo-fr.png`, puis ferme ses processus.

## Limites et retour arrière

WebView avec WebGL requis. Compilation et tests automatisés ne certifient aucun
modèle de télé. Les sessions Cloudflare/PIN ne sont pas gérées par le client TV :
utiliser un accès LAN approprié, jamais intégrer de secret dans l’APK ou l’URL.
L’ancien bandeau natif `AmbientService` est conservé mais désactivé par défaut ;
il nécessite l’autorisation overlay Android.
Ce bandeau natif historique demande un `powerMeter` explicite : la sélection
automatique `total`/`grid` concerne le tableau de bord Web de l’économiseur.

Avant installation, conserver l’APK précédent et noter l’économiseur sélectionné.
Retour : sélectionner cet économiseur dans Android, arrêter Moli et réinstaller
l’APK sauvegardé. Ne pas effacer les données : clé photo et copies locales y vivent.
Le build ne déploie rien et ne change aucun compte Google ni appareil physique.
