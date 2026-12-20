# Valetudo

Pilote natif `crates/moli-valetudo`. Une instance = un broker MQTT ; chaque robot Valetudo qui y
publie devient un appareil.

- **Transport** : MQTT local, convention Homie de Valetudo. Ni cloud, ni appel à l'interface web
  du robot. Le pilote ne lit pas la carte (`MapData`).
- **Points** (seulement si le robot a la capacité) : `clean`, `pause`, `dock` (ordres, `Control`),
  `locate` (faire sonner), `state` (l'état de Valetudo : `docked`, `cleaning`, `paused`,
  `returning`, `idle`, `error`, `moving`, `manual_control`), `battery` (%), `fan_speed` (les
  puissances que le robot annonce), `clean_time` (s) et `clean_area` (m²) si les statistiques
  courantes sont exposées, `fault` et `detail`. Ce sont les clés des robots Tuya : la carte robot
  de l'Accueil s'en sert sans rien savoir de la marque.
- **Identité** : l'identifiant MQTT de Valetudo (`valetudo:<identifiant>`), jamais l'adresse.

## Vérifié sur du vrai matériel

| Modèle | Version | Vérifié | Date |
|---|---|---|---|
| — | — | pas encore | — |

- **Non testé sur du vrai matériel** : tout ; couvert par des tests sur des messages construits
  d'après la référence MQTT de Valetudo.
- **Reste** : nettoyage par pièce ou par zone, aller à un point, carte, consommables, station
  (vidage, lavage), volume, verrouillage des touches.

Non affilié à Valetudo.
