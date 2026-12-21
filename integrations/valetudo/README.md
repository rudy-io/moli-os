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
| Xiaomi Mi Robot Vacuum, 1re génération (`RoborockV1ValetudoRobot`) | Valetudo 2025.10.1 | découverte, état, batterie, défaut ; sonner, démarrer, pause, reprendre, arrêter, retour à la base, les cinq puissances (`min` à `max`) | 2026-12-21 |

- **Non testé sur du vrai matériel** : `clean_time` et `clean_area` (statistiques courantes non
  exposées sur ce robot), plusieurs robots sur un broker, un robot en erreur ; couverts seulement
  par des tests sur des messages construits d'après la référence MQTT de Valetudo.
- **Reste** : nettoyage par pièce ou par zone, aller à un point, carte, consommables, station
  (vidage, lavage), volume, verrouillage des touches.

Non affilié à Valetudo.
