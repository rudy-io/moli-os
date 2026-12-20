# WLED

Pilote natif `crates/moli-wled`. Une instance = un contrôleur WLED (ESP8266 ou ESP32).

- **Transport** : API JSON de WLED en HTTP, sur le réseau local. Ni compte, ni secret, ni cloud.
- **Points** : `on`, `brightness` (1-100 %), `color` (`#rrggbb`, si les LED sont en couleur),
  `effect` (les effets que ce contrôleur annonce), `rssi` (lecture). Quatre effets portent le mot
  commun aux lampes de Moli, pour les ambiances et les scènes : `no_effect` (« Solid »),
  `candle` (« Candle »), `fire` (« Fire 2012 »), `flame` (« Fire Flicker »).
- **Identité** : la MAC du contrôleur, jamais son adresse. S'il change d'adresse, il est suivi ;
  un autre WLED à son adresse n'est pas pris pour lui.
- **Sécurité** : l'API de WLED n'a pas d'authentification (son code PIN ne protège que ses
  réglages) et passe en clair : tout appareil du réseau local peut piloter la lumière, et le
  pilote n'y peut rien.

## Vérifié sur du vrai matériel

| Modèle | Version | Vérifié | Date |
|---|---|---|---|
| ESP8266, 6 LED RGB, un et deux segments | 16.0.1 | lecture (capture rejouée en fixture) ; marche/arrêt, luminosité, couleur, effet, ordre sur lumière éteinte | 2026-12-18 |

- **Non testé sur du vrai matériel** : ESP32, canal blanc (RGBW), versions
  antérieures à 16 ; couverts seulement par des tests sur des réponses construites.
- **Reste** : préréglages et listes de lecture, palettes, vitesse et intensité des effets, canal
  blanc et température de blanc, un appareil par segment, découverte mDNS.

Non affilié à WLED.
