# Moli OS

Une domotique ultra-légère pensée pour les agents, écrite en Rust. [English version](README.md).

Home Assistant a été conçu pour une personne qui clique dans une interface. Moli OS est conçu
pour que des agents (Claude Code, Codex, n'importe quel modèle derrière une API) le
configurent, le pilotent, le dépannent et finissent par **écrire les pilotes**, sans jamais
être dans la boucle de contrôle en temps réel. Le binaire est entièrement déterministe.

Moli est né comme la domotique d'une famille, construite avec des agents, et il est partagé tel
quel : libre d'utilisation, de modification et de redistribution (Apache-2.0). Aucun support
n'est promis ; les signalements et les contributions sont bienvenus
([`CONTRIBUTING.md`](CONTRIBUTING.md)). L'interface parle français et anglais.

Mesuré dans la maison de l'auteur (139 appareils, 928 valeurs), dans son conteneur (détail et
historique : [`docs/PERFORMANCE.md`](docs/PERFORMANCE.md)) :

| | Moli OS (27 nov. 2026) | Home Assistant (4 oct. 2026, même maison) |
|---|---|---|
| Mémoire (pages anonymes du conteneur) | 29 Mio (45 Mio RSS), juste après un démarrage | 2,1 Gio |
| Processeur | environ 1 %, avec 5 tableaux de bord ouverts | 1,5 % au repos |
| Image | 22,7 Mo (`FROM scratch`) | 2,4 Go |

Dans cette maison, la mémoire monte avec le temps (environ 115 Mio après une semaine) : c'est à
l'étude, voir [`docs/PERFORMANCE.md`](docs/PERFORMANCE.md).

## Ce qu'il y a dedans

- **Le cœur** : des valeurs typées avec leurs unités, des identités stables (jamais tirées des
  noms), les noms et pièces séparés de l'identité, un bus d'événements en direct, des pilotes
  supervisés (un pilote qui plante redémarre, le cœur ne tombe jamais), le journal de chaque
  écriture, le dernier état connu restauré avec son âge, un coffre chiffré pour les secrets, et
  une garde qui retient les ordres des agents dans les pièces protégées, aux heures calmes et
  sur les appareils protégés, pour qu'une personne les valide.
- **66 intégrations** (`integrations/`), chacune facultative, une ligne `[[driver]]` dans
  `moli.toml` ; une maison ne voit que les pages de ce qu'elle a :
  - *radio et protocoles locaux* : Zigbee natif (coordinateur EZSP), Zigbee2MQTT, Matter,
    Z-Wave (par Z-Wave JS UI), RFXCOM, ESPHome ;
  - *lumières et prises* : Hue, IKEA Dirigera, LIFX, WiZ, Govee, WLED, Tapo, Kasa, Meross,
    Shelly, Tuya (en local, passerelles, aspirateurs robots), aspirateurs robots Valetudo ;
  - *chauffage et climat* : thermostats de pièce, vannes de radiateur, relais de chaudière,
    Viessmann ViCare, Daikin, Airzone, MELCloud, Voltalis, page de la pompe à chaleur ;
  - *volets et sécurité* : Somfy TaHoma (Overkiz), alarme (modes, capteurs, délais, centrales
    Tuya), Reolink, Frigate (direct, passé, extraits, zones) ;
  - *énergie* : Linky (TIC en local ou Enedis), Gazpar (GRDF), Tempo et historique des prix du
    kWh, Shelly EM, Meross EM06, onduleurs solaires (Solarman, Deye, TSUN, ZCS, Solis,
    IzyPower), batteries (Jackery), prévisions Solcast, ENGIE Belgique ;
  - *multimédia et voix* : Sonos, Amazon Echo, AirPlay, télés Philips, Android TV et Apple TV,
    satellites vocaux ESPHome ;
  - *imprimantes* : Bambu Lab, Klipper / Moonraker, IPP ;
  - *réseau et serveurs* : box UPnP, Freebox, Synology, Proxmox VE ;
  - *personnes et vie quotidienne* : téléphones et présence, calendriers et jours fériés,
    Telegram, Pushover, collecte des déchets (RecycleApp), météo (Open-Meteo, mesurée ou
    prévue), piscine (iopool), véhicules ;
  - *passerelles* : Home Assistant (pour migrer pas à pas), une maison de démo sans matériel.
- **Le tableau de bord** (Svelte 5), embarqué dans le binaire : accueil, pièces, dehors,
  chauffage, énergie et solaire, alarme, caméras, impression 3D, serveurs, plan de la maison en
  2D et en 3D ; thèmes et menu choisis par écran ; appareils ajoutés depuis le tableau de bord
  par leur adresse.
