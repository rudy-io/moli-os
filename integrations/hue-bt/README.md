# Philips Hue par Bluetooth

Pilote natif `crates/moli-hue-bt`. Une instance = toutes les ampoules Hue appairées avec le
Bluetooth de cette machine. Pour des ampoules reliées à un Bridge, c'est le pilote `hue`.

- **Transport** : Bluetooth, par BlueZ sur le D-Bus du système. Linux seulement. Ni Bridge, ni
  compte, ni cloud.
- **Appairage** : fait une fois avec les outils de BlueZ, jamais par Moli. La clé reste chez BlueZ.
- **Points** : `on`, `brightness` (1-100 %), `color_temp` (la plage que l'ampoule annonce), `color`
  (`#rrggbb`), selon ce que l'ampoule propose.
- **Identité** : son adresse Bluetooth.
- **État** : l'ampoule annonce ses changements, rien n'est relevé. Pendant un fondu elle annonce
  aussi les niveaux intermédiaires : la marche est publiée aussitôt, le reste après 0,6 s de calme.
- **Ordres** : publiés après l'accusé de l'ampoule ; sans accusé, l'ordre échoue. Régler la
  luminosité, le blanc ou la couleur l'allume.
- **Connexion** : gardée ouverte, et reprise quand elle se perd (0,5 s, puis le double à chaque
  échec, 60 s au plus). Une connexion déjà ouverte par un autre programme est partagée.

## Vérifié sur du vrai matériel

| Modèle | Micrologiciel | Vérifié | Date |
|---|---|---|---|
| LCA007 (ampoule couleur) | 1.163.1 | pilote entier sur un Raspberry Pi 4, Home Assistant connecté à la même ampoule : lecture (rejouée en fixture) ; ordres (marche/arrêt, luminosité, y compris éteinte, blanc, couleur), chacun relu sur l'ampoule ; changement fait ailleurs ; reprise après une coupure de la liaison | 2026-12-25 |

- **Non testé sur du vrai matériel** : l'appairage (l'ampoule l'était déjà) ; une ampoule coupée au
  mur ; plusieurs ampoules ; les autres modèles ; Moli en conteneur avec le D-Bus de la machine.
- Une couleur que l'ampoule ne sait pas montrer est ramenée à la plus proche : c'est celle-là qui est
  publiée ensuite (`#ff0000` devient `#ff2700`).
- **Reste** : effets, appairage depuis Moli.

Non affilié à Signify : Philips Hue est une marque de son propriétaire.
