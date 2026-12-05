# Victron Energy (GX)

- Le broker MQTT local d'un GX (Cerbo GX, Venus OS sur Raspberry Pi…), « MQTT on LAN » activé
  dans les réglages du GX. Venus OS publie chaque valeur D-Bus sous
  `N/<portail>/<service>/<instance>/<chemin>` (`{"value": …}`) tant qu'un client envoie un
  keepalive (`R/<portail>/keepalive`, toutes les 30 s ici) ; écritures sur `W/…`.
- Un appareil Moli par service vu : batterie (`battery`), régulateur solaire (`solarcharger`),
  onduleur-chargeur (`vebus`), borne (`evcharger`), compteur réseau (`grid`), onduleur PV
  (`pvinverter`), système (`system`), réglages ESS (`settings`). Points relus : `TABLE` de
  `crates/moli-victron`.
- **Écritures relues, une par une**, toutes en commande de machine (sémantique `control`) : l'ordre
  d'un agent (l'assistant, MCP) attend un humain ; le tableau de bord et un automatisme validé
  écrivent tout de suite. Pour le code à chaque fois : `[[guard.code_each_time]]` sur le point.
  Ce qui s'écrit : borne (charge autorisée, mode, courant 6 à 32 A par ampère, jamais au-dessus
  de son `MaxCurrent`) ; charge minimale de l'ESS (10 à 100 %, par 5). Le mode de
  l'onduleur est **en lecture seule** : `off` ou `charger_only` coupe la sortie AC (sur un site
  isolé, peut-être la machine de Moli), pas écrit tant qu'il n'a pas été essayé sur une vraie
  installation. Jamais une protection (tension de charge, limites de la batterie).
- **Réseau** : MQTT en clair, sans mot de passe ni TLS (ce que le GX offre sur le réseau local) :
  le GX sur le réseau de la maison seulement. `portal_id` : lettres et chiffres ; instances
  numériques seulement, 64 appareils au plus.
- Réutilisé : les chemins, unités et codes d'état de victron_mqtt (Apache-2.0, voir `NOTICE`) ;
  aucun code copié.
- `fixtures/topics.txt` : relevé sur un vrai GX (Venus OS 3.8x, batterie CAN 48 V,
  SmartSolar 150/35, MultiPlus-II, borne EVCS), novembre 2026 ; portail remplacé.
- Vérifié en lecture sur ce GX (`MaxCurrent` de la borne relevé le 5 décembre 2026).
  Écritures de la borne (charge autorisée, mode, courant) essayées sur ce GX depuis le
  15 novembre 2026 ; charge minimale de l'ESS : d'après le chemin documenté, pas encore écrite
  sur une vraie installation.