- **Moli, l'assistant** : conversation (texte ou voix) avec un modèle compatible OpenAI ou le
  modèle de la maison, qui agit sous la garde ; il peut confier une longue demande à un agent
  local.
- **Les automatismes** : des graphes dessinés dans un éditeur visuel ou par Moli, exécutés par un
  moteur déterministe, jamais actifs avant qu'une personne valide la version exacte.
- **L'appli mobile** (`mobile/`, Expo) : le tableau de bord, les notifications, le téléphone comme
  capteur.
- **Les compagnons Android** : [Moli TV](companions/tv/README.md), économiseur
  avec photos, plan, énergie et animation vocale en lecture seule ; [Moli Auto](companions/auto/README.md),
  lanceur configurable pour autoradio, télémétrie du véhicule et commandes de maison
  explicitement partagées. Ils démarrent sans données de foyer et proposent une démo fictive hors ligne.
- **Moli au mur** ([companions/mur](companions/mur/README.md)) : un Raspberry Pi derrière un écran
  tactile, qui montre Moli en plein écran et baisse sa luminosité la nuit.
- **Les surfaces**, sur un seul port : REST, événements (SSE), **MCP** (HTTP, et
  `/mcp/readonly` en lecture seule). Liste des hôtes autorisés sur chaque route.

Pour tout voir sans aucun appareil : la villa de démonstration (118 appareils simulés, un plan,
des automatismes, une année d'énergie), `docker compose -f demo/villa/compose.yaml up --build`,
voir [`demo/villa/`](demo/villa/README.md).

## Lancer

```sh
git clone https://github.com/rudy-io/moli-os && cd moli-os
mkdir -p data && sudo chown 1000:1000 data   # l'image tourne en 1000:1000
docker compose up -d --build
docker compose logs moli-os                  # le code d'installation, au premier démarrage
```

Ouvrir `http://<adresse>:8790`, choisir la langue, taper le code d'installation et choisir le
code de la maison. Ensuite, ajouter ses appareils dans `data/moli.toml` (un `[[driver]]` par
intégration). Guide : [`docs/components/installation.md`](docs/components/installation.md).

**Avec un agent** : ouvrir ce dépôt dans Claude Code et lui demander d'installer Moli : le skill
`installer-moli` (`.claude/skills/`) vous accompagne, vos codes et secrets toujours tapés par
vous. Les autres agents lisent [`AGENTS.md`](AGENTS.md). Une fois lancé, un agent se branche
sur `http://<adresse>:8790/mcp`, ou sur `…/mcp/readonly` s'il n'a qu'à regarder (conseillé : les
écritures y sont refusées par le serveur).

## Développer

Aucune chaîne Rust à installer : voir `AGENTS.md`. Architecture : [`docs/`](docs/README.md).
Traduire : [`docs/components/traduction.md`](docs/components/traduction.md).

## Contributeurs

Depuis l'ouverture du code en octobre 2026, la plupart des nouvelles intégrations et pages
viennent de l'extérieur : merci à machenzy, sylvolt, Hogun974, Gjiae, MaTa31, neopheus,
AlexWattier, theomarie, plopoyop, Roddygithub, lepirlouit, ddcq, Odinouf, boubaiwatta,
Lib-LOCALE, NeoSlugman, Foncekar, dbrchrd, gaaaork, Damso13-ux, rahu-dynapps et Domoteek. La
liste complète est sur [GitHub](https://github.com/rudy-io/moli-os/graphs/contributors).

## Remerciements

Moli OS est une implémentation indépendante : il ne contient aucun code des projets ci-dessous.
Il leur doit la connaissance des protocoles, des vérifications d'interopérabilité ou des données.

- Home Assistant : la maison à côté de laquelle Moli OS a grandi ; les outils d'import lisent une
  installation existante.
- tinytuya et localtuya : le protocole local Tuya ; trames vérifiées contre leur sortie.
- python-kasa : la session KLAP de TP-Link, vérifiée contre sa sortie.
- pydaikin, meross_lan / MerossIot, ha-bambulab, androidtvremote2 : documentation des protocoles.
- Zigbee2MQTT, Z-Wave JS UI, rfxcom2mqtt, Frigate, Moonraker : leurs API documentées.
- Powercalc : profils de consommation mesurés des lampes (voir `NOTICE`).
- Données météo : [Open-Meteo.com](https://open-meteo.com/) (CC BY 4.0).

Les noms de produits sont des marques de leurs propriétaires. Moli OS n'est ni affilié à eux ni
approuvé par eux, ni par le projet Home Assistant.

Licence : Apache-2.0 (`LICENSE`, `NOTICE`).
