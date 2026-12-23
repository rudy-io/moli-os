# WiZ

Pilote natif `crates/moli-wiz`. Une instance = tous les appareils WiZ qu'elle trouve.

- **Transport** : protocole local de WiZ, JSON sur UDP 38899. Ni compte, ni secret, ni cloud.
- **Réglage à vérifier** : dans l'appli WiZ, les réglages de sécurité de la maison doivent
  permettre **toutes** les commandes locales. Limité aux commandes vérifiées, l'appareil se laisse
  lire mais semble refuser les ordres (erreur `-32602`) ; Moli conseille alors ce réglage.
- **Points** : `on`, `brightness` (10-100 %, plus bas est ramené à 10), `color_temp` (la plage que
  l'appareil annonce), `color` (`#rrggbb`), `rssi` (lecture), selon le module. Une prise n'a que
  `on` et `rssi`.
- **Capacités** : lues dans le nom du module (`getSystemConfig`) et sa plage de blancs
  (`getModelConfig`, `getUserConfig` pour les anciens micrologiciels). Tant que le module est
  inconnu, seulement la marche et la luminosité.
- **Identité** : la MAC, jamais l'adresse. Un appareil qui change d'adresse est suivi.
- **Ordres** : la valeur n'est publiée qu'après l'accusé de l'appareil ; sans accusé, l'ordre
  échoue. Régler la luminosité, le blanc ou la couleur allume la lumière.
- **Sécurité** : le protocole n'a aucune authentification : tout appareil du réseau local peut
  piloter les lumières, et le pilote n'y peut rien. Il ne croit une réponse que venue de l'adresse
  interrogée, avec le bon numéro et, quand elle en donne une, la bonne MAC, et ne déplace un appareil que s'il est muet à
  son adresse.

## Vérifié sur du vrai matériel

| Module | Micrologiciel | Vérifié | Date |
|---|---|---|---|
| ESP24_SHRGBC_01 (ampoule couleur) | 1.39.4, 1.38.0 | réponses lues sur les ampoules (captures rejouées en fixture) ; pilote entier sur un Raspberry Pi 4 : découverte et relevés ; ordres en 1.39.4 (marche/arrêt, luminosité, y compris éteinte et en couleur, blanc, couleur), chacun relu sur l'ampoule | 2026-12-23 |
| ESP25_SHRGB_01 (ampoule couleur) | 1.38.0 | réponses lues sur les ampoules (captures rejouées en fixture) ; pilote entier : découverte et relevés ; **ordres non testés** | 2026-12-23 |

- **Non testé sur du vrai matériel** : prises, ampoules à blanc réglable ou à simple variation,
  anciens micrologiciels ; couverts seulement par des tests sur des réponses construites.
- **Reste** : scènes et effets intégrés de WiZ, ventilateurs, puissance des prises, changements
  poussés par l'appareil (`syncPilot`) : un changement fait ailleurs se voit au relevé suivant.

Non affilié à WiZ : WiZ est une marque de son propriétaire.
