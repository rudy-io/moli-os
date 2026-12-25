# Les pilotes
- **Aspirateurs robots** (catégorie `sd`, `src/vacuum.rs`, Rowenta et Tefal X-plorer Serie 75) : seule une table de points existe, sous les mêmes clés pour tous : `clean`, `pause`, `dock`, `mode`, `locate`, `state`, `battery`, `fan_speed`, `mop`, `volume` (selon le robot), `clean_time`, `clean_area`, `edge_brush`, `main_brush`, `fault`, `detail`. Effacer la carte, conduire à la main et nettoyer une zone n'existent pas, même si le cloud les dit écrivables. Ce qui fait bouger le robot est un `Control`. Le produit `X-Plorer Serie 75` reçoit toujours sa table, car la description du cloud nomme des points qu'il ne renvoie pas. Un robot a sa carte sur l'accueil (`web/src/maison/ui/VacuumCard.svelte`) : il passe par toutes les pièces, il n'appartient à aucune.

Un pilote relie un système extérieur (pont Zigbee, box, caméra, télé…) au hub. Chaque
pilote est une crate `crates/moli-<nom>` et un paquet du catalogue `integrations/<kind>/`
(manifeste, onboarding, fixtures : voir [profils.md](profils.md#le-catalogue-dintégrations)).
Les appareils HTTP simples n'ont pas besoin de pilote : ils passent par un
[profil déclaratif](profils.md).

## Comment un pilote marche

### Le contrat (`crates/moli-runtime/src/driver.rs`)

```rust
pub trait Driver: Send + Sync + 'static {
    fn kind(&self) -> &'static str;
    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>>;
}
```

`run` est censé tourner pour toujours. S'il rend la main (`Ok` ou `Err`) ou panique, le
superviseur (`crates/moli-runtime/src/supervisor.rs`) le relance :

- attente de 1 s, doublée à chaque échec, plafonnée à 60 s ;
- remise à 1 s si l'exécution précédente a duré au moins 60 s ;
- statut public : `starting`, `running`, `waiting{reason}`, `backoff{error, retry_in_ms}`, `stopped` ;
- à chaque échec, la file de commandes est **vidée** (chaque ordre en attente reçoit le refus
  `driver restarting`) et les appareils de l'instance passent **hors ligne** : rien ne part
  plus tard par surprise, et un automatisme ne raisonne pas sur des valeurs périmées.

### `DriverCtx` : ce qu'un pilote peut faire

Le contexte est limité à **sa** instance : un appareil d'une autre instance est refusé.

| Méthode | Rôle |
|---|---|
| `instance()`, `device_id(native)` | identité de l'instance, fabrique `<instance>:<native>` |
| `upsert_device(Device)` / `remove_device(id)` / `devices()` | publier, retirer, lister ses appareils |
| `set_state(device, key, value)` | enregistrer une valeur ; diffusée seulement si elle change ; clé inconnue ignorée |
| `pulse_state(...)` | idem mais toujours diffusée (appui de bouton : deux appuis = deux événements) ; le pilote donne au point le sens `press` (en lecture seule, jamais déduit d'un nom), pour que le tableau de bord et l'assistant reconnaissent un appui quelle que soit la marque (#211) |
| `set_availability(device, online)` | en ligne / hors ligne |
| `next_command()` | prochaine commande (annulable) ; `None` à l'arrêt |
| `ready()` / `wait_for(reason)` | « opérationnel » / « bloqué sur une action humaine » (affiché partout) |
| `warn(message)` / `clear_warning()` | avertissement non bloquant du pilote, indépendant du statut et des droits ; effacé à l’arrêt ou au redémarrage |
| `secret(name)`, `store_secret`, `forget_secret`, `can_store_secrets()`, `secrets_problem()` | coffre chiffré, rangé par instance |
| `provide_snapshots(device, source)` | l'appareil sait produire une image à la demande (caméras) |
| `cancelled()` | se résout à l'arrêt du système |

**Migration (#211)** : les points d'appui de Hue (`button<N>`), Dirigera (`button`), Zigbee2MQTT (`action`) et Tuya (`switch_mode…`) passent du sens `other` au sens `press`. Clés et valeurs inchangées : aucune automatisation n'est à reprendre.

**Commandes.** Le hub valide avant le pilote : point existant, `access.write`, valeur
conforme au `kind`. Puis il pose un `CommandRequest { point, device, key, value }` dans une
file de 64 par instance (pleine : `Busy`). Le pilote répond `reply(Ok|Err)` dès que l'ordre
est remis à l'appareil. Le hub attend 5 s au plus ; chaque ordre porte cette **échéance**
(`CommandRequest::deadline`) : `next_command()` refuse lui-même (`expired`) un ordre que
personne n'attend plus, il n'atteint jamais le pilote (une lampe de chambre allumée des
heures après « échec », c'est pire qu'un refus). La confirmation arrive ensuite comme une
mise à jour d'état normale (Sonos et Tapo publient la valeur dès le succès).

**Images.** Une caméra déclare une `SnapshotSource` (`crates/moli-runtime/src/media.rs`).
Le hub l'appelle quand une surface demande une image : rien n'est récupéré pour rien.

### Identité et étiquettes

- `DeviceId` = `<instance>:<identifiant natif stable>` (adresse IEEE, UUID, numéro de série,
  MAC…). **Jamais dérivé d'un nom.** Un `/` dans l'identifiant natif devient `_`
  (`/` sépare l'appareil de la clé dans un `PointId` = `<device>/<clé>`).
- L'id d'instance (`[[driver]] id`) préfixe tous ses appareils **et** range ses secrets
  (`<instance>/<nom>`) : ne jamais le renommer.
- `native_name` et `native_room` sont des suggestions du système d'origine. Le nom et la
  pièce choisis par l'humain sont des **étiquettes** (`data/labels.toml`), qui gagnent
  toujours et ne changent jamais une identité.

### Déclarer un pilote (`crates/moli-os/src/config.rs`, `main.rs`)

```toml
[[driver]]
id = "enceinte"         # non vide, sans ':' ni '/', unique ; réservés : core, assistant, automations
kind = "sonos"          # z2m, zwave, rfxcom2mqtt, valetudo, hue, dirigera, tuya, reolink, sonos, philips, frigate, bambu, tapo, lifx, govee, wled, wiz, shelly, igd, synology, proxmox, helpers, calendar, profile
# enabled = false       # désactive l'instance sans la supprimer

[driver.options]        # s'applique au [[driver]] qui précède ; clés inconnues refusées
host = "192.168.1.x"
```

`moli-os check-config` construit chaque pilote (donc valide ses options) sans le lancer.
Les `kind` connus sont la liste `KINDS` à côté de `build_driver` (`crates/moli-os/src/main.rs`) :
un `kind` absent de la liste est inconnu, et un test vérifie que chacun est bien construit.
Ajouter un pilote = une crate, une branche du `match`, une entrée de `KINDS` et un paquet
`integrations/<kind>/` (le test `the_catalogue_describes_every_driver_and_built_in_profile`
l'exige).

### Secrets

- Coffre chiffré `data/secrets.enc` (ChaCha20-Poly1305). La clé maître vient uniquement de
  l'environnement : `MOLI_MASTER_KEY_FILE` (de préférence) ou `MOLI_MASTER_KEY`
  (fournie par un gestionnaire de secrets). Détails : [coeur.md](coeur.md).
- Un humain y range une valeur par un tube, jamais au clavier :
  `printf %s "$V" | moli-os secrets set <instance> <nom>` ; `moli-os secrets forget <instance> <nom>`.
  Redémarrer moli-os ensuite (les pilotes lisent leurs secrets au démarrage).
- Seuls `z2m`, `zwave`, `rfxcom2mqtt` et `valetudo` (`password_env`) et, en option, `hue` (`app_key_env`) lisent un
  secret dans une variable d'environnement ; la config ne contient que le **nom** de la
  variable. `z2m` et `valetudo` lisent aussi leur mot de passe dans le coffre (`password`) quand `password_env` est
  absent : rien de secret dans l'environnement (qu'un outil de déploiement peut afficher).
- Aucune surface ne sert jamais un secret.

## Briques réseau partagées : `moli-net`

`crates/moli-net/src/lib.rs`, `upnp.rs`, `legacy.rs`.

| Brique | Usage |
|---|---|
| `PinnedHttps` | HTTPS vers un appareil du LAN au certificat auto-signé : empreinte SHA-256 **épinglée au premier contact** (TOFU), puis exigée. Construit sans empreinte, l'objet adopte celle de la première poignée de main (sous un seul verrou) et refuse ensuite toute autre (`PIN_MISMATCH`) ; une empreinte fournie est normalisée (minuscules, sans `:`) ; `pinned_fingerprint()` la donne. Délai 4 s par étape, keepalive TCP (60 s / 15 s), une connexion réutilisée avec un seul nouvel essai pour les requêtes rejouables. `send_once` (connexion, appui de touche : jamais rejoué), `send_slow` (caméra sur batterie), `stream` (SSE), `handshake` (épingle avant tout envoi de secret : le pilote stocke l'empreinte, puis construit l'objet qui porte le secret). En-tête `Host` **avec le port** sauf 443. **Corps bornés** : 4 Mio (`MAX_BODY`), 16 Mio pour `send_slow` (`MAX_SLOW_BODY`, images) ; au-delà, erreur `body too large`, jamais rejouée. `stream` n'a pas de fin par nature : l'appelant borne ce qu'il accumule. |
| `PinnedTls` | même épinglage pour un autre transport TLS (MQTT de Bambu) |
| `legacy.rs` | webpki ne sait pas lire un certificat **X.509 v1** (station Reolink). Le certificat est accepté sur son empreinte ; la signature de la poignée de main est vérifiée à la main avec la clé RSA, P-256 ou P-384 extraite du DER. |
| `public_tls()` | TLS vérifié contre les autorités publiques (liste Mozilla embarquée : l'image n'a pas de magasin système) |
| `plain()` / `plain_with_headers()` | HTTP en clair, une connexion par requête (UPnP, API JSON locales), corps borné à 4 Mio |
| `web(host, port, tls, req, limit, max_body)` + `WebUrl::parse` | une requête vers une API web, délai global et taille de réponse bornés ; `WebUrl` n'accepte que `http(s)://` et refuse `user@host`. Utilisé par l'assistant et les webhooks des automatismes. |
| `raop` | AirPlay 1 vers un récepteur qui prend le PCM en clair : `plain` (le critère, lu dans le TXT `_raop._tcp`), `announced` (ce TXT, demandé au seul récepteur, celui de l'instance dont le SRV donne le port configuré), `Session` (RTSP, réponses appariées par `CSeq`, puis le son en RTP avec SYNC, avance bornée, renvois et horloge, en ne répondant qu'au récepteur), et trois gestes d'une session chacun, `read_volume`, `set_volume`, `say` (le volume relu, le niveau de l'annonce, le son, le volume remis). Un refus d'une étape de la session est une erreur typée (`Refused`), distincte d'un récepteur absent ; un `TEARDOWN` raté n'est qu'un avertissement. Voir [`airplay`](#airplay--annonces-sur-un-récepteur-airplay-1-cratesmoli-airplay). |
| `upnp` | `discover` (SSDP `M-SEARCH` vers 239.255.255.250:1900), `fetch` (description), `soap` (action), `control_url`, lecture XML minimale par nom de balise |

En cas d'empreinte différente, l'erreur contient `PIN_MISMATCH` : les pilotes passent alors
en `waiting` avec la commande `moli-os secrets forget <instance> cert` (ou `cert_sha256`).

## `airzone` : Airzone Local API (`crates/moli-airzone`)

Le pilote natif couvre les 12 opérations de la Local API 1.78 : zones, systèmes,
eau chaude sanitaire, capteurs de qualité d'air et informations du Webserver.
Le [registre de couverture](../../integrations/airzone/coverage.json) recense les
118 schémas de paramètres, dont 31 explicitement écrivables, et les 17 mesures
d'énergie. Chaque point dépend des capacités effectivement annoncées par le
contrôleur ; cette couverture ne garantit pas la compatibilité de tous les firmwares.

Une instance par contrôleur, avec `host` explicite. Le défaut TOML historique
`read_only = false` est conservé pour ne pas désactiver les automatismes existants.
Le défaut `write = "legacy"` conserve seulement `on`, `target_temperature`, `mode`
et `fan_speed` (paramètre Airzone `speed`) sur les zones et leurs contrôles partagés
historiques. `write = "extended"` active explicitement les nouvelles commandes :
modes système, eau chaude, renommage, réglages installateur, grilles, ventilation,
qualité de l’air et libellé d’intégration. Un essai d’observation configure
explicitement `read_only = true`, prioritaire sur les deux modes d’écriture.
Les passerelles ajoutées depuis Moli démarrent en lecture seule avec le périmètre
`legacy` ; l'autorisation par code Moli ne modifie pas ce périmètre. Les modifications
de connexion et réactivations rétablissent la lecture seule.
Ces restrictions sont appliquées aux capacités publiées, à l’exécuteur et au
transport. Les commandes restent soumises aux gardes, aux membres affectés et à
une nouvelle lecture des capacités. Aucun PUT n'est envoyé au
démarrage, et une commande n'est jamais rejouée. Les nouvelles zones déjà associées
au contrôleur sont découvertes lors des lectures ; l'appairage physique n'appartient
pas à cette API.

HTTP utilise le port 3000 par défaut. HTTPS demande un port explicite et
`tls_fingerprint`, une empreinte SHA-256 vérifiée ; aucun repli en clair. Si l'eau
chaude ne rapporte pas son unité, `dhw_units = 0` (°C) ou `1` (°F) permet de la
déclarer explicitement. Sans unité connue, sa consigne reste en lecture seule.

`moli-os airzone-inspect --instance airzone <opération>` donne un diagnostic
strictement en lecture seule, avec identifiants et textes libres expurgés. Les
opérations de diagnostic comprennent les variantes GET, la démonstration synthétique
et la disponibilité de la page thermostat ; le HTML distant n'est pas affiché.
Les programmations Cloud, l'installation du réseau, l'appairage et les mises à jour
du firmware ne sont pas des opérations de la Local API.

Configuration, garde des groupes, limites des réponses, commandes et restrictions :
[guide Airzone](../../integrations/airzone/README.md).

## Scènes et rythme de la journée (`crates/moli-scenes`)

Pas un pilote à déclarer : dès que `moli.toml` a un `[[scene]]` ou un `[rhythm]`, Moli lance
l'instance `scenes` et publie **un** appareil, `scenes:maison`.

```toml
[[scene]]
id = "soiree"          # stable : c'est la valeur de scenes:maison/scene
name = "Soirée"
cycle = true           # fait partie de la ronde du bouton (toutes, si aucune ne le dit)
lights = [
  { id = "lumieres:suspensions", off = true },
  { id = "z2m:0x…", color = "#ffb060", brightness = 22, effect = "flame" },
  { id = "hue:…", white = 2400, brightness = 30 },
]

[rhythm]
lights = ["lumieres:suspensions", "hue:…"]
# curve = [{ at = "07:00", white = 2700, brightness = 60 }, …]   # facultatif
```

- **Points** : `scene` (énumération : `none` et les identifiants ; l'écrire met la scène),
  `order` (`next` / `previous`, en écriture seule : la ronde depuis un bouton mural ou un
  automatisme), `rhythm` (interrupteur, seulement avec un `[rhythm]`). Tout passe par le hub :
  page, automatisme (`set`), agent, assistant.
- **Une scène** dit, lumière par lumière : éteinte (`off`), ou une couleur (`color`, « #rrggbb »),
  un blanc (`white`, kelvins : pris par les lampes sans couleur, ou quand aucune couleur n'est
  donnée), une luminosité (`brightness`, %), une animation (`effect`, jouée là où la lampe l'a ;
  pour un luminaire, par ses ampoules). Ce qui n'est pas dit reste tel quel ; une lumière que la
  scène ne nomme pas n'est pas touchée. Un simple interrupteur est allumé ou éteint. Les ordres
  partent l'un après l'autre, au nom de la maison (comme ceux d'un luminaire) ; choisir une autre
  scène interrompt celle qui s'installe.
- **Le reste de la maison** : `orders = [{ point = "tele:…/ambilight_mode", value = "relax" }]`,
  des ordres simples (texte, nombre, vrai/faux) envoyés après les lumières : l'Ambilight d'une
  télé, une prise. Un ordre refusé (télé éteinte) est noté au journal, la scène reste en place.
  Une scène ne peut pas en commander une autre.
- **Fin d'une scène** : `scene` revient à `none` quand toutes ses lumières allumées sont éteintes
  (jamais dans les 30 premières secondes), ou quand on écrit `none` (les lumières ne bougent pas).
- **Rythme de la journée** : une lumière de `lights` qu'on allume, sans scène en place, prend le
  blanc et le niveau de l'heure (heure de la maison), puis les suit toutes les dix minutes. La
  courbe par défaut : 05:00 2200 K 30 %, 07:00 2700 K 60 %, 09:00 4300 K 100 %, 16:00 4000 K 100 %,
  19:00 3000 K 80 %, 21:30 2400 K 50 %, 23:30 2200 K 30 %, en glissant de l'une à l'autre. Une
  lumière qu'une personne a réglée (niveau à plus de 4 points de celui donné, ou une couleur)
  n'est plus suivie jusqu'à sa prochaine extinction. Le rythme n'allume jamais rien.
- Les identifiants de scène `none`, `next` et `previous` sont réservés. `moli-os check-config`
  refuse une scène mal écrite (lumière nommée deux fois, `off` avec un réglage, couleur invalide…).

## Chauffage : un thermostat de pièce sur la sonde de la pièce (`crates/moli-heating`)

Pas un pilote à déclarer : dès que `moli.toml` a un `[[heating]]`, Moli lance l'instance
`chauffage` et publie **un appareil par pièce**, `chauffage:<id>`. Une vanne thermostatique mesure
la température contre le radiateur : elle croit la pièce plus chaude qu'elle n'est. Le thermostat de
pièce lit la sonde de la pièce (loin du radiateur) et donne à chaque vanne la consigne qui lui fait
tenir celle de la pièce.

```toml
[[heating]]
id = "parents"                       # stable : chauffage:parents
name = "Chambre parentale"           # son nom, et sa pièce dans Moli
sensor = "matter:…-6/temperature"    # la sonde de la pièce (°C)
valves = ["matter:…-1/target_temperature"]   # la consigne de chaque vanne
# regulation = "shift" (défaut) : la consigne de la pièce + le décalage appris ;
#   "none" : telle quelle (une vanne qui régule déjà sur une sonde de la pièce, comme tado X
#   avec la sienne ; `correction = false` dit la même chose) ;
#   "force" : + force_offset tant que la pièce demande de la chaleur, − force_offset sinon
# force_offset = 4.0 : l'écart du forçage (0,5 à 10 °C)
# hysteresis = 0.3 : la pièce demande de la chaleur sous consigne − 0,3, plus au-dessus de
#   consigne + 0,3 ; entre les deux, rien ne change (0,1 à 2 °C)
# min = 5.0, max = 25.0 : les consignes que la pièce accepte
# initial = 19.0 : la consigne et le programme avant qu'on les règle
# max_boost = 3.0 : le boost le plus haut (°C, au demi-degré, de 0,5 à 10)
# boost_default_minutes = 60 : la durée d'un boost quand seul `boost` est écrit
# hold_default_minutes = 0 : en `auto`, combien de temps tient une consigne changée à la main
#   (0 : jusqu'au créneau suivant)
# openings = ["z2m:…/contact"] : les contacts de porte ou de fenêtre de la pièce (8 au plus)
# opening_delay = 60 : secondes ouvert avant d'agir (0 à 3600)
# auto_opening = false : une fenêtre ouverte vue à une chute de la sonde
# auto_opening_drop = 3.0 : la chute, en °C par heure (1 à 20)
# auto_opening_max = 30 : minutes au plus, puis la pièce reprend (5 à 120)
# opening_action = "off" : les vannes à leur consigne la plus basse ; ou une consigne en °C
#   (5 à 30, au demi-degré), jamais au-dessus de celle qu'elles auraient eue
```

- **Points**, ceux d'une vanne Zigbee2MQTT, si bien que le tableau de bord en fait une carte de
  vanne avec sa table horaire et sa courbe, sans rien de plus : `local_temperature` (la sonde ;
  inconnue quand elle se tait), `occupied_heating_setpoint` (la consigne de la pièce, 5 à 25 par
  défaut, au demi-degré), `system_mode` (`auto` suit le programme, `heat` tient la consigne,
  `off` donne aux vannes leur consigne la plus basse, hors-gel), `weekly_schedule_<jour>`
  (`00:00/17 06:30/20 22:00/17` : de 1 à 6 créneaux, le premier à 00:00, au demi-degré),
  `valve_correction` (le décalage appliqué aux vannes, °C, en lecture, gardé d'un démarrage à
  l'autre), `heat_demand` (la pièce demande de la chaleur, en lecture : voir plus bas). En
  `auto`, une consigne changée à la main tient jusqu'au créneau suivant, ou
  `hold_default_minutes` quand il est réglé.
- **Changements temporaires** (`crates/moli-heating/src/temporary.rs`), qui finissent seuls :
  - **Le boost** : `boost` (°C, réglable, de 0 à `max_boost`, au demi-degré ; 0 = aucun)
    **s'ajoute** à la consigne en vigueur, programme compris : si un créneau change pendant le
    boost, l'écart suit. La pièce vise consigne + boost (sans dépasser son `max`), la correction
    apprend sur cette cible ; en `force`, la demande de chaleur et la consigne forcée en partent
    aussi. Un `boost` écrit seul dure `boost_default_minutes` ; réécrit
    pendant un boost, il change l'écart sans toucher à l'échéance. `boost_minutes` (réglable,
    0 à 720) relance le boost en cours pour cette durée à partir de maintenant (0 l'arrête ;
    refusé sans boost en cours : écrire d'abord `boost`) et se relit comme la durée demandée.
    `boost_until` (lecture, RFC 3339, vide sans boost) donne l'échéance, pour un compte à
    rebours. En `off`, pas de boost : le hors-gel reste le hors-gel.
  - **La consigne maintenue** : en `auto`, `hold_minutes` (réglable, 0 à 720) fait tenir la
    consigne actuelle ce temps-là, créneaux compris, puis le programme reprend (le créneau en
    vigueur à ce moment). 0 : jusqu'au créneau suivant, comme sans maintien. Une consigne changée
    pendant un maintien garde son échéance, si bien qu'une scène peut écrire la consigne et
    `hold_minutes` dans l'ordre qu'elle veut : `orders = [{ point =
    "chauffage:sport/occupied_heating_setpoint", value = 18.0 }, { point =
    "chauffage:sport/hold_minutes", value = 180 }]`. `hold_until` (lecture, RFC 3339) donne
    l'échéance. Refusé hors de `auto` (en `heat`, la consigne tient déjà).
  - Les échéances sont gardées d'un redémarrage à l'autre (une échéance passée pendant l'arrêt
    finit au premier coup d'œil). Écrire `system_mode` (même `auto` à nouveau : « reprendre le
    programme ») annule le boost et le maintien. Chaque début et chaque fin que la pièce décide
    seule (durée par défaut, échéance, changement de mode) est au journal, acteur
    « Chauffage · <pièce> » ; ceux qu'on demande y sont déjà comme ordres.
  - À ne pas confondre avec `valve_override` : celui-là dit qu'une **vanne** a été tournée à la
    main, le boost et le maintien portent sur la consigne de la **pièce**.
- **La correction** : un décalage appris de **l'erreur de la pièce** (consigne − sonde) : la pièce
  reste sous sa consigne, il monte ; elle la dépasse, il descend, **mais seulement tant qu'une vanne
  chauffe encore** ; à 0,2 °C près, il tient. 1 °C de
  décalage par heure et par degré d'erreur, au plus un quart d'heure compté d'un coup, borné à
  −3 / +6 °C ; arrêté en `off` et quand la sonde se tait. Consigne de la vanne = consigne de la
  pièce + décalage, au demi-degré, dans les bornes de la vanne. Exemple : pièce voulue à 20, restée
  à 19,5 pendant une heure → décalage 0,5, la vanne reçoit 20,5. Une pièce encore chaude d'une
  consigne qui vient de baisser (19,5 la nuit, 18 le jour) refroidit seule, vannes fermées : le
  décalage tient au lieu de descendre toute la journée jusqu'à −3, ce qui laisserait les vannes
  froides au retour de la consigne du soir. Une vanne est fermée quand son thermomètre dépasse de
  plus de 0,5 °C la consigne qu'elle tient (sans thermomètre : quand la sonde de la pièce la
  dépasse). **Le thermomètre de la vanne ne fait jamais monter le décalage** : un premier calcul sur l'écart « vanne − sonde » s'emballait
  (le radiateur chauffe, la vanne lit plus chaud, l'écart grandit, la consigne monte, la vanne
  reste ouverte), et s'ajoutait à la régulation d'une vanne qui suivait déjà une sonde de la
  pièce (tado X) : une chambre voulue à 18 °C recevait 24.
- **Le forçage** (`regulation = "force"`), pour les vannes qui régulent mal sur leur propre
  thermomètre (beaucoup de vannes Tuya TS0601) : la pièce demande de la chaleur, la vanne reçoit
  consigne + `force_offset` et s'ouvre en grand ; elle ne la demande plus, consigne −
  `force_offset`, et elle se ferme. Du tout-ou-rien sur la sonde de la pièce, sans décalage appris
  (`valve_correction` reste à 0). Une vanne n'est réécrite que quand la demande ou la consigne de
  la pièce change : en régime établi, presque plus d'écritures. **Sonde muette** : plus rien pour
  décider, les vannes reçoivent une fois la consigne de la pièce telle quelle, leur propre
  régulation reprend la main (dit une fois au journal).
- **La demande de chaleur** (`heat_demand`, quel que soit le mode de régulation) : la sonde sous
  la consigne de plus de `hysteresis`, la pièce demande ; au-dessus de plus de `hysteresis`, elle
  ne demande plus ; entre les deux, elle garde son état (le bruit de la sonde ne la fait pas
  osciller). Jamais en `off`, la sonde muette, ni la pièce ouverte (voir plus bas). C'est elle qui
  démarre la chaudière ou le circulateur (la source de chaleur, plus bas), et on la voit dans
  l'historique.
- **Écritures** : une vanne n'est écrite que si sa consigne change d'au moins un demi-degré, au
  plus toutes les 10 min (quand la consigne ou le mode de la pièce vient de changer : au plus
  toutes les 30 s, et le changement attend la vanne qui n'est pas encore là), jamais dans les 3 min
  qui suivent un démarrage (les pilotes et les sondes reviennent d'abord). Une écriture refusée
  (vanne endormie) compte aussi : elle n'est pas retentée chaque minute. Les ordres passent par le
  hub au nom de la maison (`system`), comme ceux d'une scène, acteur « Chauffage · <pièce> » au
  journal. **Une vanne, c'est une consigne en °C**, inscriptible, avec des bornes, sur un appareil
  qui n'est ni un ouvrant ni une serrure : une position de volet, un variateur, un volume sont
  laissés de côté (dit une fois au journal).
- **La garde** : les appareils des vannes sont les **membres** de l'appareil de la pièce. Un ordre
  d'un agent à `chauffage:<id>` est jugé sur la pièce du chauffage **et** sur celles de ses vannes
  (pièces protégées, heures calmes) : une vanne rangée dans une chambre protégée la protège même si
  le nom du `[[heating]]` diffère. Un ordre que le hub a déjà donné pour échoué n'est pas appliqué.
- **Sonde muette** (plus de 30 min sans relevé, ou appareil hors ligne) : le décalage tient et les
  vannes ne sont plus touchées, sauf quand on change la consigne ou le mode de la pièce (en
  `force`, elles reçoivent la consigne de la pièce, voir plus haut).
- **Une vanne tournée à la main** (sur sa molette, ou depuis le tableau de bord) : sa consigne a
  changé depuis le dernier coup d'œil et n'est pas celle que Moli a écrite (l'une de ses deux
  dernières écritures, pour une vanne endormie qui remonte un ordre ancien ; ou, juste après une
  écriture, la même au pas de la vanne près, un demi-degré s'il n'est pas connu : une vanne qui
  arrondit, dont Moli retient alors la valeur relue). Une vanne au pas plus gros que le demi-degré
  reçoit sa consigne à son pas. La consigne d'une vanne ne dit pas qui l'a écrite : un ordre
  d'agent admis par la garde, envoyé à la vanne elle-même, compte aussi comme une main (tenu
  jusqu'à 2 h au lieu d'être corrigé au tour suivant). Moli la laisse telle
  quelle au lieu de remettre la sienne (`crates/moli-heating/src/hand.rs`) : **2 h au plus**, et
  seulement jusqu'au prochain changement de la consigne de la pièce (créneau suivant du programme,
  fin d'un maintien ou d'un boost). Tournée à son minimum (à un demi-degré près) ou
  3 °C ou plus sous la température de la pièce, c'est une **aération** : 30 min au plus, finie dès
  que la vanne est remontée (la pièce reprend alors sa consigne). La pièce le dit par
  `valve_override` (`none`, `manual`, `airing` ; écrire `none` reprend le programme) et
  `valve_override_until` (RFC 3339). Changer la consigne, le mode ou le programme de la pièce
  met fin aux réglages à la main ; la correction n'apprend pas pendant ce temps. Un redémarrage
  de Moli les oublie : les vannes reçoivent de nouveau la consigne de la pièce.
- **Une fenêtre ou une porte ouverte** (`crates/moli-heating/src/opening.rs`) : l'aération
  ci-dessus, pour toute la pièce et sans geste. Avec `openings` (ou `auto_opening`), la pièce a
  deux points de plus : `opening` (`none`, `contact`, `drop`, en lecture) et `opening_bypass`
  (inscriptible : ignorer la détection, pour aérer en chauffant). Ouverte, la pièce ne demande
  plus de chaleur (`heat_demand` faux), ses vannes reçoivent la consigne d'ouverture
  (`opening_action`) et la correction n'apprend pas ; les réglages à la main en cours prennent
  fin. **Une ouverture ne fait jamais monter une vanne** : elle reçoit la plus basse des deux,
  celle qu'elle aurait eue (boost compris ; en `force`, consigne + boost − `force_offset`, la
  pièce ne demandant plus) et celle de l'ouverture. Un boost ou un maintien en cours continue de
  courir, son échéance inchangée, et reprend son effet à la fermeture. En `off` (le sien, ou
  l'absence de la maison en hors-gel), rien à couper : `opening` reste `none` et les vannes ne
  bougent pas, mais l'ouverture est suivie, si bien qu'au retour une fenêtre encore ouverte coupe
  la pièce aussitôt. La raison est dite au journal.
  - **Avec un contact** : ouvert depuis `opening_delay`, la pièce est ouverte ; refermé, elle
    reprend aussitôt son mode et sa consigne. Un contact se lit : `contact` (vrai = fermé, la
    convention de Moli et de Zigbee2MQTT) ou `doorcontact_state` (Tuya, vrai = ouvert). Un contact
    hors ligne ou sans valeur compte pour fermé. Un point inscriptible n'est jamais un contact : un
    agent qui l'écrirait couperait le chauffage d'une pièce sans passer par la garde. Le
    thermostat l'écarte (dit une fois au journal), comme tout point qui n'est pas un contact.
  - **Sans contact** (`auto_opening = true`, coupé par défaut) : la sonde de la pièce chute de
    `auto_opening_drop` °C par heure ou plus. La pente se prend sur les relevés que le thermostat
    lit déjà, chacun lissé par la médiane des trois derniers (un seul relevé bas ne fait rien),
    sur 20 min au plus et 10 min au moins. Elle finit quand la température lissée remonte de
    0,2 °C au-dessus de son plus bas, ou après `auto_opening_max` ; dans ce cas, aucune autre ne
    commence avant autant de temps, si bien qu'une pièce qui refroidit sans fin chauffe au moins
    la moitié du temps. Une sonde qui se tait n'est pas une chute : un silence de plus de 20 min
    reprend la pente à zéro.
- **Le programme de la vanne elle-même** (appli du fabricant) doit être coupé : sinon il réécrit la
  consigne à chaque créneau et les deux se contredisent. `moli-os check-config` refuse une pièce
  mal écrite (dont `correction = false` avec `regulation`, `force_offset` hors de 0,5 à 10 et
  `hysteresis` hors de 0,1 à 2, et les réglages d'ouverture hors des bornes ci-dessus), une vanne
  ou un contact qui est lui-même une pièce du chauffage (`chauffage:…`), une vanne
  dont la consigne demande le code à chaque fois (`[[guard.code_each_time]]`), et un contact qui
  est une aide de la maison (toujours inscriptible). L'unité d'une vanne, et ce qu'est un contact
  d'un autre pilote, ne se voient qu'une fois son pilote lancé : c'est le thermostat qui les
  vérifie.
- **Temps de chauffe** : chaque pièce a aussi `heating_minutes_today`, les minutes de
  `heat_demand` depuis minuit (heure de la maison).

### La source de chaleur (`[[heating_source]]`, `crates/moli-heating/src/source.rs`)

Avec des radiateurs à eau, les vannes ne font que laisser passer l'eau : il faut aussi que la
chaudière (ou la pompe à chaleur, le circulateur) tourne. Une source de chaleur est le **relais**
qui la commande (récepteur de thermostat, contact sec, prise) : Moli l'allume quand ses pièces
demandent de la chaleur et l'éteint sinon. Chaque source publie `chauffage:<id>`.

```toml
[[heating_source]]
id = "chaudiere"                # stable : chauffage:chaudiere
name = "Chaudière"
switch = "zwave:…/on"           # le relais : un point marche/arrêt inscriptible
rooms = []                      # vide : toutes les pièces [[heating]]
min_rooms = 1                   # pièces qui doivent demander pour démarrer
delay = 0                       # secondes de demande avant de démarrer (0 à 3600)
min_on = 5                      # minutes : anti court-cycle (0 à 120)
min_off = 5                     # (0 à 120)
keepalive = 15                  # minutes : l'état est renvoyé à ce rythme, même inchangé (0 : jamais ; 240 au plus)
```

- **La demande** vient du `heat_demand` des pièces, calculé sur leur sonde avec son hystérésis,
  jamais de ce que disent les vannes (une vanne injoignable garde « ouverte », une vanne grippée
  annonce « chauffe » sans rien ouvrir). Une pièce en `off`, à la sonde muette ou ouverte ne demande rien.
  La demande suit ce que la pièce **joue** : sa cible boost compris (un boost qui la met sous sa
  cible la fait demander), et le mode de la maison (une pièce mise hors-gel par l'absence ne
  demande rien, une pièce qu'une personne a sortie de l'absence, si). Le thermostat lit son
  propre état des pièces, sans repasser par le hub.
- **Démarrer, arrêter** : au moins `min_rooms` pièces demandent depuis `delay` secondes, la source
  démarre ; aucune (ou moins de `min_rooms`), elle s'arrête. Jamais moins de `min_on` minutes en
  marche ni `min_off` minutes à l'arrêt : une demande qui revient trop tôt attend. Ces durées
  comptent depuis que le relais a **basculé** : l'ordre qu'il a accepté, ou plus tard son rapport
  de cet état (le hub renvoie l'ordre d'un interrupteur tant qu'il ne dit pas avoir obéi). Un
  ordre qui revient en erreur sans être un refus net (pilote indisponible, occupé, en erreur, sans
  réponse, issue inconnue) a pu être exécuté quand même, en retard ou renvoyé par le hub : le
  relais est alors tenu pour basculé à cet instant, et rien ne le défait avant ses `min_on` /
  `min_off`. Le doute est levé par un ordre accepté (les durées repartent de là) ou par le relais
  qui rapporte cet état (elles partent de son rapport). Un redémarrage de Moli fait aussi repartir
  les durées : on ne sait pas depuis quand le relais est dans son état.
- **Points** (en lecture) : `on` (l'état que le relais a pris : son dernier ordre accepté, ou
  celui qu'il rapporte après un ordre revenu en erreur), `demand` (assez de pièces demandent),
  `demanding` (les noms des pièces qui demandent, séparés par des virgules), `runtime_today`
  (minutes de marche depuis minuit, d'après `on`), `starts_today` (démarrages depuis
  minuit). L'historique garde `on` et `demand` : combien de temps la chaudière a tourné, et pour qui.
  Le relais est le **membre** de l'appareil de la source. Le tableau de bord la montre en lecture
  seule sur la page Chauffage, et son relais n'y paraît plus comme une prise dans sa pièce.
- **Les compteurs du jour** (`runtime_today`, `starts_today`, `heating_minutes_today`) repartent
  de zéro à minuit, heure de la maison. Un redémarrage de Moli le même jour les reprend là où ils
  étaient (la valeur gardée dans le cache d'état, si elle a été écrite aujourd'hui), à la minute
  près. L'état du relais (`on`) est repris aussi, tel qu'il le rapporte s'il le fait : une
  chaudière en marche avant le redémarrage ne compte pas un démarrage de plus.
- **Les ordres** passent par le hub au nom de la maison (`system`), acteur « Chauffage · <nom> »
  au journal, sous la garde comme ceux des vannes. En **mode miroir**, ils sont refusés et
  journalisés comme tout ordre, et `on` ne bouge pas. Rien n'est décidé ni envoyé dans les 3 min
  qui suivent un démarrage (comme pour les vannes) ; ensuite, l'état voulu est envoyé une fois,
  puis à chaque changement.
- **Le maintien** (`keepalive`) : beaucoup de récepteurs de chaudière (un Secure SRT322 en
  Z-Wave, de nombreux contacts secs sans fil) se mettent en sécurité s'ils n'ont reçu aucun ordre
  depuis un moment (une vingtaine de minutes pour le SRT322) : l'état est renvoyé toutes les
  `keepalive` minutes, même inchangé. 15 par défaut ; 0 pour un relais qui n'en a pas besoin.
  Seule exception : un ordre en doute que plus aucune demande ne veut n'est plus renvoyé par la
  source, et rien n'est envoyé jusqu'à ce que `min_on` / `min_off` permette l'ordre contraire (le
  récepteur qui se met en sécurité s'arrête, ce qui est l'état voulu). Le hub peut encore le
  relancer de lui-même (toutes les 30 s, 5 envois au plus) : la chaudière peut alors démarrer
  jusqu'à 2 min après l'erreur, et tourne ses `min_on`.
- **Un relais refusé ou injoignable** est réessayé au rythme de `keepalive`, 15 min au plus,
  avec l'état voulu du moment (une demande finie entre-temps n'est plus envoyée) ; tant qu'aucun
  ordre n'est accepté (ou que le relais ne rapporte pas l'état d'un ordre en doute), `on`,
  `runtime_today` et `starts_today` ne bougent pas. Le journal le dit une fois, puis une fois
  encore quand le relais répond de nouveau.
- **Plusieurs sources** (deux circuits, une chaudière et une pompe à chaleur) : chacune ses
  pièces. `moli-os check-config` refuse une pièce dans deux sources (une source sans `rooms` les
  prend toutes), une pièce inconnue dans `rooms` ou nommée deux fois, un `id` déjà pris par une
  pièce ou par une autre source (et `maison` avec `[heating_house]`, l'appareil de la maison), un
  relais piloté par deux sources, un `switch` qui n'est pas un
  point d'un autre appareil (pas un `chauffage:…`) ou qui demande le code à chaque fois,
  `min_rooms` hors de 1 au nombre de pièces de la source, des durées négatives ou au-delà des
  bornes ci-dessus, et une source sans aucune pièce `[[heating]]`. Que le relais soit bien
  inscriptible ne se voit qu'une fois son pilote lancé : sinon, ses ordres sont refusés et le
  journal le dit.

### Les programmes de la maison (`[heating_house]`, `crates/moli-heating/src/house.rs`)

Une semaine type ne suffit pas toujours : télétravail, vacances, un jour férié joué comme un
samedi, toute la maison en hors-gel pour un week-end. Avec une table `[heating_house]`, chaque
pièce garde **une semaine par programme**, et un appareil `chauffage:maison` choisit celle que
toutes jouent.

```toml
[heating_house]
programmes = ["Normal", "Télétravail", "Vacances"]   # le premier est celui par défaut
# away = "personnes:maison/everyone_away"            # facultatif : un point en lecture seule, vrai quand personne n'est là
# away_delay = 30                                    # minutes d'absence avant d'agir (0 à 1440)
# away_mode = "off"                                  # "off" (hors-gel) ou le nom d'un programme
```

- **`chauffage:maison`** : `programme` (choix parmi les noms, réglable) ; `today_as` (`none`,
  `monday` … `sunday`, réglable : aujourd'hui, toutes les pièces jouent ce jour-là du programme ;
  revient à `none` à minuit, heure de la maison, et après un redémarrage le lendemain) ;
  `system_mode` (`auto` ou `off`, réglable : écrit sur **chaque pièce**, comme une scène ; une
  seule ligne au journal, celle de l'ordre à la maison ; comme le `system_mode` d'une pièce, il
  met fin aux boosts et aux consignes maintenues ; `auto` remet aussi en `auto` les pièces mises
  en `off` exprès) ; avec `away`, en lecture : `away` (personne n'est là depuis
  `away_delay`) et `away_lifted` (une personne a levé l'absence, voir plus bas). Ses membres sont
  les pièces et leurs vannes : un ordre d'un agent à la maison est jugé sur toutes leurs pièces
  (pièces protégées, heures calmes) et attend la validation d'un humain dès que l'une est
  protégée.
- **Les semaines** : `weekly_schedule_<clé>_<jour>` sur chaque pièce, au même format que
  `weekly_schedule_<jour>`. La clé est le nom du programme en minuscules, sans accents, chaque
  suite d'autres caractères devenue un `_` (« Télétravail » → `teletravail`, « Vacances d'été » →
  `vacances_d_ete`). Un jour jamais réglé est vide et joue celui du **premier** programme ; écrire
  un texte vide sur un autre programme l'y ramène. Les points `weekly_schedule_<jour>` restent
  ceux du **programme choisi** par la maison (même pendant une absence qui joue un autre
  programme) : les lire ou les écrire, comme avant, c'est lire ou écrire celui-là.
  Les semaines sont des points de la pièce, gardés d'un démarrage à l'autre. À l'ajout de
  `[heating_house]`, la semaine qu'avait la pièce devient celle du premier programme ; au
  **retrait** de `[heating_house]`, chaque pièce reprend la semaine du **premier** programme (pas
  celle du dernier choisi), les logs le disent (`[heating_house] removed`) et l'appareil
  `chauffage:maison` disparaît. **Le nom d'un programme est sa clé** : le renommer fait repartir
  ses semaines de celles du premier ; l'ordre, lui, peut changer (le premier est celui par
  défaut).
- **Changer de programme ou de jour** réapplique dans chaque pièce en `auto` le créneau en
  vigueur, et met fin aux réglages à la main sur ses vannes, comme un programme de pièce changé ;
  il s'applique **même pendant une consigne maintenue**, qui prend fin (dit au journal). Le
  boost, lui, reste : il s'ajoute à la nouvelle consigne.
- **L'absence** (`away`) est une **surcouche** : elle n'écrit ni `programme` ni `system_mode` de
  la maison, ni le `system_mode` des pièces. Le point vrai depuis `away_delay` minutes, `away`
  devient vrai et les pièces jouent `away_mode` à la place de ce qui est choisi :
  - `off` : **toutes** les pièces en hors-gel, y compris celles en `heat` (personne n'est là) ;
    leurs vannes reçoivent leur consigne la plus basse, comme en mode `off`, y compris une pièce en
    `regulation = "force"` (pas sa consigne forcée) ; elle ne demande pas de chaleur
    (`heat_demand` faux). Le tableau de bord voit alors une pièce dont `system_mode` dit encore
    `auto` (ou `heat`) et dont `occupied_heating_setpoint` garde la consigne qu'elle reprendra au
    retour, mais dont les vannes sont au plus bas : c'est `chauffage:maison/away` à vrai qui
    l'explique. La correction des vannes n'apprend pas pendant ce temps.
  - un programme : ce programme est joué au lieu de celui qui est choisi (`programme` de la maison
    et `weekly_schedule_<jour>` ne changent pas). Les pièces en `auto` suivent ses créneaux
    (`occupied_heating_setpoint` est le sien) ; les pièces en `heat` ou `off` n'en changent pas.

  Au retour (le point faux), la surcouche disparaît : chaque pièce réapplique le créneau en
  vigueur de ce qui est choisi. **L'absence passe avant le reste** : son début met fin, dans
  chaque pièce, au boost et à la consigne maintenue (dit au journal) ; son début et sa fin
  mettent fin aux réglages à la main sur les vannes, et s'appliquent même pendant un maintien.
  Un maintien qui finit pendant l'absence rend le créneau du programme **joué** (celui
  d'`away_mode`), pas celui du programme choisi. Un point inconnu (pilote qui démarre, appareil
  hors ligne) ne change rien.
  - **Lever l'absence pour toute la maison** : seul l'ordre d'une **personne** (le tableau de
    bord) sur `programme` ou `system_mode` de la maison la lève, jusqu'au prochain retour ; le
    choix écrit est joué aussitôt, et `chauffage:maison/away_lifted` devient vrai. Un automatisme
    ou un agent qui écrit ces points change seulement ce qui sera joué au retour.
  - **Sortir une pièce de l'absence** : l'ordre d'une **personne** sur la consigne, le
    `system_mode`, le boost (`boost`, `boost_minutes`) ou le maintien (`hold_minutes`) d'une
    pièce la sort de l'absence jusqu'à la fin de celle-ci (son point `away_lifted` devient vrai),
    **une fois l'ordre accepté** : un ordre refusé (un maintien hors `auto`, une durée sans boost
    en cours) ne la sort pas. Elle joue alors son mode et son programme comme si personne n'était
    parti : le créneau en vigueur du programme choisi, puis le boost ou le maintien demandé (une
    consigne écrite reste celle écrite), et **les garde au retour** : le retour ne rejoue que les
    pièces que l'absence atteignait encore. **Arrêter** un boost ou un maintien (`boost`,
    `boost_minutes` ou `hold_minutes` à 0) ne sort pas la pièce de l'absence : un clic sur
    « arrêter » dans une maison vide ne la remet pas à chauffer. Celui d'un automatisme ou d'un
    agent est seulement gardé pour le retour.
  - **Au redémarrage**, l'absence en cours, sa levée et les pièces qui en sont sorties sont
    gardées (ce sont des points, relus du cache d'état) : un redémarrage ne remet ni le chauffage
    au minimum sous le nez de quelqu'un qui l'avait levée, ni une maison vide à chauffer pendant
    `away_delay`. Si quelqu'un est rentré entre-temps, le premier coup d'œil au point le voit.
  - **Le point `away` doit être en lecture seule** (comme `personnes:…/everyone_away`) : s'il
    était inscriptible, un agent qui l'écrirait passerait toutes les pièces en absence, protégées
    comprises, sans que la garde les regarde. `check-config` refuse une aide (`helpers`) ; le
    chauffage ne suit jamais un point qui se dit inscriptible une fois son pilote lancé (dit une
    fois au journal).
- `moli-os check-config` refuse : une table sans `[[heating]]`, de 1 à 8 programmes, un nom vide,
  avec des espaces autour ou de plus de 40 caractères, deux noms de même clé, un `away` qui n'est
  pas un point d'un autre appareil ou qui est une aide, un `away_mode` qui n'est ni `off` ni un
  programme, et une pièce d'id `maison` (l'appareil de la maison).

### Les modes et la semaine de la maison (`crates/moli-heating/src/modes.rs`)

Au-dessus des programmes, la maison nomme ses températures et sa semaine : **Confort 19°, Eco
17°, Absent 16°, Off 0°**, des types de journées (**Travail**, **Repos**) posés sur les jours.
Tout vit sur `chauffage:maison`, en trois points texte JSON (réglables, sémantique `config`,
gardés d'un démarrage à l'autre) :

- **`modes`** : `[{"name": "Confort", "temp": 19}, …]` — 1 à 8 modes, des noms uniques (comptés
  comme les programmes : minuscules, sans accents), des températures de 0 à 30 °C sur le
  demi-degré. **0 °C est `off`** (voir plus bas).
- **`day_types`** : `[{"name": "Travail", "slots": [{"time": "08:00", "mode": "Eco"}, …]}, …]` —
  1 à 8 types, chacun de 1 à 6 créneaux (comme les semaines des pièces), le premier à 00:00, les
  heures croissantes, chaque mode existant.
- **`week`** : `{"monday": "Travail", …, "sunday": "Repos"}` — les sept jours, chacun vers un
  type de journée, **retenu par son nom**.

Les trois ensemble se lisent séparément : un écrit est **validé contre les deux autres**, donc
renommer ou retirer un mode dont un créneau se sert est refusé (et dit), retirer ou renommer un
type de journée que la semaine joue est **refusé** (la semaine nomme ses types : un remplacement
par d'autres noms ne détourne pas des jours), et le mode actif dont le nom disparaît **finit**
(dit au journal). Chaque pièce peut s'écrire seule (les modes d'abord), la semaine ne se
complète qu'aux sept jours. Quand le trio est complet, il écrit les semaines du programme
**« Calendrier »** (`weekly_schedule_calendrier_<jour>` de chaque pièce) : les créneaux dépliés,
chaque température **bornée à la pièce** (min … max) — un mode à 0 °C y donne le minimum de la
pièce, un mode à 30 °C son maximum. Ce programme est ajouté aux programmes de la maison s'il n'en
porte déjà un dont la clé soit `calendrier` ; les semaines écrites à la main sur les programmes
de la maison **ne sont jamais écrasées**. Le calendrier **compte dans la limite des programmes**
(1 à 8) : une maison déjà pleine n'a pas de place pour lui — ses écritures sont refusées, en
disant pourquoi. Une maison qui porte déjà un programme dont la clé est `calendrier` (même écrit
autrement, « calendrier » en minuscules) l'a déjà donné au calendrier. Pour jouer le calendrier,
choisissons le programme « Calendrier » (ou un mode, ci-dessous).

- **`mode`** (réglable) : `programme` (le calendrier joue) ou le nom d'un mode, appliqué
  aussitôt à toute la maison. **`mode_minutes`** (réglable, 0 à 720) : la durée du mode, 0
  jusqu'au début du lendemain heure de la maison (les changements d'heure compris) ;
  **`mode_until`** (lecture) : sa fin en RFC 3339, vide sans mode ; **`mode_cut`** (lecture) :
  les pièces qu'un mode à 0 °C a coupées. Un mode : chaque pièce en `auto` prend sa température
  en consigne **maintenue** jusqu'à la fin (comme un boost écrit), les boosts en cours
  finissent ; une pièce éteinte **à la main** (hors `mode_cut`) est laissée telle quelle — une
  pièce coupée par la maison ou par un mode (`mode_cut`) remonte à la température du mode, et une
  pièce éteinte à la main **pendant** un mode sort de sa mémoire : sa fin ne la relève pas. Un
  mode qui en remplace un autre **garde la liste** : ses pièces à elles restent à sa fin. Un
  mode à
  0 °C met en `off` les pièces allumées, leurs vannes à leur plus bas — pas un « 0 °C strict » :
  le moteur n'écrit jamais sous le minimum d'une pièce — et retient **les pièces qu'il a
  coupées seules** (`mode_cut`) : à la fin, seules elles reviennent en `auto` (au journal). La
  garde hors-gel de la maison cède au mode. À la fin (durée écoulée, minuit, `programme`
  redemandé, ou un choix de la maison écrit par-dessus — `programme`, `today_as`,
  `system_mode`), le calendrier rejoue, les maintiens tombent. **L'ordre d'une personne sur
  `mode` lève une absence en cours**, comme sur `programme` ; pendant une absence, **seul un
  ordre d'une personne** applique un mode (un mode chaufferait une maison vide).
- **Changer la température d'un mode en cours** le garde (nom et fin), et les pièces et les
  semaines du programme « Calendrier » prennent la nouvelle.
- **Au redémarrage**, chaque pièce se relit séparément : une pièce illisible est laissée telle
  quelle (dit au journal), les autres tiennent. Un `mode_until` déjà passé fait tomber le mode
  et le calendrier reprend — et les pièces que le mode avait coupées reviennent en `auto`, dès
  le démarrage.

## `z2m` : Zigbee via Zigbee2MQTT (`crates/moli-z2m`)

- **Couvre** : tous les appareils Zigbee que Zigbee2MQTT sait décrire (~4 000), sans code par marque.
- **Protocole** : MQTT local (1883 par défaut), abonnement à `{base}/#`. Commandes publiées sur `{base}/{friendly_name}/set`.
- **Configuration** :

```toml
[[driver]]
id = "z2m"
kind = "z2m"
[driver.options]
host = "127.0.0.1"          # défaut
port = 1883                 # défaut
base_topic = "zigbee2mqtt"  # défaut
# username = "moli-os"
# password_env = "MOLI_Z2M_PASSWORD"   # NOM de la variable, jamais le mot de passe ;
#                                      # sans elle : le coffre (secrets set <instance> password)
# client_id = "…"                      # défaut : moli-os-<instance>
# impulse_points = ["z2m:0x…/state_l1"]  # relais câblés en déclencheur (portail, garage)
```

- **Secrets** : mot de passe MQTT éventuel dans la variable d'environnement nommée par `password_env`,
  sinon dans le coffre : `printf %s "$V" | moli-os secrets set <instance> password`.
- **Points** : construits depuis les `exposes` du message retenu `bridge/devices` (`src/catalog.rs`). Clé = propriété Z2M ; les composites sont aplatis (`color.x`). Écriture si le bit `set` de Z2M est présent, **sauf** membres d'un composite (Z2M refuse un membre seul). Une exposition de catégorie `config` a la sémantique `config`. Les énumérations numériques sont exposées en texte et reconverties en nombre à l'envoi. **Lumières** : la luminosité Zigbee (0–254, `value_max`) est exposée en % (0–100, unité `%`), comme les autres pilotes ; conversion arrondie à la lecture et à l'envoi, une ampoule allumée n'est jamais affichée à 0 %. La température de blanc reste en mired ; une ampoule en mode couleur (`color_mode` autre que `color_temp`) la publie vide (`null`), comme Hue, pour que les pages montrent la couleur. **Couleur** : un composite `color {x, y}` réglable donne en plus un point `color` réglable (texte « #rrggbb », sens `color`, comme Hue), envoyé en CIE xy (`moli_core::color`) et relu depuis `color.x` / `color.y` ; les membres restent en lecture seule pour l'historique. Le tableau de bord et les luminaires proposent alors couleurs et blancs. **Flamme** (`src/flame.rs`) : la plupart des lampes Zigbee n'ont pas d'animation à elles (l'`effect` Zigbee est un clignotement pour repérer la lampe). Une lampe qui prend une couleur et se règle en luminosité gagne donc deux valeurs dans son point `effect` (créé si elle n'en a pas, et rendu lisible) : `flame` et `no_effect`. `flame` est jouée par le pilote : toutes les 1,3 à 2,3 s, un fondu lent (`transition` de 1 à 2 s) vers un ambre un peu différent et un niveau entre 0,82 et 1,22 fois la luminosité choisie, avec un léger creux une fois sur dix. Volontairement doux, et un seul ordre à la fois par lampe (envoi sans file : un fondu qui ne passe pas est sauté) pour laisser le réseau Zigbee libre. Pendant la flamme, les retours de niveau et de couleur de la lampe ne sont pas publiés : la luminosité enregistrée reste celle que la personne a choisie, et l'historique ne se remplit pas. Le curseur de luminosité règle le niveau autour duquel la flamme bouge. Une couleur, un blanc, un autre effet ou l'extinction (par Moli ou au bouton de la lampe) arrêtent la flamme ; `no_effect` l'arrête et remet la luminosité choisie (la lampe reste ambre). Après un redémarrage, une lampe enregistrée en `flame` et encore allumée la reprend. La ronde des couleurs de la lampe elle-même (`colorloop`, Zigbee) tourne jusqu'à `stop_colorloop` et la lampe ne dit jamais qu'elle la joue : sur ces lampes, le pilote la tient en mémoire dans `effect` et traduit `no_effect` en `stop_colorloop`, pour qu'une ambiance ou une scène l'arrête avant de poser autre chose. **Migration** : au déploiement, l'historique `brightness` des ampoules Z2M passe de 0–254 à 0–100 (les anciennes valeurs restent sur 254 dans les graphiques) ; une automatisation écrite avec un seuil brut (`> 200`) est à reprendre. **Volets** (`cover`) : `position` a le sens `position` (0–100 %, 100 = ouvert), posé par le pilote pour un expose `cover` et jamais déduit du nom ; `state` (`OPEN` / `CLOSE` / `STOP`) est un ordre, de sens `other`, jamais un interrupteur ; `moving` (`UP` / `STOP` / `DOWN`) est lu tel quel. **Migration** : au déploiement, `state` d'un volet cesse d'être un interrupteur (`on_off` → `other`) et `position` passe de `other` à `position` ; l'historique et les automatisations qui lisaient `state` comme un interrupteur sont à reprendre. **Contacts** : `contact` est repris tel que Z2M le publie (`true` = fermée), alors que Z2M le déclare avec `value_on: false`. **Relais à impulsion** (`impulse_points`) : un relais qui pilote un contact sec (portail, porte de garage, ZG-2002-RF en mode `inching`) ressemble à un interrupteur dont l'état retombe à éteint ; Z2M ne dit pas à quoi il est câblé, et le retour à `OFF` est aussi celui d'une minuterie, donc rien n'est déduit : le propriétaire liste les identifiants de points (`z2m:<IEEE>/state_l1`). Un point listé (interrupteur réglable seulement) devient une énumération à une seule valeur, `cycle`, de sens `control` (un agent demande toujours l'accord d'une personne), en écriture seule : l'ordre part en `state_lN: "ON"`, l'état renvoyé n'est jamais publié ni relu. Un identifiant inconnu ou non éligible est signalé dans les journaux. Dans les pièces, un appareil à un seul relais est une tuile comme les autres (son nom, « Impulsion », une porte de garage ou un portail selon son nom) : un toucher envoie l'impulsion. Avec plusieurs relais, le tableau de bord montre un bouton « Impulsion » par relais (« Relais 1 », « Relais 2 ») ; la fonction de chaque relais se dit par le nom de l'appareil. **Migration** : un relais déclaré cesse d'être un interrupteur (`on_off` → `control`) ; une règle, un favori ou un historique qui lisait son état est à reprendre. **Boutons et télécommandes** : `action` (`single`, `double`, `hold`…) est un appui, pas un état : chaque appui est transmis, même deux fois le même de suite (`pulse_state`, comme Hue et Dirigera), donc un automatisme se déclenche à chaque fois. Un message retenu, rejoué par le broker quand Moli se connecte, n'est pas un appui ; un `action` vide (Z2M l'efface juste après) non plus, et le dernier appui reste affiché (#198). Un bouton en mode `event` (`operation_mode`) n'envoie que `single`, `double`, `hold`… : certains boutons Tuya y ajoutent, environ 250 ms après un appui, l'action du mode `command` (`double` puis `on`, `hold` puis `off`) ; Moli écarte alors `on`, `off`, `brightness_*` et `color_temperature_*`, sans appui ni affichage (#214). Mode inconnu ou `command` : rien n'est écarté. `action` a le sens `press` (#211). **Plantes** : `soil_moisture` a le sens `soil_moisture` (humidité de la terre, %) ; le `dry` d'un capteur de sol Tuya (COOLO CS-201Z…) prend le sens `soil_dry` (la plante a soif), seulement à côté d'une humidité du sol : un `dry` seul garde le sens `other`. Ce n'est jamais une alerte de sécurité. Le tableau de bord montre une pastille « plante » dans la pièce, et la température et l'humidité du pot ne comptent pas dans celles de la pièce ; l'assistant ne les lit pas non plus comme celles de la pièce. **Migration** : `soil_moisture` et `dry` passent de `other` à leur sens ; une automatisation qui lisait `dry` garde la même clé. **Météo** (station Shelly WS90, capteur de vent générique) : un point en lecture seule reçoit son sens météo d'après le nom que Z2M lui donne et son unité, jamais d'après le nom seul : `wind_speed` → `wind_speed`, `gust_speed` → `wind_gust` (en m/s chez Z2M : convertis en km/h, × 3,6, bornes comprises), `wind_direction` en ° → `wind_direction`, `rain_rate` en mm/h → `rain_rate`, `uv_index` sans unité → `uv_index`. Une autre unité, ou un point réglable (la vitesse d'un ventilateur), garde son sens d'avant. Le `precipitation` de la WS90 est un compteur sans fin : ce n'est pas `rain_today`. **Migration** : le vent d'une station Z2M passe de m/s à km/h ; son historique et un seuil d'automatisme en m/s sont à reprendre.
- **Identité** : adresse IEEE. Le `friendly_name` ne sert qu'au routage des sujets.
- **Découverte** : chaque nouveau `bridge/devices` recharge le catalogue (appareils disparus retirés ; coordinateur et appareils désactivés exclus). Disponibilité via `<nom>/availability` (`{"state":"online"}` ou `online`).
- **Groupes** (`src/groups.rs`, #396) : chaque groupe de `bridge/groups` dont tous les membres sont connus devient un appareil `z2m:group-<id>`, avec ses membres (la garde voit leurs pièces) et les points de lumière que tous ses membres ont en écriture (`state`, `brightness`, `color_temp`, `color`), encodés comme ceux de son premier membre, leurs plages réduites à ce que tous acceptent (un blanc trop chaud ou trop froid pour un membre n'est pas proposé). Un ordre part en un seul message sur `<nom du groupe>/set`, que le réseau porte à tous les membres à la fois ; l'état publié par Z2M pour le groupe est relu. Tant qu'un membre joue la flamme, l'ordre part membre par membre, comme chacun le prendrait (la flamme arrêtée, ou son niveau déplacé) : sinon le fondu suivant le déferait. Garde : un groupe dont un membre n'a pas de pièce est retenu comme ce membre avec `protect_unassigned`, et n'est à aucun invité ; un `[[guard.code_each_time]]` posé sur le point d'un membre vaut pour le même point du groupe. Piège : une ampoule retirée du groupe pendant qu'elle était hors ligne garde le numéro du groupe en mémoire et peut encore répondre à ses ordres ; la réappairer ou la retirer à nouveau, en ligne. Le topic est le nom lu dans `bridge/groups`, jamais un texte de la configuration : un groupe dont le nom contient `/`, `+` ou `#`, un groupe vide ou avec un membre inconnu de Moli est écarté (signalé dans les journaux). Les groupes sont reconstruits à chaque `bridge/groups` et à chaque `bridge/devices`, dans n'importe quel ordre. Usage : la clé `group` d'un luminaire (`[[fixture]]`, `moli-lights`).
- **Pièges** : Z2M ne rejoue pas les états aux nouveaux abonnés. Les appareils sur secteur (routeurs) sont donc interrogés une fois par exécution via `/get`, un toutes les 500 ms pour ne pas saturer le réseau ; les appareils endormis restent couverts par le cache d'état du hub. Taille de paquet portée à 4 Mio (`bridge/devices` grossit avec le réseau). Les propres `/set` et `/get` de Moli reviennent par `#` : ignorés. Une commande reçue avant que le broker ait accepté la connexion (`ConnAck`) est **refusée** (`broker injoignable`) au lieu d'être acquittée puis perdue ; toute erreur de connexion termine l'exécution (le superviseur vide la file et reconnecte).
- **Tests** : `src/catalog.rs` sur des fixtures réelles `integrations/z2m/fixtures/bridge_devices.json` (12 appareils) et `state.json` : typage, décodage, encodage des commandes, composites, lectures à la demande ; `src/groups.rs` sur `bridge_devices_lights.json` et `bridge_groups.json` (adresses inventées) : groupe utilisable, groupe vide, membre inconnu, nom avec `/`, `+` ou `#`, encodage et état, blancs communs à tous les membres ; `src/lib.rs` : un groupe devient un appareil que `bridge/groups` arrive avant ou après `bridge/devices`, et un ordre au groupe part membre par membre tant qu'un membre joue la flamme.

## `matter-server` : Matter, client d'un Matter server (`moli-matter-server`)

Pilote `matter-server` (le Matter natif de l'amont est `matter`, un autre pilote) : client d'un **Matter server** (python-matter-server ou matter.js) : le serveur garde la fabric et
les sessions avec les appareils, Moli l'écoute par son WebSocket (`start_listening`, puis
`attribute_updated`, `node_updated`, `node_removed`). Aucune session Matter propre : une lampe qui a
déjà un contrôleur ne reçoit aucune charge de plus. Les commandes passent par `device_command` du serveur (`On`/`Off`, `MoveToLevelWithOnOff`, `MoveToColorTemperature`, `MoveToColor`).

```toml
[[driver]]
id = "matter-server"
kind = "matter-server"

[driver.options]
host = "127.0.0.1"   # défaut ; le serveur écoute sur le port 5580 (défaut)
# port = 5580
# writable = [2, 4]            # numéros de nœuds commandables ; absent = tous, [] = aucun
# color_temp_k = [2700, 6500]   # kelvin, plus chaud puis plus froid : plage réelle des lampes sans profil
#
# Un profil par modèle (`ProductName` Matter) : ce que la lampe fait vraiment, d'après le fabricant.
# [driver.options.models.H61E6]
# color_temp_k = [2000, 9000]
```

- **Points** : une table cluster/attribut (`src/map.rs`) : état (6/0), luminosité (8/0),
  température de couleur (768/7), couleur (768/3 et 768/4 réunis en `#rrggbb`), température, humidité,
  éclairement, présence, contact et fuite d'eau. Le cluster 69 (`BooleanState`) est un contact ou une fuite d'eau
  selon le type d'appareil de l'endpoint (`Descriptor` 29/0 : 0x0015 contact, 0x0043 fuite d'eau) ; tout autre type est ignoré. Mêmes conventions que Hue : **luminosité en pourcentage** (le niveau
  Matter 0-254 est converti, comme l'API officielle de Govee 1-100), couleur en `#rrggbb`, température de
  couleur en mireds. **Un appareil Moli par endpoint** : `<nœud>` pour l'endpoint 1, `<nœud>-<endpoint>` pour les autres (clés sans préfixe) ; `writable` reste par nœud. **Migration** : les points `e<n>_…` d'un nœud multi-endpoints passent sur l'appareil `<nœud>-<n>`.
- **Ponts** : un endpoint derrière un pont (cluster 57, `BridgedDeviceBasicInformation`) est **ignoré** : ses points ne se mêlent pas à ceux du nœud-pont. Les appareils pontés ne sont pas encore des appareils Moli (limite connue).
- **Connexion** : le WebSocket du Matter server n'a ni mot de passe ni TLS : le garder sur la même machine ou derrière un tunnel (`host = "127.0.0.1"` par défaut). Un `server_info` est envoyé toutes les 30 s de silence ; sans aucun message pendant 95 s, le pilote se reconnecte. Le premier message (`start_listening`, tous les nœuds) peut atteindre 16 Mio.
- **Identité** : numéro de nœud. Nom : `NodeLabel`, sinon produit + numéro. Pas de pièce dans Matter :
  étiquettes de Moli.
- **Température de couleur** : bornée à la plage du modèle (`models`, sinon `color_temp_k`), pour le point et la commande : des lampes Wi-Fi annoncent 15-6535 K alors que la plage réelle est 2700-6500 K, et hors plage elles s'éteignent presque.
- **Tests** : `src/map.rs` sur `integrations/matter-server/fixtures/nodes.json` (9 lampes réelles) : points, valeurs, accès selon `writable`, encodage des commandes.

## `zwave` : Z-Wave via zwave-js-ui (`crates/moli-zwave`)

- **Couvre** : tous les nœuds Z-Wave décrits par le gateway zwave-js-ui (lumières, prises,
  capteurs sur pile) ; on/off et niveau écrivables, tout le reste en lecture seule ; aucun
  code par marque.
- **Protocole** : MQTT local (1883 par défaut), abonnement à `{base}/#`. Commandes publiées
  sur `{base}/{nom}/{cc}/{endpoint}/{prop}/set` (payload JSON brut : `true`/`false` pour
  CC 32 sur `currentValue` et CC 37 sur `targetValue`, nombre pour CC 38 sur
  `targetValue` : le niveau `0`–`99`, ou `255` pour `on`, qui rallume au niveau
  précédent) ; les mises à jour d'état arrivent enveloppées `{time, value}` (défaut de la
  passerelle, déballées par le pilote) ; disponibilité sur `{base}/{nom}/status`
  (`true`/`false`) ; bootstrap par l'API `getNodes` du gateway (topic
  `{base}/_CLIENTS/ZWAVE_GATEWAY-{mqtt_name}/api/getNodes/set`, payload `{"args":[]}`,
  réponse sur le même topic sans le `/set`).
- **Configuration** :

```toml
[[driver]]
id = "zwave"
kind = "zwave"
[driver.options]
host = "127.0.0.1"          # défaut
port = 1883                 # défaut
base_topic = "zwave"        # défaut
# mqtt_name = "zwave-js-ui" # défaut — nom du client MQTT de la passerelle (champ « Name » du panneau MQTT ;
                           # la variable d'environnement MQTT_NAME de la passerelle le remplace si définie)
# username
# password_env = "MOLI_ZWAVE_PASSWORD"   # NOM de la variable, jamais le mot de passe
# client_id
```

- **Secrets** : mot de passe broker éventuel dans la variable d'environnement nommée par
  `password_env` ; jamais dans `moli.toml`.
- **Points** : `on` (CC 32 Basic, 37 Switch Binary, 38 Switch Multilevel : le number de
  CC 38 est décodé en booléen) et, écrivable, le niveau CC 38 — lu sur `currentValue`, le
  vrai niveau (`targetValue` ne garde que le dernier ordre, `255` après un `on`, et un
  appareil qui ne rapporte pas sa cible le laisse là), écrit sur `targetValue`, et pris sur
  le seul endpoint où il s'écrit. Il est exposé sous la clé `brightness` (la clé standard
  des lumières, celle que l'interface « maison » et les ambiances cherchent, comme Hue et
  Dirigera) quand la classe de device est un vrai variateur : le niveau Z-Wave (0–99)
  y est en % (0–100, unité `%`), comme les autres pilotes ; arrondi vers le bas à la
  lecture et vers le haut à l'envoi, chaque pourcentage revient tel quel sauf 99 % (relu
  100 %), et un variateur allumé n'est jamais affiché à 0 %. Sinon `level`, à l'échelle
  de l'appareil (0–99 ; volets, et le mode accumulation sans `getNodes`, où le premier
  `currentValue` CC 38 suffit à créer `on` et `level`) ; `battery` (CC 53 `batteryLevel`
  ou CC 128 `level`, %), `temperature` / `humidity` (CC 31/49 : « Air temperature »,
  « Relative humidity »),
  `power` (CC 50, clé 66049, W) en lecture ; un (cc, property) inconnu est ignoré proprement.
  Sémantique du point de niveau : `Brightness` uniquement si la classe de device du
  nœud est Multilevel Switch (generic 0x11) avec specific 0x01/0x02 — sinon `Other`,
  sinon la garde ne traite pas le nœud comme une lumière (un module de volet CC 38
  nommé « Portail » doit rester vérifiable par le nom). `native_name` conserve le nom
  brut du gateway (accents et espaces intacts) ; seul le sujet MQTT est assaini.
- **Identité** : `nodeId` zwave (`<instance>:<nodeId>`), jamais le nom ; le nom et la
  localisation zwave-js servent de suggestions (`native_name`, `native_room`).
- **Graine** : après chaque réponse `getNodes`, chaque point est semé avec la valeur et
  l'horodatage (`lastUpdate`, ms) de la passerelle : un point restauré après redémarrage
  est libéré immédiatement — la passerelle ne publie un sujet de valeur que quand la
  valeur change, sans cela une valeur restaurée stagnerait derrière sa porte
  « premier échantillon en ligne » jusqu'au prochain changement réel (plusieurs heures
  pour un contacteur qui ne bouge qu'avec le plan de chauffage) — et un échantillon en
  ligne qui a divergé (publication manquée) est resynchronisé. Un point déjà vivant et
  conforme à la graine est laissé tel quel : la graine ne déplace pas son horodatage,
  donc le rafraîchissement de 300 s est un no-op, même si la réponse arrive en double.
- **Pièges** : le gateway ne rejoue pas les états sans le flag retain → bootstrap `getNodes`
  à chaque connexion (fenêtre initiale de 15 s), puis réessai toutes les 30 s jusqu'à
  la première réponse acceptée, puis rafraîchissement périodique toutes les 300 s (les
  nœuds appairés ou renommés ensuite apparaissent sans redémarrage ; si la première
  fenêtre de 15 s passe sans réponse, un avertissement journalise le sujet interrogé —
  vérifier `base_topic` et `mqtt_name`) ; le fallback tolérant par
  accumulation des topics vus n'est armé qu'après cette première fenêtre (pas de fantômes
  `zwave:<nom>` si la réponse arrive après quelques secondes) ; un nœud
  n'est marqué hors ligne que sur `status` `false` après avoir été vu en ligne (un capteur
  sur pile jamais vu reste disponible) ; le shape de `getNodes` et la sérialisation des
  propertyKeys (CC 49) sont confirmés sur la cible (capture réelle + test
  on/off sur nœud neutre) ; les sujets supposent la passerelle en mode `VALUEID` avec
  `nodeNames` (`"gateway": {"type": 0, "nodeNames": true}` dans `settings.json`) — sans
  cela la passerelle reste en mode `NAMED` et **ne publie aucun sujet de valeur** ; ne pas
  cocher « Ignore location » dans la passerelle : le pilote préfixe chaque sujet par la
  localisation du nœud quand elle existe (cf. `getNodes`), et un sujet sans préfixe ne
  serait plus associé à son appareil ; les mises à jour d'état arrivent enveloppées
  `{"time", "value"}` (défaut de la passerelle, déballées par le pilote) ; ne jamais
  journaliser les `MqttOptions` (le `Debug` affiche le mot de passe) ; une commande avant
  `ConnAck` est refusée (`broker injoignable`), jamais acquittée puis perdue ; le succès
  d'une écriture n'est pas vérifié (la passerelle n'acquitte pas les commandes).
- **Tests** : `src/catalog.rs` sur les fixtures `integrations/zwave/fixtures/get_nodes.json`
  (6 nœuds synthétiques, dont un moteur de volet CC 38), `value_messages.json` et
  `get_nodes_real.json` (capture réelle anonymisée) : découverte, typage, décodage,
  encodage on/niveau, tolérance (enveloppe, propertyKey, bornes), règles de disponibilité
  et de config, graines du snapshot.

## `rfxcom2mqtt` : 433 MHz via rfxcom2mqtt (`crates/moli-rfxcom2mqtt`)

- **Couvre** : les sondes (température, humidité, pression, batterie, signal) et les
  interrupteurs 433 MHz (`lighting1`…`lighting6` : prises Chacon, DIO, KlikAanKlikUit…)
  qu'un pont rfxcom2mqtt annonce par sa découverte Home Assistant ; aucun code par marque.
  Le pilote passe par la passerelle, comme `z2m` : le nom `rfxcom` reste libre pour un
  pilote qui parlerait directement au RFXtrx sur son port série, comme `zigbee`.
- **Protocole** : MQTT local (1883 par défaut). Abonnement d'abord à
  `{discovery}/+/+/config`, `{discovery}/+/+/+/config` et `{base}/bridge/status`
  (retenu), puis, une fois la découverte calme (aucune nouvelle configuration pendant 1 s,
  15 s au plus), à `{base}/devices/#` : le broker n'ordonne pas les messages retenus d'un
  abonnement à l'autre (vérifié : les états retenus arrivaient avant la plupart des
  configurations), et un état reçu avant la configuration de son appareil serait perdu. À
  ce moment, les appareils d'une exécution précédente que le pont n'annonce plus sont
  retirés, seulement si le pont a dit `online` et annoncé au moins un appareil : un broker
  redémarré sans persistance, ou un pont qui n'a pas encore publié ses configurations, ne
  vide pas la maison. Commandes
  publiées sur le `command_topic` de la configuration de l'interrupteur
  (`{base}/cmd/{type}/{sous-type}/{id}/{unité}`, payload `On` / `Off`), refusées si ce
  sujet ne commence pas par `{base}/cmd/`.
- **Configuration** :

```toml
[[driver]]
id = "rfxcom"
kind = "rfxcom2mqtt"
[driver.options]
host = "127.0.0.1"                 # défaut
port = 1883                        # défaut
base_topic = "rfxcom2mqtt"         # défaut (mqtt.base_topic du pont)
discovery_topic = "homeassistant"  # défaut (homeassistant.discovery_topic du pont)
# username = "moli-os"
# password_env = "MOLI_RFXCOM_PASSWORD"   # NOM de la variable, jamais le mot de passe
# client_id = "…"                        # défaut : moli-os-<instance>
```

- **Appareils** : uniquement ceux d'une configuration de découverte dont le `state_topic`
  est sous `{base}/devices/`. Un récepteur 433 MHz entend toute la rue (plus de mille
  sujets d'état retenus sur une maison réelle) : un sujet d'état sans configuration ne
  crée jamais d'appareil. Les configurations des autres ponts du broker (Zigbee2MQTT)
  sont écartées avant d'être lues. Une configuration vidée retire son point, la dernière
  retire l'appareil. Un appareil qui n'a que `rssi` n'est pas publié (le capteur de signal
  que rfxcom2mqtt annonce sur l'identifiant nu d'un interrupteur, où aucun état n'arrive).
  Plafonds : 2 000 appareils par pont, 64 points par appareil ; au-delà, les nouvelles
  configurations sont ignorées.
- **Points** : `temperature` (°C), `humidity` (%), `pressure` (hPa, champ `barometer`),
  `battery` (%, le niveau RFXtrx 0–9 converti), `rssi` (0–15, sens `signal_strength`) ;
  `on` (sens `on_off`, écriture) pour un `switch`, décodé depuis `command` avec ses
  `payload_on` / `payload_off` ; un autre champ de capteur en lecture seule sous son nom
  en `snake_case` (valeur scalaire seulement : un objet ou un tableau est écarté) ; un
  `binary_sensor` lu sans sens (`other`).
- **Identité** : le sujet d'état sous `{base}/devices/` (`rfxcom:0x5A01`,
  `rfxcom:0x00ABCDE1_12`) ; `device.name` de la configuration en `native_name`, suivi de
  l'unité pour un interrupteur. Deux sujets qui donneraient le même identifiant
  (`0x01/12` et `0x01_12`) : le premier annoncé le garde, l'autre est ignoré.
- **Disponibilité** : `{base}/bridge/status` (`online` / `offline`) pour tous les
  appareils ; un appareil annoncé pendant que le pont est hors ligne naît hors ligne.
- **Pièges** : le 433 MHz n'acquitte rien : une commande réussie est remise au pont, pas
  forcément entendue ; l'état relu est l'écho du pont (`{"type","command",…}`, sans `id`
  ni `rssi`). Une sonde Oregon change d'identifiant au changement de piles. Une commande
  avant `ConnAck` est refusée (`broker injoignable`). Taille de paquet portée à 1 Mio (les
  configurations des autres ponts passent par le même préfixe).
- **Tests** : `src/catalog.rs` sur `integrations/rfxcom2mqtt/fixtures/discovery.json` et
  `states.json` (captures réelles anonymisées) : appareils issus de la seule découverte,
  typage, décodage des trames et des échos, encodage `on`, retrait, refus d'un sujet de
  commande étranger, collision d'identifiants, plafonds ; `src/lib.rs` : routage des
  sujets, état du pont, conditions du nettoyage, décision de commande.

## `valetudo` : aspirateurs robots Valetudo (`crates/moli-valetudo`)

- **Couvre** : tout robot qui tourne sous [Valetudo](https://valetudo.cloud) (Roborock, Dreame,
  Xiaomi…), sans cloud. Une instance = un broker ; chaque robot qui y publie devient un appareil.
- **Protocole** : MQTT local (1883 par défaut), convention Homie de Valetudo. Abonnement à
  quelques sujets sous `{prefix}/+/` seulement : `$state`, `$name`, `$nodes`,
  `StatusStateAttribute/+`, `BatteryStateAttribute/level`, `FanSpeedControlCapability/preset` et
  son `$format`, `CurrentStatisticsCapability/+`. Jamais la carte (`MapData`, gros et fréquent).
  Ordres sur `{prefix}/{identifiant}/BasicControlCapability/operation/set` (`START`, `STOP`,
  `PAUSE`, `HOME`), `LocateCapability/locate/set` (`PERFORM`) et
  `FanSpeedControlCapability/preset/set`.
- **Configuration** :

```toml
[[driver]]
id = "valetudo"
kind = "valetudo"
[driver.options]
host = "192.168.1.x"
# port = 1883
# topic_prefix = "valetudo"              # « Topic prefix » de Valetudo
# username = "moli-os"
# password_env = "MOLI_VALETUDO_PASSWORD" # NOM de la variable ; sinon le `password` du coffre
# client_id = "…"                        # défaut : moli-os-<instance>
```

- **Appareils** : un robot naît quand son `$nodes` arrive (ses capacités) ; ce qu'il a publié
  avant (état retenu) est gardé et publié avec lui. Il est republié quand ses points changent
  (puissances annoncées dans `$format`, capacités). Identité : `valetudo:<identifiant>`
  (lettres, chiffres, `-` et `_`, 64 au plus) ; nom : `$name`. 16 robots au plus par instance.
  Un robot retiré du broker n'est pas supprimé : il reste hors ligne.
- **Points** (seulement si le robot a la capacité) : les clés des robots Tuya, que lit la carte
  robot de l'Accueil (`VacuumCard.svelte`) : `clean`, `pause`, `dock` (écriture, `Control` :
  accord humain pour un agent), `locate` (écriture), `state` (le mot de Valetudo : `docked`,
  `idle`, `cleaning`, `paused`, `returning`, `error`, `moving`, `manual_control`), `battery` (%),
  `fan_speed` (écriture, `Config`, les puissances du robot), `clean_time` (s) et `clean_area` (m²,
  au dixième, depuis des cm²) si les statistiques courantes sont exposées, `fault` (`Alert` : état
  `error` ou erreur d'une gravité autre que `none`) et `detail` (`error_description`).
  Lus : `clean` vrai en `cleaning` ou `paused`, `pause` en `paused`, `dock` en `returning`.
- **Ordres** : `clean` vrai → `START`, faux → `STOP` ; `pause` vrai → `PAUSE`, faux → `START`
  (Valetudo reprend la session) ; `dock` vrai → `HOME`, faux → `STOP` ; `locate` vrai →
  `PERFORM` ; `fan_speed` → la puissance, si le robot l'annonce. Refusés : broker injoignable,
  robot inconnu ou hors ligne, capacité absente. Un ordre réussi est remis au broker : l'état
  suit par les sujets du robot.
- **Disponibilité** : `$state` à `ready` ; `lost` (testament MQTT), `disconnected`, `init` ou un
  `$state` vidé : hors ligne.
- **Pas encore** : nettoyage par pièce ou par zone, aller à un point, carte, consommables,
  station (vidage, lavage), volume, verrouillage des touches.
- **Tests** : `src/tests.rs` sur `integrations/valetudo/fixtures/retained.json` (construite
  d'après la référence MQTT de Valetudo, **pas une capture**) : naissance avec `$nodes`, valeurs
  d'avant gardées, puissances ajoutées, états, défaut, disponibilité, valeurs farfelues,
  identifiants, plafond, ordres, décision de commande, mot de passe. **La boucle MQTT elle-même
  (`run`) n'est couverte par aucun test.**

## `zigbee` : Zigbee natif, clé EZSP (`crates/moli-zigbee`)

- **Couvre** (phases 1 à 3, essayées sur une clé ZBDongle-E et une ampoule Innr RB 287 C ;
  capteurs et prises sur simulateur à ce jour) : la clé coordinateur et son réseau (formé s'il
  n'existe pas, repris sinon, restauré depuis une sauvegarde importée), l'appairage ouvert depuis
  Moli, l'import et l'export d'une sauvegarde Zigbee2MQTT, et les appareils (voir **Appareils**).
  Pas encore : familles propriétaires (Tuya, Xiaomi, Lixee), actions des télécommandes, retrait
  d'un appareil depuis Moli (phase 4) : d'ici là, `z2m` reste le pilote d'une maison.
- **Appareils** (`src/fleet.rs`, `src/interview.rs`, `src/devices.rs`, `src/zcl.rs`) :
  - **Interview** à l'arrivée, une à la fois, 2 s après l'annonce : descripteur de nœud, endpoints,
    descripteurs simples (3 essais chacun : la 1re requête après un appairage se perd souvent),
    `Basic` attribut par attribut, capacités de couleur, type de zone et inscription IAS (les deux
    procédures de herdsman, puis vérification de `zoneState`), diviseurs de mesure. Un silence à
    n'importe quelle étape l'arrête, ce qu'elle a appris gardé dans le `store` : `ctx.warn` le dit,
    et la suivante repart de là, sans délai, au prochain message de l'appareil (1 min d'écart au
    moins) ou toutes les 10 min. Une réponse sans l'attribut est une réponse. Après 3 échecs, seuls
    les descripteurs et l'inscription IAS retiennent l'appareil : une lampe sans modèle vaut mieux
    que pas de lampe. Un appareil du
    `store` pas encore interrogé l'est au démarrage. Réussie, elle n'est refaite que si l'appareil
    rejoint « de rien » (`STANDARD_SECURITY_UNSECURED_JOIN`) : il a été réinitialisé et a tout
    oublié. Un appareil qui part sans avoir été interrogé est oublié.
  - **Points** : génériques par cluster, mêmes clés et mêmes unités que `moli-z2m`
    (`brightness` en %, `contact` vrai = fermé, `color` en `#rrggbb` avec `color.x`, `color.y`
    en lecture). Un 2e endpoint porte son numéro (`state_2`). `color_temp` vaut `Null` tant que
    la lampe est en couleur : elle continue d'en rapporter une, au bout de sa plage. Sa plage
    est bornée à 150-600 mired : une lampe peut déclarer bien plus qu'elle ne fait.
  - **Rapports** : bind vers l'endpoint 1 du coordinateur et configure reporting (valeurs de
    `reporting.ts` de herdsman-converters ; pour une prise, 5 W, 5 V, 50 mA et 0,1 kWh, ramenés aux
    diviseurs de l'appareil, comme `genericMeter`, et `power` lu sur Electrical s'il existe) ; un
    refus est une réponse, un silence se retente (1 h d'écart). Un rapport qui demande une réponse
    par défaut la reçoit, jamais un broadcast.
  - **Ordres** : remis à la clé dans l'ordre reçu par la boucle, puis suivis à part : un appareil
    muet ne retient ni la boucle ni les autres. Réponse par défaut en erreur = refus rapporté à
    l'auteur ; accusé radio sans réponse = pris ; rien à 300 ms de l'échéance du hub = échec dit à
    l'auteur. Un appareil dormant : « remis » dès que la clé l'a pris (il le recevra à son réveil,
    bien après les 5 s du hub), et un avis à la maison s'il ne l'a finalement pas. Valeur optimiste affichée dès que l'appareil l'a, confirmée par son
    rapport. Échec : ses valeurs sont relues.
  - **Disponibilité** (valeurs de Z2M) : tout message = en ligne ; à l'écoute et muet 10 min → une
    lecture (une par silence de 10 min, pas plus), sans réponse → hors ligne ; dormant muet 25 h →
    hors ligne (sa lecture manquée ne compte pas : il dort) ; parti du réseau → hors ligne, gardé
    dans le `store`. Silence noté toutes les heures et à l'arrêt : il continue à travers un
    redémarrage, sans compter le temps où Moli était arrêté. Lectures cadencées à 500 ms, toutes refaites au retour du réseau.
- **Protocole** : EZSP (UG100) dans des trames ASH (UG101), sur le port série de la clé (ou
  `tcp://hôte:port` pour un adaptateur réseau). Le pilote réinitialise la clé (RST), négocie
  EZSP **13 ou plus** (EmberZNet 7.4+), envoie la configuration d'un coordinateur
  (`setConfigurationValue`, liste et valeurs du pilote `ember` de zigbee-herdsman, provenance
  ligne par ligne dans `src/coordinator.rs` ; une valeur refusée par la clé est journalisée
  et la sienne gardée), l'endpoint 1 du coordinateur (`addEndpoint` : profil Home Automation,
  identifiant et clusters de `FIXED_ENDPOINTS` de herdsman ; refusé, le démarrage échoue),
  les politiques du centre de confiance (`setPolicy`, comme `initTrustCenter` de herdsman),
  puis `networkInit` :
  - réseau gardé par la clé → attente de `stackStatusHandler` « réseau levé » (10 s), puis
    `getNetworkParameters` + `getEui64` : le réseau n'est repris (et recopié dans le `store`,
    canal et `nwk_update_id` compris) que si la clé en est le coordinateur et que c'est le
    réseau du `store` (même PAN et PAN étendu), ou, `store` vide, si le coffre a déjà une
    `network_key` (première formation interrompue). Sinon le pilote attend en le disant
    (`pilotes.zigbee.pas_coordinateur`, `autre_reseau`, `reseau_inconnu`) **sans rien
    changer** : ni le réseau de la clé (jamais quitté ni effacé), ni le `store` ;
  - pas de réseau et `store` vide → **formation** (`src/network.rs`, séquence `formNetwork` de
    herdsman) : clé réseau et clé de lien du centre de confiance aléatoires (`ring`), rangées
    au coffre **avant** toute commande de sécurité (reprises si le coffre les a déjà, après un
    essai interrompu), `setInitialSecurityState`, masque de sécurité étendu, table des clés
    vidée, `formNetwork` (canal `channel` ou 15, PAN et PAN étendu aléatoires), attente du
    réseau levé, puis paramètres écrits dans le `store` ;
  - pas de réseau mais un réseau connu du `store` → **restauration** (`src/backup.rs`,
    `formNetwork` « depuis une sauvegarde » de herdsman) avec les clés du coffre, sur la clé
    d'origine seulement, depuis un compteur de trames frais seulement (+ 65 536), sinon le
    pilote attend en le disant ; jamais de formation par-dessus. Un relevé de plus de 24 h
    (ou sans date) n'est pas restauré non plus (`pilotes.zigbee.compteur_ancien`) : une clé
    restée sous tension, Moli arrêté, a pu dépasser la marge.
  - **compteur de trames** : dès que le réseau tourne (formé, restauré ou repris et reconnu),
    puis toutes les heures tant qu'il est levé, le pilote lit le compteur de trames NWK sortant
    de la clé (`getNetworkKeyInfo`, comme `backup()` de l'adaptateur ember de herdsman ; statut
    `SlStatus` sur 32 bits en EZSP 13 comme 14) et l'écrit dans le `store`
    (`frame_counter`, `frame_counter_fresh`, jamais à la baisse, daté en secondes unix dans
    `frame_counter_recorded_at`, comme l'import, daté de son heure). À l'arrêt propre de Moli,
    sur un réseau levé et vérifié, le pilote referme l'appairage s'il est ouvert et relève le
    compteur une dernière fois (3 s au plus : le superviseur lui laisse 5 s), pour qu'un
    export juste après parte de là. La lecture horaire laisse les
    rappels de la clé être lus ; une lecture ratée est journalisée et retentée l'heure
    suivante, sans effacer le relevé. Une restauration ou un export part de ce relevé
    + 65 536 (`FRAME_COUNTER_MARGIN` : la clé émet en continu, le relevé peut dater d'une heure).
    Un réimport d'une sauvegarde au compteur inférieur au relevé est refusé. Un réseau repris
    qui reste « down » au démarrage n'est pas vérifié : le relevé du `store` cesse d'être
    restaurable (valeur gardée, `frame_counter_fresh` à faux), sauf si la clé se lit comme un
    autre réseau (ce relevé n'est alors pas le sien) ; quand il se lève, il est vérifié comme
    au démarrage (même réseau, coordinateur ; sinon le pilote attend en le disant, rien n'est
    adopté), puis son compteur est relevé aussitôt et toutes les heures. Tant que cette
    vérification n'a pas pu lire la clé (nouvel essai à l'heure), l'appairage est refusé
    (`pilotes.zigbee.reseau_non_verifie`) et aucune arrivée n'est notée dans le `store`.
- **Configuration** :

```toml
[[driver]]
id = "zigbee"
kind = "zigbee"
[driver.options]
port = "/dev/ttyUSB0"   # ou "tcp://192.168.1.x:6638"
# baud = 115200         # défaut
# flow = "software"     # défaut (XON/XOFF, ZBDongle-E) ; "hardware" ou "none"
# channel = 15          # canal d'un nouveau réseau (11 à 26, sinon Moli refuse de démarrer) ; 15 par défaut
```

- **Secrets** : `network_key` et `tc_link_key` (32 chiffres hexadécimaux), écrites dans le
  coffre (jamais dans un fichier ni un journal, `Debug` masqué) par le pilote lui-même quand il
  forme le réseau, ou par `moli-os zigbee import` (Moli arrêté) depuis une sauvegarde
  Zigbee2MQTT ; il faut donc une clé maître. Sans coffre, aucun réseau n'est formé : le
  pilote attend (`pilotes.zigbee.coffre_indisponible`).
- **Fichier** : `<data_dir>/zigbee-<instance>.json` (le `store`) : version, paramètres du
  réseau (PAN, PAN étendu, canal, IEEE du coordinateur, `nwk_update_id`, compteur de trames
  et numéro de séquence de la clé, **sans clé**), appareils. Écrit dans `<fichier>.tmp` puis
  renommé. Aucun fichier de sauvegarde avec la clé n'est tenu à jour : la clé ne vit qu'au
  coffre.
- **Retour à Zigbee2MQTT** : `moli-os zigbee export <fichier> [--instance <id>] [--force]`
  (Moli arrêté) écrit une sauvegarde Open Coordinator Backup au format de l'adaptateur ember
  de herdsman (`toUnifiedBackup`) : réseau et appareils du `store`, `network_key` et
  `hashed_tclk` lus au coffre à ce moment, compteur = relevé + 65 536. Fichier privé (0600),
  écrit atomiquement, jamais par-dessus un fichier existant sans `--force` ; rien n'est écrit
  sans les deux clés au coffre ni sans compteur frais relevé depuis 24 h au plus
  (`pilotes.zigbee.export_compteur_ancien`). La clé n'est jamais affichée ; un
  avertissement (`pilotes.zigbee.export_avertissement`) rappelle de supprimer le fichier après
  usage. `moli-os zigbee import` relit ce fichier.
- **Points** : appareil `coordinator` : `firmware` (texte, `7.4.4.0`), `ezsp_version`
  (entier), `network` (`up`, `down`, `none`, suit `stackStatusHandler`), en lecture seule ;
  `permit_join` (booléen, **écrivable**) : vrai ouvre l'appairage 254 s comme le `permitJoin`
  de herdsman (clé transitoire « ZigBeeAlliance09 », politique d'arrivée, `permitJoining`
  sur la clé, puis `Mgmt_Permit_Joining_req` diffusé à `0xFFFC`), et retombe seul à faux au
  bout de 254 s ; faux le referme tout de suite ; refusé si le réseau n'est pas levé
  (`pilotes.zigbee.reseau_absent`) ou pas encore reconnu comme celui du `store`
  (`pilotes.zigbee.reseau_non_verifie`) ; sémantique `control` : un agent qui le demande attend
  l'accord d'un humain ; une ouverture qui échoue en route est refermée sur la clé (au mieux)
  avant que l'erreur soit rendue ; `joining` (texte) : l'IEEE du dernier appareil arrivé
  (`trustCenterJoinHandler` ou annonce ZDO), noté dans le `store` (`interviewed: false`) ;
  un appareil qui part reste dans le `store` (v1).
- **Pièges** : un firmware plus ancien qu'EZSP 13 met le pilote en `waiting` (message
  `pilotes.zigbee.firmware_ancien` avec la version trouvée) **sans relance en boucle** : seul
  un nouveau firmware y fait quelque chose. Une clé qui redémarre seule ou un lien perdu
  termine l'exécution (le superviseur relance, tout recommence au RST). Un ordre reçu avant
  que le coordinateur soit prêt est refusé (`pilotes.zigbee.pas_pret`). Les rappels de la clé
  sont lus en continu (au-delà de 256 en attente, le client les jetterait). Un réseau repris
  qui ne se lève pas en 10 s laisse le pilote prêt avec `network = down`, sans relance en
  boucle : le `stackStatusHandler` suivant remet le point à jour (un « réseau tombé » pendant
  l'attente est ignoré, comme herdsman). Une clé qui porte un autre réseau que celui du
  `store`, un réseau inconnu sans clé au coffre ou un réseau dont elle n'est pas le
  coordinateur n'est jamais adoptée : le `store` et le coffre restent ceux du même réseau. Le
  port série est pris en exclusivité (`flock`, comme Zigbee2MQTT, puis `TIOCEXCL`, rendu à la
  fermeture) : un port déjà tenu par un autre programme est refusé en le nommant
  (`pilotes.zigbee.port_occupe`), le superviseur réessaie.
- **Tests** : un NCP simulé (`src/sim.rs`) qui parle le vrai ASH ; le pilote complet tourne
  sur un vrai hub (`src/lib.rs`) : prêt avec son coordinateur, firmware trop ancien, ordres
  refusés avant d'être prêt, lien perdu, formation (clé au coffre avant la clé, canal 15,
  `store` sans clé), clé du coffre reprise, sans coffre pas de réseau, réseau connu jamais
  reformé, réseau repris, réseau repris qui reste tombé (horloge tokio en pause), réseau
  levé tard vérifié puis relevé, autre réseau, réseau inconnu sans clé ou clé non coordinateur jamais
  adoptés, formation interrompue reprise ; restauration d'un réseau importé (compteur inconnu,
  usé, épuisé, de plus de 24 h, autre clé, import interrompu : rien n'est touché), import
  (`moli-os zigbee import` : clés au coffre seulement, `--force`, sauvegarde plus ancienne
  refusée), export (format de herdsman, fichier privé, compteur trop ancien refusé),
  appairage (accord humain pour un agent, ouverture et fermeture, échec refermé, refusé sur
  un réseau pas encore vérifié), arrivées notées, relevé horaire du compteur, arrêt propre
  (appairage refermé, dernier relevé, jamais bloquant), port série exclusif (pty).
- **Onboarding** : `integrations/zigbee/onboarding.md` (chemin `/dev/serial/by-id/…`,
  `--device`, groupe du port, mise à jour du firmware).

## `hue` : Philips Hue (`crates/moli-hue`)

- **Couvre** : lumières, interrupteurs (boutons), détecteurs (mouvement, température, luminosité, contact), batteries, pièces et zones Hue.
- **Protocole** : HTTPS CLIP v2 local (443), certificat épinglé. Chargement complet `GET /clip/v2/resource`, puis flux d'événements SSE `/eventstream/clip/v2`. Commandes en `PUT /clip/v2/resource/light/<id>` (ou `grouped_light/<id>`).
- **Configuration** :

```toml
[[driver]]
id = "hue"
kind = "hue"
[driver.options]
host = "192.168.1.x"
# app_key_env = "MOLI_HUE_KEY"   # optionnel : clé fournie par l'environnement au lieu de l'appairage
# cert_sha256 = "…"              # optionnel : empreinte du pont si le coffre est indisponible
```

- **Secrets** (instance) : `app_key`, `client_key`, `cert_sha256` et `app_key_cert_sha256` (l'empreinte sous laquelle la clé a été donnée), écrits par le pilote lui-même lors de l'appairage. Il faut donc une clé maître. **La clé est liée à son certificat** : empreinte oubliée (après un « certificat changé »), la clé est oubliée aussi, avant tout contact, et l'appairage recommence ; une clé donnée sous une autre empreinte n'est jamais envoyée. Une clé enregistrée avant ce changement est adoptée si l'empreinte en place est celle enregistrée avec elle (pas de nouvel appui) ; sinon elle est oubliée. Tant qu'une clé `app_key_env` est présente, la clé du coffre n'est ni lue, ni liée, ni oubliée : le tri se fait au premier démarrage sans elle. Avec `app_key_env`, la clé ne peut pas être oubliée : renseigner `cert_sha256`.
- **Appairage** : statut `waiting` « Appuie sur le bouton du pont Hue » ; le pilote redemande toutes les 2 s (erreur Hue 101) jusqu'à l'appui. L'empreinte est stockée **avant** la clé, sur tous les chemins : sans empreinte connue (ni coffre, ni `cert_sha256`), poignée de main nue et `cert_sha256` stocké avant l'appairage comme avant l'usage d'une clé `app_key_env`. Clé révoquée (401/403) : la clé est oubliée et l'appairage recommence (sauf clé venue de `app_key_env` : `waiting`).
- **Points** : appareil Moli = `device` Hue, points issus de ses services. Lumière : `on`, `brightness` (%), `color_temp` (mired), `color` (« #rrggbb », envoyé au pont en CIE xy, `moli_core::color`) **écrivables** ; `color.x`, `color.y` en lecture (historique). En mode couleur le pont rend `mirek: null` : `color_temp` vaut alors `null`. `effect` (enum, écrivable) sur les ampoules qui ont des animations (gen 3 : `fire`, `candle`, `prism`, `sparkle`, `underwater`, `cosmos`…, `no_effect` pour arrêter). `button<N>` (enum des événements, en `pulse`, sens `press`), `battery`, `motion`, `temperature`, `illuminance` (lux, converti depuis `10000·log10(lux)+1`), `contact`. Un second service du même type est préfixé (`light2.on`). Disponibilité via `zigbee_connectivity`.
- **Pièces et zones** : publiées comme appareils avec `on` et `brightness`. **Pièces écrivables**, **zones en lecture seule** (une zone peut chevaucher une chambre protégée). Les `members` permettent à la garde de vérifier la pièce de chaque lampe.
- **Identité** : UUID du `device` Hue (ou de la pièce/zone). Le pont lui-même n'est pas publié.
- **Pièges** : un renommage ou un changement de pièce/zone déclenche un rechargement complet. Flux muet 10 min : réouverture et rechargement. Un message SSE (ou une ligne) qui dépasse 1 Mio sans fin : flux fermé, rouvert et rechargement complet. Les commandes tournent à côté du flux avec un budget de 4,5 s (sous les 5 s du hub). Le message « certificat changé » montre l'empreinte épinglée et celle présentée, et donne la commande `secrets forget <instance> cert_sha256` avec l'identifiant réel de l'instance (la clé part avec l'empreinte). Avec `app_key_env` configuré (même si la variable manque) ou une empreinte de la configuration, il ne conseille pas d'oublier l'empreinte : il dit de refaire la clé, ou de changer `cert_sha256` (les empreintes complètes sont dans le journal). `Bridge` n'affiche jamais la clé en `Debug`.
- **Tests** : `src/model.rs` sur `integrations/hue/fixtures/resources.json` (pont réel) : pièces commandables, zones jamais, boutons, capteurs, événements partiels, encodage ; `src/bridge.rs` : parseur SSE découpé en morceaux, plafond de 1 Mio (ligne sans fin, `data:` sans ligne vide).

## `melcloud` : climatiseurs Mitsubishi Electric (`crates/moli-melcloud`)

- **Couvre** : les unités air-air du MELCloud classique, en lecture et en commande. MELCloud Home est un autre service, non couvert.
- **Config** : `kind = "melcloud"`, `poll_seconds` en option (300 par défaut, de 60 à 3600). Secret `token` : la clé de contexte du compte, jamais le mot de passe.
- **Points** : `on`, `mode`, `target_temperature`, `fan_speed`, `vertical_vane`, `horizontal_vane` **écrivables** selon ce que l'unité annonce ; `temperature` en lecture. Un invité ou un réglage verrouillé reste en lecture.
- **Commandes** : `Device/Get`, puis `Device/SetAta` avec tout l'état et le drapeau du seul champ changé. L'unité applique l'ordre à son prochain contact ; la liste retarde, donc ce qui a été commandé fait foi 150 s. Budget de 4,5 s, sous les 5 s du hub. La consigne est arrondie au pas et refusée hors de la plage du mode en cours.
- **Identité** : `DeviceID` du service.
- **Pièges** : API web non officielle, dépendante d'Internet ; `Offline` varie d'une réponse à l'autre, d'où 3 réponses de suite avant de passer hors ligne. Une clé refusée (401, 403) met le pilote en attente d'un humain.
- **Tests** : `src/model.rs` sur `integrations/melcloud/fixtures/list_devices.json`, plus les emplacements (zones, étages), les doublons et les valeurs absurdes.

## `overkiz` : Somfy TaHoma en local (`crates/moli-overkiz`)

- **Couvre** : volets, stores, rideaux, écrans, pergolas et auvents compatibles avec
  l’API locale du mode développeur ; favoris « My » selon les commandes annoncées.
  Portails et fenêtres sont observés en lecture seule par défaut. Les scénarios
  enregistrés, programmations et autres fonctions cloud ne sont pas implémentés ici.
- **Configuration** :

```toml
[[driver]]
id = "somfy"
kind = "overkiz"
[driver.options]
host = "gateway-example.local"
read_only = true
# port = 8443
# poll_secs = 5
```

- **Secrets** : jeton du mode développeur dans `token`, empreinte dans `cert_sha256`,
  rangés sous l’identifiant d’instance. Le certificat est épinglé avant l’envoi du
  jeton ; le premier contact TOFU exige un réseau de confiance ou une empreinte
  vérifiée configurée à l’avance. Un jeton refusé ou un certificat changé place
  le pilote en `waiting`, appareils hors ligne.
- **Points et garde** : `percent_control` est le pourcentage ouvert (100 = ouvert),
  de sens `Position` pour les ouvrants ordinaires ; `control` propose seulement les
  commandes natives qualifiées, `favourite_position` reste une configuration.
  RTS ne reçoit jamais de position mesurée inventée. Toute écriture d’un portail
  ou d’une fenêtre exige l’autorisation explicite `writable_openers` par URL exacte
  et classe ; tous ses points inscriptibles gardent le sens `Control`, curseur
  compris. `read_only` refuse aussi les commandes admises sur des métadonnées anciennes.
- **Identité et disponibilité** : SHA-256 de l’URL native exacte, indépendante du
  nom. Une absence met immédiatement l’appareil hors ligne ; sa suppression exige
  trois lectures réussies consécutives sans lui. Un retour conserve ses étiquettes
  et remet le compteur à zéro ; une lecture échouée ne compte pas.
- **Commandes** : prélecture des capacités et de la disponibilité, budget commun
  de 4,5 s maximum, un seul `exec/apply` sans rejeu. Un refus isolé ne redémarre pas
  le pilote. L’accusé natif ne confirme pas le mouvement physique.
- **Tests et limites** : fixtures synthétiques, vrai Hub et serveur TLS simulé ;
  inventaire historique anonymisé rejoué hors réseau. Les commandes matérielles
  restent à qualifier pour cette implémentation.
  [Détails et convergence](../../integrations/overkiz/README.md),
  [couverture restante](../../integrations/overkiz/COVERAGE.md).

## `voltalis` : radiateurs Voltalis (`crates/moli-voltalis`)

- **Couvre** : les radiateurs d'un site Voltalis, en lecture et en commande.
- **Config** : `kind = "voltalis"`, `poll_seconds` en option (300 par défaut, de 60 à 3600). Secrets `username` et `password` : le service n'a pas de clé durable ; le jeton de session reste en mémoire.
- **Points** : `on`, `mode` (les modes que le radiateur annonce), `target_temperature` (s'il a le mode `temperature`), `automatic` (sur le programme du service) **écrivables** ; `fault` (tout diagnostic autre que `OK`) en lecture.
- **Commandes** : `GET manualsetting` pour trouver le réglage du radiateur, puis `PUT manualsetting/{id}`, jusqu'à nouvel ordre ; `automatic = true` ferme le réglage manuel. Un mode ou une consigne allume le radiateur ; éteindre garde le mode. Session finie : reconnexion et un second essai ; refus à la reconnexion : le pilote s'arrête. Budget de 4,5 s, sous les 5 s du hub.
- **Identité** : `id` de l'appareil dans le service.
- **Pièges** : API web non officielle, dépendante d'Internet. Un compte refusé arrête le pilote jusqu'à l'intervention d'un humain, pour ne pas bloquer le compte ; une session expirée est rouverte au relevé suivant.
- **Tests** : `src/model.rs` sur `integrations/voltalis/fixtures/`, plus les statuts inconnus et les valeurs absurdes.

## `dirigera` : hub IKEA Dirigera (`crates/moli-dirigera`)

- **Couvre** : lampes (marche, luminosité, température de couleur, couleur), prises (marche,
  puissance, courant, tension, énergie), capteurs (température, humidité, PM2,5, COV, CO₂,
  mouvement, éclairement, ouverture, fuite d'eau), boutons de raccourci (appuis), stores
  (position, ouvrir / stop / fermer, mouvement ; non vérifiés sur un vrai store) et batteries.
  Pas encore : purificateurs, enceintes, pièces et scènes IKEA.
- **Protocole** : API locale **non officielle**, HTTPS sur **8443**, certificat épinglé (un
  certificat d'usine P-384 valable jusqu'en 2071). Chargement complet `GET /v1/home`, puis
  WebSocket `wss://<hub>:8443/v1` (événements `deviceStateChanged`, `remotePressEvent`…), un
  événement `ping` toutes les 30 s (le hub répond `pong`). Commandes en
  `PATCH /v1/devices/<id>` avec `[{"attributes": {…}}]`.
- **Configuration** :

```toml
[[driver]]
id = "ikea"
kind = "dirigera"
[driver.options]
host = "192.168.1.x"
# cert_sha256 = "…"   # optionnel : empreinte du hub si le coffre est indisponible
```

- **Secrets** (instance) : `cert_sha256`, `token` (un JWT ES256 valable 10 ans) et
  `token_cert_sha256` (l'empreinte sous laquelle le jeton a été donné), écrits par le pilote
  lui-même lors de l'appairage. Il faut donc une clé maître. Plusieurs jetons cohabitent
  (celui de Moli et celui d'un autre client restent valables). **Le jeton est lié à son
  certificat** : sans empreinte connue (oubliée après un « certificat changé »), ou avec une
  autre dans les options, il est oublié **avant** tout contact et l'appairage recommence ;
  celui qui répond à la place du hub ne le reçoit jamais.
- **Appairage** (OAuth PKCE `S256`) : statut `waiting` « Appuie sur le bouton d'action sous le
  hub Dirigera », affiché **seulement** quand Moli tient un code. Le pilote demande un code
  (`/v1/oauth/authorize`, valable 60 s), puis le
  jeton toutes les 2 s (`/v1/oauth/token`) : `403 Button not pressed…` = pas encore,
  `403 Pairing request timed out` ou `401 Invalid authorization code` = code périmé, un autre
  est demandé. Le hub n'appaire qu'un client à la fois (`409 Already one ongoing pairing
  request`) : le statut dit alors de **ne pas** appuyer (l'appui pourrait profiter à l'autre
  client), et le pilote attend que l'autre demande expire ; tant que Moli attend l'appui, le
  hub refuse donc tout autre appairage. Une réponse lente ne fait pas perdre l'appui
  (nouvel essai ; 16 en 10 h d'attente sur un vrai hub). L'empreinte est
  stockée **avant** le premier code. Jeton refusé (401/403 sur `/v1/home`) : oublié, et
  l'appairage recommence. Certificat changé : statut `waiting` avec l'empreinte épinglée et
  celle présentée, et la commande pour oublier l'empreinte (le jeton part avec elle).
- **Points** : selon les attributs présents (deux appareils d'un même type peuvent différer).
  Lampe : `on`, `brightness` (1-100 %), `color_temp` (mired, converti depuis les kelvins ;
  bornes en mireds acceptées, KAJPLATS), `color` (« #rrggbb », envoyé en teinte et saturation)
  ; **écrivables** si l'attribut est dans `capabilities.canReceive`. En mode couleur,
  `color_temp` vaut `null` ; en mode blanc (`colorMode: temperature`), `color` vaut `null`. Prise : `on` ✎, `power`, `current`, `voltage`, `energy` (kWh).
  Capteurs : `temperature`, `humidity`, `pm25`, `voc_index`, `co2`, `motion` (`isDetected`),
  `illuminance` (lux, converti depuis la mesure Matter ou Zigbee `10000·log10(lux)+1` comme
  pour Hue ; 0, trop sombre pour mesurer, donne 0 lx ; 0xFFFF, aucune mesure, `null`),
  `contact` (vrai = fermé, comme Hue), `leak`. Bouton de raccourci : `button`
  (`single`, `double`, `long`, en `pulse`, sens `press`). Store : `position` ✎ (sens `position`, 0-100 %,
  100 = ouvert ; le hub compte à l'envers, 0 = en haut : lue dans `blindsCurrentLevel`,
  envoyée en `blindsTargetLevel`, inversée), `control` ✎ (`open` / `stop` / `close`, un ordre
  jamais relu, envoyé en `blindsState` `up` / `stopped` / `down`), `moving` (`UP` / `DOWN` /
  `STOP` depuis `blindsState`, `null` pour une valeur inconnue) ; reconnu comme volet par le
  tableau de bord et l'assistant. `battery` partout où il y a une pile.
  Disponibilité : `isReachable` (aussi dans chaque événement). **Migration** : au
  déploiement, l'historique `illuminance` des capteurs Dirigera passe de la mesure brute
  (jusqu'à 40001) aux lux (jusqu'à 10 000) ; les anciennes valeurs restent brutes dans les
  graphiques. Une automatisation écrite avec un seuil brut (`< 20000`, environ 100 lx) est à
  reprendre.
- **Identité** : `id` du Dirigera (un UUID suivi de `_1`, `_2`… : un produit Matter comme le
  MYGGSPRAY se présente en deux appareils). Nom natif = `customName` (sinon le modèle), pièce
  native = la pièce IKEA, sans l'espace insécable que le hub laisse parfois au bout. Le hub peut
  ne donner cette pièce qu'à un appareil d'un produit (un MYGGSPRAY ou un VALLHORN : la présence,
  pas la lumière) : un appareil en lecture seule sans pièce reprend celle de son `relationId`,
  sauf si le produit est réparti sur deux pièces. Un appareil qu'on peut commander ne reprend
  rien : une pièce dit aussi qui peut le commander. Comme toute pièce native, celle-ci s'efface à
  l'affichage devant une pièce choisie dans Moli, mais la garde et l'accès des invités comptent
  les deux. Le hub, les répéteurs et les télécommandes de lampes (qui pilotent leurs
  lampes elles-mêmes) ne publient que leur pile, ou rien.
- **Pièges** : un renommage, un changement de pièce, un ajout ou un retrait recharge tout. Le
  WebSocket coupé (redémarrage du hub) ou muet 95 s : rechargement complet puis reconnexion ;
  refermé en moins de 10 s : le superviseur reprend la main (attente croissante). Hub
  redémarré : appareils hors ligne le temps du démarrage, puis rechargés sans nouvel appairage. Les
  commandes tournent à côté des événements avec un budget de 4,5 s (le hub répond `202` en
  0,3 s environ) ; la confirmation revient par le WebSocket, valeurs intermédiaires comprises
  (une luminosité varie en fondu : 60 puis 30). **Un attribut par `PATCH`** : `isOn` et
  `lightLevel` ensemble, le hub répond `202` mais ignore la luminosité. Le hub arrondit teinte
  et saturation (pas de 1/254). `Hub` et `Grant` n'affichent jamais le jeton en `Debug`.
- **Tests** : `src/pkce.rs` (vecteur de l'annexe B de la RFC 7636, base64url de la RFC 4648,
  formulaire du jeton) ; `src/hub.rs` (réponses d'appairage vues sur un hub) ; `src/lib.rs`,
  avec le vrai coffre du runtime : un jeton sans son empreinte est oublié avant tout
  contact, et « Appuie sur le bouton » ne vient qu'après un code (jamais pendant un 409) ;
  `src/model.rs` sur `integrations/dirigera/fixtures/home.json` (un hub réel anonymisé : lampes
  TRADFRI et ORMANAS, détecteur MYGGSPRAY, le hub lui-même) et `events.json` (événements
  réels : marche/arrêt, fondu, couleur, blanc), plus chaque famille, bornes en mireds, contact
  inversé, couleur partielle, éclairement en lux (0, bornes 1 et 40001, un relevé réel, 0xFFFF), pièce partagée par un produit (ordre, deux pièces, lecture seule, déplacement), store (points et sens, position inversée dans les deux sens,
  ordres, mouvement, valeur inconnue), types inconnus ignorés, encodage des commandes.

## `enedis` : compteur Linky par la Conso API (`crates/moli-enedis`)

- **Couvre** : la consommation d'un compteur Linky, heure par heure, avec un jour de retard. Lecture seule.
- **Config** : `kind = "enedis"`, `prm` (les 14 chiffres du compteur). Secret `token` : le jeton de la Conso API.
- **Points** : `last_day` (date du dernier jour complet), `last_day_kwh`, `last_day_peak`, `hours` (les heures reçues, en JSON, pour un compteur `history = true` de `[energy]`).
- **Identité** : un appareil `linky` par instance.
- **Pièges** : service gratuit, non officiel, au quota partagé : une requête par jour à une heure propre au compteur, une seconde vers 14 h si la veille manque, aucune de plus au redémarrage (sauf au tout premier). Une mesure manquante écarte son heure et son jour. Les heures sont locales et nomment la fin de la mesure ; au passage à l'heure d'hiver, la même heure revient deux fois. Un jeton refusé arrête le pilote jusqu'à l'intervention d'un humain.
- **Sans courbe horaire** : quand Enedis répond 404 à la courbe de charge (« la sous-ressource demandée n'existe pas »), la même relève demande la consommation quotidienne (`consommation_quotidienne`) sur 31 jours, pour que les trous se comblent : `last_day` et `last_day_kwh` avancent, `last_day_peak` devient inconnu, et `hours` reçoit chaque jour **entier** (`day`, `to`, `kwh`) : l'enregistreur d'énergie le répartit sur ses heures (23, 24 ou 25) seulement s'il n'a encore aucune heure de ce jour, sans jamais compléter un jour que la courbe a donné en partie. La page Énergie a le bon total du jour, pas sa forme. `last_day` ne recule jamais. L'avertissement le dit, avec le motif d'Enedis. Vu en novembre 2026 sur un compteur dont la collecte horaire était pourtant active. Toute erreur reprend aussi le motif d'Enedis quand la réponse en donne un : une ligne courte, sans numéro de compteur.
- **Courbe trouée** : quand Enedis sert la courbe mais qu'il y manque des jours (de la date de début jusqu'à l'avant-veille ; la veille n'en est pas un, elle arrive souvent plus tard dans la journée), la même relève demande aussi la consommation quotidienne sur 31 jours. Ces jours arrivent entiers dans `hours`, `last_day` avance jusqu'au dernier jour reçu (sans pic s'il vient du total quotidien), et l'avertissement nomme les jours sans courbe. Si la consommation quotidienne échoue, la courbe reçue est gardée et l'avertissement le dit ; seul un jeton refusé arrête la relève. Vu en décembre 2026 : la courbe revenue après un mois de 404, mais avec des jours manquants puis plus rien après une date, alors que l'espace client montrait chaque jour.
- **Tests** : `src/model.rs` sur `integrations/enedis/fixtures/`, plus les changements d'heure, les mesures absurdes, le calendrier des requêtes, la réponse quotidienne et le motif d'un refus.

## `grdf` : compteur gaz Gazpar par l'espace client GRDF (`crates/moli-grdf`)

- **Couvre** : la consommation d'un compteur Gazpar, jour par jour (journée gazière de 6 h à 6 h), avec un jour de retard ou plus. Lecture seule.
- **Config** : `kind = "grdf"`, `pce` (les 14 chiffres du compteur). Secrets `email` et `password` : ceux de l'espace client `monespace.grdf.fr`.
- **Points** : `last_day` (date du dernier jour reçu), `last_day_kwh`, `last_day_m3`, `index` (m³), `factor` (kWh/m³), `hours` (les jours reçus, répartis également sur leurs heures, en JSON, pour un compteur `role = "gas"`, `history = true` de `[energy]`).
- **Identité** : un appareil `gazpar` par instance.
- **Pièges** : pas d'API publique : connexion Okta comme la page de l'espace client (`session.rs`), jamais hors de `grdf.fr`, cookies rangés par hôte. Deux connexions par jour au plus, à des heures propres au compteur, aucune de plus au redémarrage (sauf au tout premier, qui remonte un an). Un mot de passe refusé (401, 403) ou une étape de plus (code) arrête le pilote : insister verrouillerait le compte ; un 400 (connexion changée) n'est qu'un statut. La première année est envoyée une seconde fois 10 min après, de mémoire, pour ce que l'enregistreur d'énergie aurait manqué. Un compteur gaz en `history` n'a ni `kwh_per_unit` ni `price_point`. Une page HTML au lieu des données = session perdue.
- **Tests** : `src/model.rs` et `src/session.rs` sur `integrations/grdf/fixtures/` et un faux GRDF scripté : connexion complète, cookies, mot de passe refusé, étape de plus, redirection hors de GRDF, session perdue, répartition par heure, calendrier.

## `solcast` : prévision solaire des toitures (`crates/moli-solcast`)

- **Couvre** : la production attendue des toitures déclarées chez Solcast, par demi-heure (estimation, basse, haute), pour aujourd'hui et demain. Lecture seule.
- **Config** : `kind = "solcast"`, `sites` (1 à 4 identifiants de toiture, additionnés), `calls_per_day` (10), `timezone` (`Europe/Paris`). Secret `api_key`.
- **Points** : `power_now` (W), `today_kwh` / `today_low_kwh` / `today_high_kwh`, `remaining_kwh`, `tomorrow_kwh` / `_low_` / `_high_`, `next_hour_kwh`, `curve` (d'hier à demain, par demi-heure, en JSON compact), `calls_left`, `updated`. Sémantique `other` : des prévisions, jamais des compteurs.
- **Identité** : un appareil `prevision` par instance.
- **Pièges** : quota de 10 appels par jour et par compte (minuit UTC), chaque toiture coûtant un appel : mises à jour réparties sur les heures de lumière lues dans la prévision. Prévisions et compte d'appels gardés dans l'état privé (un redémarrage ne coûte rien). Chaque demi-heure garde la prévision qu'elle avait avant de passer : la courbe de toute la journée sans l'appel « estimated actuals ». 429 : plus d'appel avant le lendemain UTC.
- **Tests** : `src/tests.rs` sur `integrations/solcast/fixtures/` (reconstituées) : lecture, fusion, somme des toitures, totaux du jour et de demain, courbe dans un point texte, répartition des appels et quota.

## `tuya` : Tuya Wi-Fi en local (`crates/moli-tuya`)

- **Couvre** : interrupteurs, prises, volets et tout appareil Tuya Wi-Fi joignable directement. **Par le cloud** (`src/cloud.rs`, lecture seule), quand les clés du projet cloud du foyer sont là : les capteurs **sur pile** sans adresse (catégories `mcs` porte, `sj` fuite, `ywbj` fumée, `pir`, `wsdcg`, `rqbj`, `cobj`, `sos`), qui ne parlent jamais sur le réseau local, et les **sous-appareils derrière une passerelle** Tuya. Mêmes identifiants Moli qu'en local (historique, étiquettes, portes de l'Accueil inchangés). **En local, par la passerelle** : un sous-appareil qui a dans `tuya.json` son `node_id` et son `parent` (passerelle joignable avec sa clé) passe par la connexion de sa passerelle (`Child` dans `src/device.rs`) : trames d'état routées par leur `cid`, requête d'état par `cid` à chaque connexion, ordres avec `cid` (3.3 : `{t, cid, dps}` ; 3.4+ : `data: {cid, ctype: 0, dps}`) ; en 3.3, l'état d'un sous-appareil déchiffré avec la clé de la passerelle vaut preuve (la passerelle répond « data unvalid » pour elle-même) ; disponibilité = celle de la passerelle. Il prime alors sur le cloud. **Ampoules** (`src/light.rs`, catégories de lumière et de variateur `light::LAMPS` seulement : ailleurs, un `bright_value` garde son code et son sens pour la garde) : `bright_value(_v2)`, `temp_value(_v2)`, `colour_data_v2` deviennent `brightness` (%), `color_temp` (mired, 2700–6500 K supposés, répartis en mired), `color` (`#rrggbb`, HSV Tuya lu en hexadécimal `HHHHSSSSVVVV` ou en JSON, écrit en hexadécimal) ; un ordre de couleur passe `work_mode` à `colour`, un blanc à `white`, une luminosité en couleur règle la valeur de la couleur (état courant lu par `ctx.current`) ; en couleur, la luminosité lue est celle de la couleur. **Appuis** (interrupteurs à scènes `wxkg`, points `switch_mode…`) : un appui poussé par l'appareil (trame `STATUS`) est une occurrence (`Up::Pressed` → `pulse_state`), diffusée même quand elle répète le dernier appui ; ce qui répond à la requête d'état de la connexion n'est qu'un état, même en `STATUS` (une passerelle répond ainsi pour ses sous-appareils) : tout ce qui arrive pendant `REPLY` (5 s), puis le premier message de chaque `cid`, au plus `QUIET_CAP` (30 s) après la connexion (`Answers` dans `src/device.rs`) ; une reconnexion ne rejoue rien, et un interrupteur qui ne répond jamais redevient actif après le plafond. Le cloud ne rapporte jamais un appui (`readings`). Un `switch_mode…` en lecture seule a le sens `press` (#211). **Repli** (`Fallback` dans `src/lib.rs`) : avec les clés cloud, ces sous-appareils sont aussi suivis par le cloud, sur un canal à part, écouté seulement quand le lien local de la passerelle est coupé (jamais établi ou perdu) alors qu'elle parle encore au cloud ; une passerelle débranchée coupe aussi le cloud : états du cloud appliqués, disponibilité = la dernière vue par le cloud ; le lien rétabli, la passerelle reprend la main. Des clés données plus tard redémarrent le pilote pour eux aussi.
- **Cloud** : clés dans `/run/secrets/tuya-cloud` (Access ID puis Access Secret, une ligne chacun ; écrit par le lanceur du conteneur depuis un gestionnaire de secrets ; vide = pas de cloud), **ou** données par une personne dans Système → « Cloud Tuya » (code demandé, `PUT /api/integrations/tuya-cloud`), rangées chiffrées dans le coffre de Moli (`tuya/cloud_access_id`, `tuya/cloud_access_secret`), jamais renvoyées ; sans clés au démarrage, le pilote regarde toutes les 20 s et redémarre quand elles arrivent. Mise en place conseillée : un projet cloud Tuya, les appareils liés **un par un** en lecture (capteurs sur pile, sous-appareils des passerelles, passerelles), les prises restant locales (quota de messages) ; règle de messages de production : `devicePropertyMessage`, `deviceOnline`, `deviceOffline`, chiffrement AES-GCM. Région `cloud_region` (`eu` = Central Europe, défaut ; `eu-west`, `us`, `us-east`, `in`, `cn`). Quand le cloud a des appareils à suivre, une région inconnue est dite sur l'intégration (en attente, avec les régions connues) : les appareils locaux continuent, ceux que seul le cloud lit passent hors ligne, et une passerelle injoignable n'a plus de repli. Un cloud qui ne démarre pas (rien à suivre, région inconnue) ne fait jamais redémarrer le pilote : son canal ne se ferme que si sa tâche s'arrête. OpenAPI signée (HMAC-SHA256 : `client_id` + jeton + `t` + `nonce` + méthode, empreinte du corps, chemin) : jeton renouvelé 5 min avant ses 2 h, états `iot-03/devices/status` (20 par appel) et présence au démarrage puis **toutes les 30 min**. En direct : **service de messages** (Pulsar sur websocket `wss://mqe…:8285`, mot de passe `md5(id + md5(secret))[8..24]`, chaque message acquitté), contenu chiffré avec `secret[8..24]` (AES-128-ECB, ou AES-128-GCM quand la propriété `em` vaut `aes_gcm`), messages d'état (`devId` + `status`) et métier (`bizCode` `online` / `offline` / propriétés). Quota de l'essai gratuit : ~1 500 appels par mois sur 26 000. Commandes refusées (« lecture seule : vu par le cloud »).
- **Protocole** : 100 % local après import. TCP **6668** par appareil, connexion gardée ouverte. Versions **3.3** (trames `0x55AA`, CRC32, AES-128-ECB), **3.4** (HMAC-SHA256, clé de session négociée), **3.5** (trames `0x6699`, AES-128-GCM, même négociation). « 3.2 » est traité comme 3.3 ; **3.1 n'est pas géré**.
- **Configuration** :

```toml
[[driver]]
id = "tuya"
kind = "tuya"
[driver.options]
devices_file = "/data/tuya.json"   # défaut : data/tuya.json
# discovery = true                 # défaut : écoute des diffusions UDP
```

- **Secrets** : une clé locale par appareil, `key-<device_id>` (16 caractères), rangée par l'import.
- **Import sans Home Assistant** : `moli-os tuya import --cloud [--summary]` lit le cloud Tuya avec les clés du projet cloud que Moli garde pour le repli (`src/import.rs`, `cloud::import`) : la liste des appareils liés au projet, puis le modèle de chaque appareil (ses DP). Même fichier et même fusion que l'export par HA ci-dessous.
- **Import** (une fois, puis à chaque nouvel appareil) : `tools/home-assistant/tuya-export.py` tourne **dans le conteneur Home Assistant** et lit, via le compte Tuya déjà lié à HA, la liste des appareils, leurs DP et leurs clés locales.

```sh
docker exec -i homeassistant python3 - --summary < tuya-export.py      # contrôle, sans secret
docker exec -i homeassistant python3 - < tuya-export.py \
  | docker exec -i moli-os /moli-os tuya import                        # clés jamais affichées
```

  Le script ne rafraîchit jamais le jeton de HA (cela révoquerait celui de HA) et refuse de tourner s'il expire dans moins de 15 min. `moli-os tuya import [--instance tuya] [--devices-file …]` refuse un terminal, range les clés dans le coffre et écrit `tuya.json` **sans clé**. Les champs `ip`, `version` et `room` modifiés à la main sont conservés. Redémarrer ensuite.
- **`tuya.json`** : `id`, `name`, `category`, `product`, `ip`, `version` (`"3.3"`, `"3.4"`, `"3.5"`), `room`, `gateway`, `dps[]` (`id`, `code`, `type`, `writable`, `unit`, `scale`, `min`, `max`, `step`, `range`).
- **Points** : clé = code du DP (`switch_1`, `cur_power`). Booléen → binaire ; entier → numérique divisé par `10^scale` ; enum → enum ; texte → texte ; `Json`, `Raw`, `Bitmap` ignorés. Unités : `mA` affiché en A, `℃` en °C, `度` en kWh. Enum dont l'appareil parle ses propres mots (prise Woox R6128 : `relay_status` vaut `off` / `on` en local, `power_off` / `power_on` / `last` au cloud) : affiché avec le mot du cloud, et une fois ce dialecte vu, l'ordre part avec le mot de l'appareil (`on`, `off` ; `last` part tel quel, son mot local n'ayant jamais été vu), jusqu'à ce que l'appareil reparle les mots du cloud. Écrivable si `writable` **et** type booléen, entier ou enum (jamais le texte libre). À l'envoi, un entier est arrondi au pas de l'appareil (si `step` > 1).
- **Découverte** : écoute UDP **6666, 6667** (jusqu'à 3.3) et **7000** (3.4+), sockets partagées (`SO_REUSEPORT`) avec localtuya de HA. L'adresse retenue est celle d'où vient la diffusion, sauf si elle semble venir de la machine elle-même (`127.0.0.1` : Moli dans un conteneur sur Mac, Docker Desktop ou OrbStack) : c'est alors l'`ip` annoncée par l'appareil, crue seulement si c'est une adresse de réseau privé, sinon la diffusion est ignorée ; sans cette règle, chaque annonce remplaçait l'adresse trouvée par la recherche par clé et la prise restait hors ligne. `ip` et `version` servent au premier essai ; une connexion validée et saine reste intacte, un appareil hors ligne peut suivre une nouvelle annonce. La connexion doit prouver sa clé avant de devenir disponible ou de recevoir un ordre : état `dps` déchiffré en 3.3, négociation authentifiée en 3.4/3.5, avec un délai global de 5 s après la connexion TCP. Un simple heartbeat ou un retour d'erreur ne suffit jamais. Ni une diffusion ni une recherche par clé ne peuvent descendre sous la version 3.4/3.5 du fichier ou celle prouvée depuis le démarrage.
- **Recherche par clé** (`src/seek.rs`, `seek = true` par défaut) : si les diffusions ne sont pas entendues, Moli recherche les appareils locaux hors ligne dans le /24 des adresses connues, même si une ancienne `ip` figure dans le fichier. Après 12 s laissées aux premières connexions, puis 60 s après chaque recherche, les adresses sont vérifiées avec les clés connues : état chiffré en 3.3, preuve de négociation en 3.4/3.5. Seules les adresses des connexions actuellement validées sont exclues ; deux appareils hors ligne peuvent donc retrouver leurs IP après un échange de baux DHCP. Les échecs sont retentés à la recherche suivante. Les capteurs sur pile sans IP et les enfants des passerelles ne sont jamais recherchés. Une preuve retrouvée réveille immédiatement la reconnexion, même à adresse inchangée. Les adresses apprises restent en mémoire ; le fichier d'import est conservé.
- **Pièges** : heartbeat toutes les 10 s, connexion jugée morte après 35 s de silence, reconnexion avec attente jusqu'à 5 min. Une adresse retrouvée, même identique, remet l'attente à 2 s avant le nouvel essai : un refus transitoire après la découverte est ainsi retenté rapidement. Seule une minuterie écoulée augmente l'attente. Liens et recherches réservent chaque IP avant d'ouvrir TCP, y compris pendant l'authentification : une ancienne configuration ne doit pas évincer la connexion d'un autre appareil. La réservation est libérée à la fermeture, sur erreur, délai dépassé ou annulation ; les autres IP restent indépendantes. Les prises ne publient la puissance que sur demande : DP 18/19/20 redemandés toutes les 30 s. Un ordre de plus de 5 s n'est jamais envoyé (« un radiateur allumé des heures plus tard est pire qu'un refus ») ; un ordre non acquitté en 5 s est signalé. Appareil sans clé : ignoré avec un avertissement (relancer l'import).
- **Tests** : `src/protocol.rs` vérifié **octet par octet** contre pytuya (localtuya) pour les trois versions, négociation contre un appareil simulé, trames tronquées ou altérées ; `src/model.rs` (unités, échelle, écriture) ; `src/lib.rs` (fusion d'import sans clé dans le fichier ; pilote lancé avec des clés cloud et une région de test sur la machine même, rien ne part chez Tuya : maison lue par le seul cloud, maison sans appareil, région inconnue dite, appareils du cloud hors ligne et sans redémarrage en boucle) ; appareils TCP simulés dans `src/device.rs` et `src/seek.rs` (heartbeat ou mauvaise clé refusés, délai de négociation borné, commande après preuve, file de reconnexion rejetée, échange DHCP, nouvel essai après échec, plancher protocole, connexions saines épargnées).

## `reolink` : caméras Reolink (`crates/moli-reolink`)

- **Couvre** : caméras et sonnette derrière un Home Hub (ou une caméra / un NVR seul). **Lecture seule** + images. Un canal hors ligne est gardé s'il a un nom **ou** l'identifiant d'une caméra (une caméra sur pile endormie) ; seul un emplacement vide est ignoré. Au premier inventaire, chaque canal est décrit dans le journal (`reolink channel` : en ligne, endormi, nommé, caméra), pour expliquer une caméra absente.
- **Protocole** : API HTTPS locale (443 par défaut), `POST /api.cgi?cmd=…` en lots JSON. Événements interrogés **chaque seconde** sur une connexion gardée ; liste des canaux rafraîchie toutes les 5 min.
- **Configuration** :

```toml
[[driver]]
id = "reolink"
kind = "reolink"
[driver.options]
host = "192.168.1.x"
# port = 443
```

- **Secrets** : `username`, `password` posés par l'humain (`moli-os secrets set reolink username`, puis `password`), et `cert` (empreinte) écrit par le pilote.
- **Points** (binaires, par canal, selon ce que le canal annonce) : `motion`, `person`, `vehicle`, `animal`, `package`, `doorbell`. Images JPEG via `cmd=Snap`.
- **Identité** : UID de la caméra (stable même si elle change de canal) ; à défaut `ch<N>` (numéro de canal, moins stable).
- **Pièges** : le certificat est épinglé par une poignée de main nue **avant** tout envoi d'identifiants ; c'est un **X.509 v1**, vérifié à la main par `moli-net`. Une seule session (jeton) est gardée même à travers les redémarrages du pilote : les stations limitent les sessions simultanées. Codes `-6`/`-7` : nouvelle connexion. Le jeton voyage dans l'URL : aucune erreur ne cite l'URL. Une caméra sur batterie peut mettre ~10 s à se réveiller (14 s accordées à l'image). Station injoignable : toutes les détections passent à `null` (jamais de « personne vue » périmée).
- **Tests** : `src/lib.rs` (événements lus aux deux niveaux `md`/`visitor` et `ai`, erreurs par commande, jeton masqué au débogage) ; `crates/moli-net/src/legacy.rs` sur le certificat public réel du Home Hub (`integrations/reolink/fixtures/home-hub-cert.b64`).

## `sonos` : enceintes Sonos (`crates/moli-sonos`)

- **Home cinéma** : une barre qui expose le service UPnP `HTControl` garde sa carte unique,
  avec ses satellites associés. Les réglages disponibles sont sondés sans écriture en arrière-plan :
  `surround_enabled`, `surround_tv` et `surround_music` (-15 à +15),
  `surround_music_mode` (`ambient` / `full`), `night_mode`, `speech_enhancement`,
  `bass` et `treble` (-10 à +10), `loudness`. Les commandes passent par la garde et le journal.
  `audio_format`, `surround_left`, `surround_right`, `trueplay_available` et `trueplay_enabled`
  sont en lecture seule. Les satellites indiquent une **association**, pas une preuve de
  présence réseau. Un échec de lecture donne une valeur inconnue, jamais un faux arrêt.
  Ces réglages sont relus toutes les 15 s, indépendamment de la lecture courante et des commandes ;
  une lecture commencée avant une écriture ne peut pas écraser celle-ci.
  Une lecture initiale échouée est retentée aux cycles suivants ; le lecteur reste disponible
  pendant cette découverte. Une valeur inconnue apparaît explicitement dans les commandes.
  La carte distingue télévision, musique et égaliseur. `full` ne concerne ni la télévision
  ni la musique Dolby Atmos ; aucun réglage ne prétend recopier les dialogues TV à l'arrière.
  Le calibrage Trueplay reste dans l'application Sonos. `night_mode` réduit la dynamique du son,
  alors que `quiet` coupe uniquement les annonces de Moli.

- **Couvre** : un lecteur Sonos par instance.
- **Protocole** : UPnP/SOAP en HTTP local, port **1400** (`AVTransport`, `RenderingControl`). Description lue sur `/xml/device_description.xml`. Interrogation toutes les 2 s (4 appels SOAP).
- **Configuration** : `host` seul (pas de découverte SSDP).

```toml
[[driver]]
id = "sonos"
kind = "sonos"
[driver.options]
host = "192.168.1.x"
```

- **Secrets** : aucun.
- **Points** : `playing` (lecture/pause), `volume` (0-100 %), `mute` **écrivables** ; `state`, `title`, `artist` en lecture (métadonnées DIDL échappées).
- **Identité** : UDN UPnP. Nom et pièce natifs = `roomName` Sonos.
- **Annonces vocales** (`[driver.options.announce]` : `media_base`, `tts`, `voice`, `volume`,
  `quiet_hours`, `quiet_when`) :
  un point `announce` (texte, écriture seule), et `announce_volume` (0-100 %, **écrivable**) :
  le niveau auquel une annonce est dite. Il part du `volume` de la configuration, puis garde la
  dernière valeur écrite, redémarrage compris ; l'écrire passe par la garde comme le reste. Le
  tableau de bord en fait le curseur « Pendant une annonce » de la carte de l'enceinte, montré
  seulement si le point est inscriptible. Une annonce est une commande comme une autre
  (garde et journal ; un agent ne parle pas la nuit sans accord). Le texte (500 caractères au
  plus) est dit par **Piper en local** (protocole Wyoming, `moli-net::wyoming`), le son est
  publié 5 minutes sous un nom imprévisible (`GET /api/media/<128 bits>.wav`), puis joué en
  **clip audio** par l'API locale du Sonos (WebSocket TLS sur 1443, `moli-net::ws`) : la
  musique baisse, l'annonce passe, la musique revient d'elle-même, comme le script HA
  `announce_sonos`. Le certificat du Sonos est épinglé au premier contact (secret
  `sonos/ws_cert`). Une annonce à la fois, dans l'ordre ; la commande répond tout de suite,
  un échec est journalisé dans les logs. `speaking` (texte, lecture) tient les mots de
  l'annonce pendant que l'enceinte les dit (dès que le clip est `ACTIVE`), vide une fois dits :
  un [satellite vocal](satellite-vocal.md) qui répond par l'enceinte (`speaker`) attend la fin
  avant de se remettre à écouter.
  **Heures calmes** (`quiet_hours = true`) : pendant les `[guard.quiet_hours]` de la maison (et
  de la pièce de l'enceinte quand elles en visent), rien n'est dit, quelle que soit l'origine :
  un automatisme aussi, que la garde laisse pourtant passer. Comme avec `quiet`, l'annonce est
  écartée (journalisée), pas gardée pour le matin.
  **Silence piloté par un point** (`quiet_when = "<instance>:<appareil>/<clé>"`) : tant que ce
  point de la maison vaut `true` (une aide « Ne pas déranger » qu'un automatisme allume selon
  l'heure et le genre du jour, par exemple), rien n'est dit non plus, quelle que soit
  l'origine. Un point faux, inconnu ou pas encore là ne fait pas taire. Un point mal écrit est
  refusé avec les options (`moli-os check-config`) ; un point bien écrit mais que la maison n'a
  toujours pas 2 minutes après le démarrage est dit une fois dans le journal (il ne fait taire
  rien).
  Tout ce qui n'est pas propre au Sonos (le texte vérifié, la file de 3 au plus, l'abandon
  après 30 s d'attente, `quiet`, les heures calmes, `announce_volume`, `speaking`, la synthèse et la publication du son) est
  dans `crates/moli-announce` (avec `quiet_when`), pour toute enceinte qui parle ; le Sonos n'y ajoute que le clip
  (`moli_announce::Speaker`), comme [`airplay`](#airplay--annonces-sur-un-récepteur-airplay-1-cratesmoli-airplay) le RAOP
  et [`cast`](#cast--annonces-sur-une-enceinte-google-cast-cratesmoli-cast) Google Cast.
- **Pièges** : description injoignable au démarrage = échec du pilote, relancé par le superviseur. Pas de gestion des groupes Sonos.
- **Tests** : lecture du SOAP et du DIDL doublement échappé.

## `airplay` : annonces sur un récepteur AirPlay 1 (`crates/moli-airplay`)

- **Couvre** : un récepteur AirPlay 1 par instance, pour des **annonces** seulement (pas de
  musique). Seulement un récepteur sans chiffrement, sans mot de passe ni appairage, lu dans son
  TXT `_raop._tcp` (`moli_net::raop::plain`, la règle de pyatv) : `et` et `cn` contiennent 0,
  pas de bit 38 ni 48 dans `ft` (AirPlay 2), ni `pw=true` ni `0x8`, `0x80` ou `0x200` dans
  `sf` (mot de passe, appairage). Ni AirPlay 2 (HomePod, Apple TV récente, Mac : eux aussi ont
  0 dans `et` et `cn`), ni AirPort Express.
  IPv4 seulement.
- **Protocole** : RAOP, dans `moli-net::raop`. RTSP sur **5000** (`ANNOUNCE` L16/44100/2,
  `SETUP`, `RECORD`, `SET_PARAMETER`/`GET_PARAMETER volume`, `TEARDOWN`), puis du PCM 16 bits
  stéréo **petit-boutiste** en RTP par paquets de 352 trames ; un **SYNC** chaque seconde sur
  le port de contrôle du récepteur, qui avance jusqu'à la fin ; une avance sur sa latence
  (2 s), bornée à 4× le temps réel ; les paquets réclamés (type 85) renvoyés ; ses questions
  d'horloge répondues. Le son de Piper est rééchantillonné à 44,1 kHz (`moli-audio`).
- **Configuration** : `host`, et `port` (5000 ; le recopier de l'enregistrement SRV
  `_raop._tcp` quand il diffère), `tts` (`127.0.0.1:10200`), `voice`, `volume` (le niveau de
  départ des annonces, 40), `quiet_hours` (`false` ; `true` : rien n'est dit pendant les
  heures calmes de la maison), `quiet_when` (un point de la maison : rien n'est dit tant qu'il
  vaut `true`).

```toml
[[driver]]
id = "salon"
kind = "airplay"
[driver.options]
host = "192.168.1.x"
```

- **Secrets** : aucun.
- **Points** : ceux de `moli-announce`, comme pour le Sonos (`announce`, `announce_volume`,
  `quiet`, `quiet_until`, `speaking` dès que le son part), et `volume` (0-100 %, **écrivable**) : le niveau du récepteur,
  relu dans la session de chaque annonce et remis après elle, même quand le son a échoué. 0 %
  est muet (-144 dB). Un volume relu qui n'est pas un nombre fini (`nan`, `inf`) est ignoré ;
  les autres sont bornés entre -144 et 0 dB. Un récepteur qui refuse le volume de l'annonce la
  dit quand même, à son propre volume, avec un avertissement : rien n'est remis après. Des volumes écrits en rafale : seul le dernier en attente part.
- **Pièges** : ⚠️ **toute session RTSP coupe ce que le récepteur joue**, même lire le volume :
  `volume` est lu au démarrage et dans la session de chaque annonce, puis suivi d'après ce que
  Moli écrit. Un réglage fait ailleurs (téléphone, télécommande) n'est vu qu'à l'annonce
  suivante, et le libellé du point le dit. Au démarrage, le pilote demande au récepteur son TXT
  (une question DNS-SD envoyée à son port 5353, pas à tout le réseau), celui de l'instance dont
  le SRV donne `port` (un hôte peut en annoncer deux) : un récepteur qui ne
  passe pas le critère, ou qui **refuse** la session, arrête le pilote avec une phrase qui dit
  quoi faire. Un volume que le récepteur ne veut pas donner n'est pas un refus. La présence est
  testée par une simple connexion TCP, qui ne coupe rien. Le récepteur ne dit **rien** quand il
  jette ce qu'il reçoit (SYNC absent, retard, mauvais boutisme) : seule l'oreille prouve.
- **Identité** : l'adresse `host`.
- **Tests** : une session entière contre un faux récepteur (étapes RTSP, paquets, SYNC,
  renvoi), le critère sur les TXT mesurés (Delta Player, HomePod, Apple TV, Mac), la lecture
  d'une réponse DNS (coupée ou bouclée : rien ; deux instances : celle du port configuré ; le
  TXT et le SRV en deux réponses), l'ordre des volumes d'une annonce, un volume refusé qui ne
  coupe pas l'annonce, un volume relu `nan` ou hors bornes, les
  réponses appariées par `CSeq`, le refus distingué de l'absence, le son tiré d'un WAV ; dans
  un vrai `Hub`, le volume lu au démarrage puis écrit, une rafale de volumes, et le refus au
  démarrage, par le TXT ou par la session.

## `cast` : annonces sur une enceinte Google Cast (`crates/moli-cast`)

- **Couvre** : une enceinte Google Cast par instance (Google Home, Nest Mini, Nest Audio), pour
  des **annonces** seulement (pas de musique, pas de groupe d'enceintes).
- **Protocole** : Google Cast v2, dans `moli-net::cast` (le même cadre que `androidtv`) : TLS
  sur **8009**, des trames de 4 octets de longueur puis une enveloppe protobuf autour de JSON.
  ⚠️ L'enceinte **régénère son certificat TLS** (au plus tard chaque jour, à chaque
  redémarrage) : l'épingler casse les annonces le lendemain. Ce qui est épinglé au premier
  contact, c'est son **identité** (secret `cast_identity`) : le certificat qu'elle présente par
  DeviceAuth (`urn:x-cast:com.google.cast.tp.deviceauth`). À chaque connexion, Moli lui envoie
  un nonce de 32 octets ; elle signe (RSA PKCS#1, SHA-256) ce nonce suivi du certificat TLS de
  la connexion avec la clé de cette identité. Un autre nonce, un autre algorithme, une autre
  identité ou un autre certificat TLS : refusé. L'identité épinglée n'est **jamais remplacée en
  silence** : une autre est refusée, même au premier contact (le démarrage et une annonce qui
  épinglent en même temps gardent la première). **Sans coffre** (pas de clé maître), le pilote
  attend (« impossible d'épingler l'identité ») au lieu de la réapprendre à chaque démarrage,
  comme Hue et Dirigera. Le mécanisme vient du travail de supermomo31
  sur Cast (#129). Au démarrage, le journal dit l'identité et les validités des deux
  certificats (`cast speaker authenticated`). Une annonce, comme
  `tts.speak` de Home Assistant : le volume de l'enceinte est lu (`GET_STATUS`), celui de
  l'annonce réglé (`SET_VOLUME`), le *Default Media Receiver* de Google lancé (`LAUNCH`
  `CC1AD845`), le son chargé (`LOAD`, `audio/wav`) depuis l'adresse où Moli le publie, suivi
  jusqu'à `IDLE` / `FINISHED`, puis l'appli arrêtée (`STOP`) et le volume d'avant remis,
  même quand le son a échoué. Une enceinte qui ne dit pas son volume garde le sien : l'annonce
  est dite à ce volume plutôt qu'à un niveau que Moli ne saurait pas remettre. Le son est dit par **Piper en local** (Wyoming), publié 5 minutes
  sous un nom imprévisible (`GET /api/media/<128 bits>.wav`) : l'enceinte doit pouvoir joindre
  Moli à `media_base`.
- **Configuration** : `host`, `media_base` (Moli tel que l'enceinte le joint), et `port`
  (8009), `tts` (`127.0.0.1:10200`), `voice`, `volume` (le niveau de départ des annonces, 50),
  `quiet_hours` (`false` ; `true` : rien n'est dit pendant les heures calmes de la maison),
  `quiet_when` (un point de la maison : rien n'est dit tant qu'il vaut `true`).

```toml
[[driver]]
id = "home_mini"
kind = "cast"
[driver.options]
host = "192.168.1.x"
media_base = "http://192.168.1.y:8790"
quiet_hours = true
quiet_when = "maison:ne_pas_deranger/on"   # facultatif
```

- **Secrets** : aucun à fournir ; `cast_identity`, l'empreinte du certificat d'identité, est
  gardée au premier contact.
- **Points** : ceux de `moli-announce`, comme pour le Sonos et l'AirPlay (`announce`,
  `announce_volume`, `quiet`, `quiet_until`, `speaking` dès que l'enceinte passe à `PLAYING`).
- **Pièges** : ⚠️ **ce que l'enceinte jouait s'arrête** (radio, musique castée depuis un
  téléphone) : le *Default Media Receiver* prend sa place, comme avec Home Assistant. La
  présence est testée par une simple connexion TCP, qui ne coupe rien. Une annonce qui n'est
  pas finie dans sa durée plus 30 s est abandonnée.
- **Identité** : l'adresse `host`.
- **Tests** : DeviceAuth sur des signatures réelles (l'identité qui couvre le certificat TLS
  qu'elle a signé, pas un autre ; une autre identité, un nonce rejoué, un algorithme dégradé ou
  une réponse refusée : refusés), une annonce entière contre une fausse enceinte (l'ordre des messages, le volume
  de l'annonce puis celui d'avant, l'adresse et le type du son, la session arrêtée), un son
  refusé ou coupé (`LOAD_FAILED`, `ERROR`, `INTERRUPTED`) qui remet quand même l'enceinte, une
  enceinte muette abandonnée à temps, la durée lue dans l'en-tête du WAV.

## `philips` : télé Philips Android (`crates/moli-philips`)

- **Couvre** : alimentation, volume, sourdine, Ambilight, application en cours, touches de télécommande (appuyées ou **maintenues**) ; côté Android : **ouvrir une appli** et **ce qui se joue** (titre, image, lecture/pause ; avec ADB, quelle que soit l'appli).
- **Protocole** : API JointSpace en HTTPS local, port **1926**, authentification **digest** MD5 avec les identifiants d'appairage, certificat épinglé. Interrogation toutes les 5 s. Wake-on-LAN (UDP broadcast, port 9) pour allumer.
- **Configuration** :

```toml
[[driver]]
id = "tele"
kind = "philips"
[driver.options]
host = "192.168.1.x"
mac = "aa:bb:cc:dd:ee:ff"   # pour le Wake-on-LAN
# api_version = 6           # défaut
# adb = true                # ce que joue toute appli (débogage réseau de la télé allumé)
# overlay = true            # notifications par-dessus l'image (appli TvOverlay sur la télé)
# hidden_apps = ["org.example.unused", "Old App"]  # absentes de `apps`, ouvrables par paquet
```

- **Côté Android** (le cœur `moli_androidtv::tv`, réutilisable pour toute Google TV ; `src/android.rs` du pilote n'y ajoute que les touches JointSpace, appuyées ou maintenues) : Android TV Remote v2 (TLS **6466**, certificat client, messages protobuf préfixés d'un varint ; la télé parle d'abord, ping toutes les 5 s, connexion morte après 16 s de silence) et Google Cast (TLS **8009**, enveloppe protobuf autour de JSON : état du récepteur puis canal média de l'appli). Deux connexions tenues par ce cœur, que le pilote fait tourner à côté de JointSpace, reprises de 5 s à 60 s (veille profonde = ports fermés). Un ordre donné pendant une coupure est refusé, jamais rejoué.
- **ADB** (`adb = true`, `moli_androidtv::adb`) : sur une Google TV, Cast ne dit rien de ce qu'une appli ouverte sur la télé joue (vu sur une Philips le 3 nov. : 10 jours de Netflix, YouTube, Disney+ sans un titre). Les sessions média d'Android le disent toutes : `dumpsys media_session` toutes les 3 s, par ADB sur TCP **5555** (« débogage réseau » dans les options pour les développeurs de la télé). Client ADB natif (en-têtes de 24 octets, `CNXN`/`AUTH`/`OPEN`/`WRTE`/`CLSE`) ; la clé RSA 2048 de Moli est créée au premier démarrage (secret `adb_key`), le jeton de la télé signé en PKCS #1 v1.5 comme le fait `adb`. Clé inconnue : envoyée au format Android, la télé demande sur son écran (avertissement sur le pilote : cocher « Toujours autoriser ») ; sans réponse, pas de nouvelle question avant 10 min. Titre, sous-titre (chaîne, série), état, position ramenée à l'heure de la télé (`/proc/uptime`) ; ni durée ni image (`dumpsys` ne les donne pas) : celles de Cast quand Cast voit le même titre. Une position n'est republiée que si elle saute (> 3 s d'écart avec la prévue : le tableau de bord la fait avancer seul). ADB sans TLS seulement (le débogage sans fil d'Android 11, appairé par code, n'est pas pris).
- **Incrustations** (`overlay = true`, `moli_androidtv::overlay`) : l'appli **TvOverlay** (Play Store, gratuite) dessine des notifications par-dessus ce qui passe, dans un coin, quelques secondes : titre, message, image, ou **vidéo en direct** (RTSP, HLS). API REST en HTTP sur le port **5001**. Point `notify` en écriture : un texte (le message), ou un objet JSON de ses champs (`title`, `message`, `image`, `video`, `corner` = `bottom_end`…, `duration` en s, `smallIcon` = `mdi:…`) ; un champ inconnu est refusé tout de suite. Télé éteinte : refusé sans attendre. Envoi hors de la boucle du pilote. Installation : depuis le Play Store, puis par ADB `appops set com.tabdeveloper.tvoverlay SYSTEM_ALERT_WINDOW allow` (aucun menu de la télé ne le permet) et `dumpsys deviceidle whitelist +com.tabdeveloper.tvoverlay` ; son horloge à l'écran se cache par `POST /set/overlay {"clockOverlayVisibility": 0}`. Exemple vérifié le 3 nov. : la sonnette en direct, flux du go2rtc de Frigate en vidéo seule (`#media=video`, sinon son par-dessus le programme), `{"title": "Sonnette", "video": "rtsp://<nvr>:8554/sonnette", "corner": "bottom_end", "duration": 30}`.
- **Secrets** : `username`, `password` (identifiants d'appairage JointSpace, posés par l'humain), `cert` écrit par le pilote ; `atv_cert` / `atv_key` (PEM, l'appairage Android TV Remote **repris de HA**, `.storage/androidtv_remote_*.pem`, par tube) ; `atv_pin`, `cast_pin`, `adb_key` écrits par le pilote. Le pilote ne fait **pas** l'appairage lui-même (provenance des identifiants : à vérifier, probablement repris de HA).
- **Points** : `power`, `volume` (0 à max lu sur la télé, 60 par défaut), `mute`, `ambilight` **écrivables** ; `app` : l'appli au premier plan (paquet Android, dit par Android TV Remote : JointSpace ne la connaît pas sur une Google TV), **écrire** un paquet, un lien ou le nom d'une appli connue (Netflix, YouTube, Disney+, Prime Video, Jellyfin, Moonlight) l'ouvre : son lien web d'abord (une Google TV peut refuser `market://launch?id=…`, vu sur une Philips le 9 oct.), puis celui du Store (`moli_androidtv::remote::app_links`). Avec `adb = true`, `apps` donne en lecture les applis activées (« nom=paquet » par ligne, applis système connues comprises) et ouvrir un paquet passe par ADB (`cmd package resolve-activity` puis `am start -n`, avec `am start` en repli), ce qui évite les liens Store refusés par certaines télés ; `hidden_apps` retire du point les paquets ou noms qu'on n'utilise pas. L'ordre attend la réponse de la télé : l'appli à l'écran ou 1 s sans refus = ouverte ; tous les liens refusés = erreur « la télé a refusé d'ouvrir … », dite à qui a demandé ; `media_app`, `media_state` (`playing`, `paused`, `buffering`, `idle`), `media_title`, `media_subtitle`, `media_image` (URL), `media_duration`, `media_position` (s) en lecture (ADB d'abord quand il voit un titre, sinon Cast ; `media_app` vide pour ADB : le point `app` dit l'appli) ; `media_control` (`play`, `pause`, `stop`) en écriture seule : par Cast s'il voit ce qui joue, sinon touche média par la télécommande Android ; `key` en **écriture seule** (enum de 24 touches : curseurs, `Confirm`, `Back`, `Home`, lecture, volume, chaînes, `Source`, `WatchTV`…) ; `hold` en **écriture seule** : une flèche, `FastForward` ou `Rewind` **maintenue** (`RemoteDirection` `START_LONG` d'Android TV Remote) jusqu'à `release` (`END_LONG`), comme sur la vraie télécommande : dans YouTube, droite maintenue fait défiler la vidéo avec l'aperçu (vu le 3 nov. : 0:22 → 0:52 en 4 s). Une autre touche maintenue lâche la première ; lâchée d'office au bout de 20 s (téléphone parti) ou si la télécommande se coupe. La télécommande du tableau de bord maintient une flèche gardée 450 ms (bouton, ou glissé sur le pavé tactile sans lever le doigt).
- **Ambilight** : `ambilight` (allumé / éteint), `ambilight_mode` (énumération, les mots de Moli pour `styleName` / `menuSetting` de `ambilight/currentconfiguration` : `standard`, `natural`, `vivid`, `game`, `comfort`, `relax` suivent l'image ; `hot_lava`, `deep_water`, `fresh_nature`, `warm_white` (ISF) sont les ambiances fixes de la télé ; `music` et `party` suivent le son) et `ambilight_color` (« #rrggbb » : une seule couleur tout autour, `FOLLOW_COLOR` / `MANUAL_HUE`, teinte, saturation et luminosité de 0 à 255). Écrire un mode ou une couleur allume l'Ambilight s'il est éteint. Lus à chaque tour : un réglage que Moli ne sait pas nommer laisse `ambilight_mode` vide ; la configuration brute est écrite une fois au journal du pilote (`ambilight`) à chaque changement, pour ajouter un mot. Une scène les règle par ses `orders`.
- **Pièges** : la télé route sur l'en-tête `Host` **complet** : sans le port, elle répond 404 (d'où le `Host` avec port de `PinnedHttps`). Allumage : WoL puis 5 essais espacés de 2 s (l'API se réveille après). Extinction : `powerstate = Standby`, sinon touche `Standby` **seulement si** la télé est allumée (la touche bascule). Un appui de touche n'est jamais rejoué. En veille profonde l'API dort : appareil hors ligne et `power = false`.
- **Identité** : ⚠️ l'id natif est **l'adresse `host`** (`ctx.device_id(&config.host)`), pas un identifiant de l'appareil : un changement d'IP créerait un nouvel appareil.
- **Tests** : digest vérifié sur l'exemple de la RFC 2617.

## `androidtv` : box ou télé Android (`crates/moli-androidtv`)

- **Couvre** : une box ou une télé Android TV quelconque, sans API de constructeur : l'appli au premier plan, **ouvrir une appli**, les touches de la télécommande (appuyées ou **maintenues**), le texte dans le champ ouvert, ce qui se joue (titre, image, lecture/pause ; avec ADB, quelle que soit l'appli), et une notification à l'écran si TvOverlay est installé. Ni alimentation en écriture, ni volume, ni Ambilight.
- **Protocole** : aucun propre à ce pilote. Il ne fait que déclarer les points et traduire les ordres : le cœur `moli_androidtv::tv` tient les connexions, décrites à la section [`philips`](#philips--télé-philips-android-cratesmoli-philips) — Android TV Remote v2 (TLS **6466**, certificat client de l'appairage), Google Cast (TLS **8009**), ADB (TCP **5555**, `adb = true`), TvOverlay (HTTP **5001**, `overlay = true`) —, avec son épinglage, ses reprises de 5 s à 60 s et le réveil des connexions coupées.
- **Configuration** :

```toml
[[driver]]
id = "box"
kind = "androidtv"
[driver.options]
host = "192.168.1.x"
# adb = true       # ce que joue toute appli, applis installées et lancement (débogage réseau allumé)
# overlay = true   # notifications par-dessus l'image (appli TvOverlay sur la box)
# hidden_apps = ["org.example.unused", "Old App"]  # absentes de `apps`, ouvrables par paquet
```

- **Secrets** : `atv_cert` et `atv_key` (PEM de l'appairage Android TV Remote, **repris de Home Assistant**, par un tube), lus par le cœur ; sans eux le pilote démarre quand même, **Cast seul** (ce qui est casté, play/pause ; aucune touche, aucune appli à ouvrir). `atv_pin`, `cast_pin` et `adb_key` sont écrits par le cœur, comme pour `philips`. Appairage, formats et pièges : section `philips`.
- **Points** : `power` en **lecture seule**, l'état que dit la télécommande Android (vide sans appairage : Cast ne dit pas si l'écran est allumé) ; `app` : l'appli au premier plan (paquet Android), **écrire** un paquet, un lien ou le nom d'une appli connue l'ouvre (l'ordre attend la réponse de la box : l'appli à l'écran, ou un refus dit à qui a demandé) ; avec `adb = true`, un paquet (ou une appli listée par son nom) s'ouvre par ADB : Android donne d'abord l'activité de lancement (`cmd package resolve-activity` sur `MAIN`, sans catégorie : les applis comme Prime Video n'ont pas toujours de catégorie « lanceur ») et `am start -n <composant>` l'ouvre ; si la télé n'a pas cette commande, `am start -p` avec le lanceur Leanback puis le lanceur ordinaire sert de repli. Une télé qui refuse `market://launch?id=…` ouvre quand même Molotov, et une appli dont l'intent de lancement ne se résout pas s'ouvre par son composant ; `apps` en **lecture** (avec `adb = true`) : les applis activées installées par un humain (`pm list packages -3 -e`), plus les applis connues activées installées par le constructeur comme applis système (YouTube, Prime Video, Netflix, Disney+ : repérées dans la liste complète des paquets), « nom=paquet » par ligne, triées par nom, relues à chaque connexion puis toutes les 2 min ; une appli désactivée n'est pas proposée, Android ne peut pas l'ouvrir ; `hidden_apps` (dans `[driver.options]`) retire du point les paquets ou noms qu'on n'utilise pas, sans empêcher une commande par paquet ; `key` en écriture seule (énumération de 23 touches : curseurs, `Confirm`, `Back`, `Home`, `Options`, `Info`, lecture, volume, chaînes, `Source`) ; `hold` en écriture seule (une flèche, `FastForward` ou `Rewind` maintenue jusqu'à `release`) ; `text` en écriture seule (le champ ouvert, un retour à la ligne final = Entrée) ; `media_control` (`play`, `pause`, `stop`) en écriture seule ; `media_app`, `media_state` (`playing`, `paused`, `buffering`, `idle`), `media_title`, `media_subtitle`, `media_image`, `media_duration`, `media_position` (s) en lecture ; `notify` en écriture seule si `overlay = true`.
- **Ordres perdus** : une touche sans code Android connu, ou un ordre quand la télécommande est coupée, est refusé tout de suite et **jamais rejoué** (un appui compté deux fois vaut moins qu'un appui perdu).
- **Limites** : pas d'alimentation en écriture (pas de Wake-on-LAN : la box se réveille à sa télécommande, par HDMI-CEC, ou reste allumée) ; pas de volume réglable, seulement les touches `VolumeUp`, `VolumeDown` et `Mute` (Moli ne lit pas le niveau, une box n'ayant pas d'API commune pour le dire) ; ni Ambilight ni aucun réglage de marque : c'est la contrepartie d'un pilote qui vaut pour n'importe quelle box. Le pilote n'interroge rien lui-même : il déclare la box joignable à chaque tour de 5 s, ce qui fait retenter les connexions coupées.
- **Identité** : ⚠️ l'id natif est l'**adresse `host`** (`ctx.device_id(&config.host)`) : un changement d'IP créerait un nouvel appareil (même remarque que pour `philips`).
- **Page Salon** : la box y apparaît quand `salon.tv` de `data/home.json` porte son id (`"salon": { "tv": "box:<host>" }`) : titre, appli, position, télécommande, raccourcis d'applis. Quand la télé liste ses applis (point `apps`), la page montre ses favoris (Netflix, YouTube, Disney+, Prime Video, CANAL+, TV, Molotov) et « Voir toutes les applis » ouvre les autres ; sinon elle retombe sur la liste Android écrite en dur. L'étiquette de pièce seule ne suffit pas : la page ne choisit pas sa télé d'après la pièce.
- **Tests** : chaque touche de `KEYS` a son code Android ; une touche de maintien inconnue est refusée.

## `appletv` : Apple TV (`crates/moli-appletv`)

- **Couvre** : une Apple TV (4K ou HD) par instance, par le protocole **Companion**, celui de la télécommande Apple d'un iPhone : réveil et veille (l'écran suit par HDMI-CEC quand la télé le permet), touches de télécommande (appuyées ou **maintenues**), ouvrir une appli (par son nom, son identifiant ou un lien), lecture / pause. Pas encore ce qui se joue (titre, image, position : c'est MediaRemote, un autre protocole), ni texte dans un champ, ni volume réglable.
- **Protocole** (tel que pyatv, MIT, le décrit) : TCP **49153** (annoncé en `_companion-link._tcp`). Trames : un octet de type, une longueur sur 24 bits gros-boutiste, puis de l'**OPACK** (`opack.rs` : l'encodage binaire d'Apple, avec ses renvois à une valeur déjà vue). **Appairage** une fois (`hap.rs`, `srp.rs`) : HomeKit pair setup en TLV8, l'Apple TV affiche un code à 4 chiffres, SRP-6a (groupe 3072 bits de la RFC 5054, SHA-512, utilisateur `Pair-Setup`) le prouve des deux côtés, puis chacun donne sa clé Ed25519 à long terme, chiffrée sous une clé tirée de SRP (HKDF-SHA512, ChaCha20-Poly1305, nonces `PS-Msg05` / `PS-Msg06`). À **chaque connexion**, pair verify : échange X25519 signé par les deux clés à long terme, d'où les deux clés de session (`ClientEncrypt-main`, `ServerEncrypt-main`) ; ensuite chaque trame est scellée, l'en-tête de 4 octets en données associées, un compteur par sens en nonce (12 octets, petit-boutiste). Messages : `_i` quoi, `_t` 1 événement / 2 requête / 3 réponse, `_x` le numéro de la requête, `_c` le contenu, `_em` une erreur. Après la vérification : `_systemInfo`, `_sessionStart`, `TVRCSessionStart`, abonnement à `SystemStatus` et `TVSystemStatus`, `FetchLaunchableApplicationsEvent` ; `FetchAttentionState` toutes les minutes (dit la veille et prouve que le lien vit). Uniquement `ring` et `num-bigint`, déjà dans le workspace.
- **Configuration** :

```toml
[[driver]]
id = "appletv"
kind = "appletv"
[driver.options]
host = "192.168.1.x"
# port = 49153
# name = "Moli"   # le nom sous lequel l'Apple TV liste Moli (Réglages › Télécommandes et appareils)
```

- **Secrets** : `credentials` (l'appairage : la graine de la clé de Moli, son identifiant, l'identifiant et la clé de l'Apple TV ; JSON, écrit par le pilote, jamais journalisé) ; `pin`, le code affiché, donné **une fois** par une personne, par un tube, puis effacé par le pilote (`take_secret`). Il faut une clé maître.
- **Appairage** : sans `credentials`, le pilote demande l'appairage, l'Apple TV affiche le code, statut `waiting` avec la commande `moli-os secrets set <instance> pin`. Il regarde le coffre chaque seconde pendant **2 minutes**, mais l'Apple TV abandonne la demande avant : **moins d'une minute** (mesuré le 18 nov. 2026 sur une Apple TV 4K : fermée au bout de 52 s, réussie avec un code donné en 21 s). Le code ne s'affiche pas toujours de lui-même : ouvrir **avant** le redémarrage Réglages › Télécommandes et appareils › App Télécommande et appareils, où il apparaît. Avant d'envoyer la preuve, le pilote regarde (sans lire) si l'Apple TV a fermé la demande et le dit. Passé le délai, ou après un échec (sa raison dans le statut), il attend un redémarrage de Moli (pas de nouveau code qui reviendrait tout seul sur l'écran de la famille). Pendant l'attente, tout ordre est refusé.
- **Points** : `power` (lu : `SystemStatus` 1 = veille → faux, 2 économiseur, 3 éveillée, 4 inactive → vrai ; **écrit** : bouton HID `Wake` 13 ou `Sleep` 12, relâché seul comme pyatv) ; `key` en écriture seule (17 touches, les mêmes noms que `androidtv` pour la télécommande du Salon : curseurs, `Confirm` = Select, `Back` = Menu, `Home`, `PlayPause`, `VolumeUp` / `VolumeDown`, `ChannelStepUp` / `ChannelStepDown`, `Options` = Guide en boutons HID `_hidC` appuyés puis relâchés ; `Play`, `Pause`, `Next`, `Previous` en commandes média `_mcc`) ; `hold` en écriture seule (une flèche ou `Confirm` tenue jusqu'à `release`, une seule à la fois) ; `app` en écriture seule (`_launchApp` : un lien en `_urlS`, sinon l'identifiant d'une appli que l'Apple TV liste, ou le nom d'une appli listée sans tenir compte de la casse ; liste pas encore lue : un identifiant passe tel quel ; le reste est refusé, jamais deviné) ; `apps` en lecture (`nom=identifiant` par ligne, triées par nom) ; `media_control` (`play`, `pause`) en écriture seule.
- **Ordres perdus** : un ordre pendant que l'Apple TV ne répond pas est refusé tout de suite, jamais rejoué. Reprises de connexion après 5, 15, 30 puis 60 s.
- **Identité** : l'identifiant d'appairage de l'Apple TV (stable : un changement d'adresse ne crée pas un autre appareil).
- **Désappairer** : sur l'Apple TV, Réglages › Télécommandes et appareils, retirer Moli ; puis `moli-os secrets forget <instance> credentials` et redémarrer.
- **Page Salon** : comme `androidtv`, `"salon": { "tv": "<id>" }` dans `data/home.json`. Les boutons d'applis viennent de `apps` (les favoris que l'Apple TV a : Netflix, YouTube, Disney+, Prime Video, CANAL+, TV) ; la télécommande n'a pas de sourdine (l'Apple TV n'en a pas).
- **Vérifié en vrai** le 18 nov. 2026 sur une Apple TV 4K (3ᵉ génération) : appairage, session chiffrée, veille lue, applis listées, touches (flèches) envoyées et suivies à l'écran.
- **Tests** : OPACK et TLV8 sur les vecteurs de pyatv (renvois compris), SRP octet par octet contre un portage indépendant des formules de srptools (bibliothèque standard de Python, côté appareil compris), pair verify contre une fausse Apple TV (signatures, clés de session, autre Apple TV refusée), une session chiffrée entière (requête, événement, refus `_em`, lien coupé), les touches, la veille, l'ouverture d'appli.

## `frigate` : NVR Frigate (`crates/moli-frigate`)

- **Couvre** : caméras de Frigate : mouvement, objets vus, interrupteurs de Frigate, images. Et le **serveur** (appareil « Serveur Frigate », `<instance>:frigate-server`, déclaré au premier `frigate/stats`) : `running`, `version`, `uptime` (h), `inference_speed` (ms, premier détecteur), `detection_fps`, `gpu_load` et `cpu_load` (%).
- **Protocole** : sujets MQTT publiés par Frigate (`frigate/<caméra>/…`), sur le même broker que Z2M. Images par l'API HTTP interne de Frigate (`/api/<caméra>/latest.jpg?h=720`, port interne non authentifié).
- **Configuration** (tout a une valeur par défaut) :

```toml
[[driver]]
id = "frigate"
kind = "frigate"
# [driver.options]
# host = "127.0.0.1"
# port = 1883
# base_topic = "frigate"
# api = "http://127.0.0.1:5000"
# go2rtc = "http://nvr.example:1984"      # images ET direct par go2rtc, au lieu de l'API
# streams = { jardin = "camera-jardin" }  # caméra Frigate → flux go2rtc, si les noms diffèrent
# review = { host = "nvr.example", port = 8971, user = "moli" }  # le passé (frise, événements, clips, zones)
# plate_wait_s = 15                     # délai de lecture d'une plaque avant « voiture inconnue »
# plate_tolerance = 0                  # erreurs de lecture admises face à une plaque connue (0 : la même)
# h264 = { url = "http://nvr.example:5011", cameras = ["jardin"] }  # enregistrements H.265 convertis
```

- **Voitures et plaques** (Frigate avec `lpr`) : `last_car` (texte, par caméra) est le nom de la
  dernière voiture de la maison reconnue, redit à chaque passage. `car_unknown` (par zone, nombre,
  sémantique `Occupancy`) compte les voitures de la zone dont la plaque n'est pas connue : à mettre
  dans l'alarme à la place de `car`, pour que les voitures de la maison passent. Plaques connues :
  `lpr.known_plates` de Frigate, lues par `review` (lettres et chiffres seuls, la même plaque ;
  `plate_tolerance` admet des erreurs de lecture, mais une plaque voisine passe alors pour une voiture
  de la maison), ou le nom que Frigate donne (`tracked_object_update`, `type: lpr`, avec la tolérance
  réglée dans Frigate). Une plaque ne prouve pas qui conduit : une plaque copiée passe, comme la
  voiture de la maison conduite par un autre. Une voiture compte
  après `plate_wait_s` sans plaque connue (lecture en 2 à 12 s ; une plaque jamais lue, de nuit ou
  de dos, compte aussi, plus tard). Une voiture garée (`stationary`) ne compte pas ; une voiture
  arrivée en roulant et arrêtée avant la lecture (camion au portail) compte quand même, 10 s. Les
  zones connues, `car_unknown` vaut 0 (un capteur sans valeur passe pour muet dans l'alarme).

- **H.264** (facultatif, `h264`, avec `review`) : pour une caméra qui enregistre en H.265, que
  certains navigateurs ne lisent pas. La page le teste (`canPlayType` de `hvc1`/`hev1`) et demande l'enregistrement avec `h264=true` ;
  pour une caméra de `cameras`, Moli le prend alors au convertisseur (`GET /<caméra>/<début>/<fin>.mp4`,
  MP4 fragmenté au fil de l'encodage : pas de longueur, pas d'avance dans le clip), sinon à Frigate
  comme avant ; s'il est occupé ou en échec, l'enregistrement tel quel. Le convertisseur est dans
  `integrations/frigate/h264/` (`converter.py`, un exemple de service compose) : à côté de Frigate,
  dans son image, VAAPI sinon processeur (`nice`, deux fils), deux conversions à la fois, une heure
  de vidéo au plus, 30 min de conversion au plus, un lecteur muet 30 s lâché. Il lit toutes les
  caméras de Frigate : il ne répond qu'avec le **jeton** partagé (`H264_TOKEN` de son côté,
  `moli-os secrets set <instance> h264_token` de celui de Moli ; sans jeton, il ne démarre pas et
  Moli ne l'appelle pas). HTTP en clair : son port sur l'adresse du réseau de la maison seulement.

- **go2rtc** (facultatif) : un go2rtc qui lit les mêmes caméras (celui de Frigate quand son port
  est ouvert, ou un autre). Images par `GET /api/frame.jpeg?src=<flux>` ; **direct** WebRTC joué
  par le navigateur : Moli passe l'offre SDP (`POST /api/webrtc?src=<flux>`) et rend la réponse,
  la vidéo va de go2rtc au navigateur sans passer par Moli. Un candidat du navigateur caché
  derrière un nom `.local` reçoit son adresse sur le réseau de la maison (sinon il est omis).
  Le nom du flux vient **seulement** de la config (`streams`, sinon le nom de la caméra dans
  Frigate), jamais de la requête ; l'offre est bornée (64 Kio) ; rien de ce que répond go2rtc
  ne ressort dans une erreur ni un journal. Adresse sans identifiants (refusée au démarrage).
  Loin de la maison (Cloudflare, VPN sans route vers go2rtc), le direct ne s'établit pas : la
  page montre les images à la place.
  ⚠️ **Choix explicite de la maison.** L'API de go2rtc n'a pas de mot de passe par défaut et
  montre les adresses des caméras, identifiants compris : à garder sur le réseau local, jamais
  exposée. Avec `review` (ci-dessous), images et direct passent par le port authentifié de
  Frigate et `go2rtc` n'est plus contacté.
- **Passé** (facultatif, `review`) : l'API authentifiée de Frigate (port **8971**, HTTPS, compte
  au rôle *viewer*). Frise par caméra (`/api/review` et les segments de `/api/<caméra>/recordings`,
  réunis en plages continues, demandés deux heures à la fois), zones (`/api/config`, coordonnées
  relatives 0–1), image, vignette et clip d'un événement, enregistrement entre deux instants (une
  heure au plus). **Images et direct passent aussi par ce port** : `/api/<caméra>/latest.jpg` et
  l'offre WebRTC sur `/api/go2rtc/webrtc?src=<flux>` (Frigate vérifie le flux contre les caméras du
  compte) ; aucun go2rtc n'est joint directement. Le certificat auto-signé est épinglé au premier
  contact (secret `certificate`), **avant** l'envoi du mot de passe, ou écrit dans
  `review.cert_sha256` (empreinte SHA-256, gagne sur le premier contact). **Un certificat qui
  change n'est jamais ré-épinglé** : le pilote s'arrête (en attente, sans envoyer le mot de passe),
  au démarrage comme en marche, et dit quoi vérifier ; l'accepter se fait depuis la machine de Moli
  (`moli-os secrets forget <instance> certificate`, puis redémarrer) ou en changeant
  `review.cert_sha256`. Avec `review` réglé, **jamais de repli** : sans mot de passe ou Frigate
  injoignable au premier contact, le pilote attend (en le disant) et réessaie, de 5 s à 5 min,
  sans passer par go2rtc. Session par cookie, reconnexion sur 401. Les vidéos passent en flux (jamais gardées en
  mémoire), `Range` transmis (le navigateur peut avancer dans le clip), `Cache-Control: no-store`
  (rien ne reste dans le cache d'un navigateur partagé). Routes
  `/api/devices/{id}/review/…` : jamais pour un invité ; caméra d'une pièce protégée, personne
  connectée avec le code de la maison seulement. Un événement n'est servi que si Frigate le dit
  de la caméra de la route (`/api/events/<id>`, `camera`) : l'id d'un événement d'une autre
  caméra n'ouvre rien. Seuls les noms de caméra que Frigate accepte (`[A-Za-z0-9_-]`) sont pris
  de MQTT, et seuls eux entrent dans ses chemins et ses requêtes. Colonne `distant` de
  `routes.txt` à `non` (le passé, les clips surtout, ne devrait pas sortir) : c'est l'intention
  déclarée, **pas encore appliquée** tant que les entrées distantes ne la lisent pas (étape 2 de
  `SECURITY-MODEL.md`). Appareil `review: true`.
- **Secrets** : `password` (compte `review.user`, seulement avec `review`) et `certificate`
  (posé par le pilote). ⚠️ Pas d'option d'identifiants MQTT (contrairement à `z2m`).
- **Points** : `motion`, `status` (texte), compteurs `person`, `car`, `dog`, `cat`, `bird`, `all` ; `alert` ; `detection`, `recording`, `snapshots` **écrivables** (publiés sur `…/<switch>/set` en `ON`/`OFF`).
- **Compteurs au repos** : une caméra ou une zone déclarée part de 0 objet. Frigate ne publie un compte que quand il change : sans cela, un compte resté inconnu après un redémarrage ne donnait pas de franchissement pour un automatisme (« dépasse 0 »), et la première personne vue était ratée ; un compte gardé d'avant le redémarrage serait de toute façon périmé.
- **Alertes** (`frigate/reviews`) : `alert` est vrai tant qu'une revue de gravité « alerte » est en cours sur la caméra, et sur chaque zone qu'elle a atteinte (de son `new`, ou de l'`update` qui la fait passer en alerte, jusqu'à son `end`). Une intrusion fait **une seule** montée, quand les compteurs clignotent entre 0 et 1 tant que la personne bouge : c'est le déclencheur d'une alerte d'intrusion. Frigate ou le broker qui s'en va remet tout à faux (les `end` seraient perdus) ; 64 alertes suivies au plus. Seuls les noms de caméra et de zone que Frigate accepte sont pris.
- **Zones** (avec `review` seulement) : chaque zone de la configuration de Frigate (`/api/config`, lue en tâche de
  fond, nouvel essai de 5 s à 5 min tant que Frigate ne répond pas) devient un appareil « Zone <nom> (<caméra>) »,
  `<instance>:zone.<zone>` : compteurs `person`, `car`, `dog`, `cat`, `bird`, `all` (sens `occupancy`), tenus à jour
  par MQTT (`frigate/<zone>/<objet>`). **Un capteur pour l'alarme** : un compte au-dessus de 0 est actif
  (`[[driver.options.sensor]] point = "frigate:zone.allee/person"`). Le nom affiché est le `friendly_name` de la zone,
  sinon sa clé. Une zone de même nom sur deux caméras : un seul appareil (Frigate les compte sous un seul sujet), au nom
  de la première. Une zone ajoutée dans Frigate apparaît au redémarrage du pilote ; une zone retirée de Frigate est
  retirée de Moli à ce moment-là (seuls les ids `zone.…` de l'instance).
- **Découverte** : une caméra apparaît quand elle publie `motion` ou l'état de `detect` (les zones publient aussi des comptes : sans `review`, elles sont ignorées). Disponibilité globale via `frigate/available`, zones comprises.
- **Identité** : nom de la caméra dans la config Frigate (c'est l'identifiant de Frigate) ; zone : `zone.<nom>` (un point, que Frigate refuse dans un nom de caméra : jamais le même id qu'une caméra).
- **Pièges** : abonnements ciblés, jamais les JPEG retenus (`…/snapshot`) ni `stats`. Broker injoignable : commandes refusées (pas mises en file), nouvel essai après 5 s.
- **Tests** : correspondance sujets → points ; zones lues de la configuration (`friendly_name`, nom refusé, zone sur deux caméras) ; id de zone jamais celui d'une caméra ; revues lues ou refusées (noms, id), une alerte de son début à sa fin malgré ses mises à jour, deux alertes qui se chevauchent, la borne des alertes suivies.

## `bambu` : imprimante Bambu Lab (`crates/moli-bambu`)

- **Couvre** : A1, P1, X1. Écritures : la lumière et `control` (`pause`, `resume`, `stop`, envoyés comme ha-bambulab : `{"print": {"command": …}}`), de sémantique `control` : **un agent qui les demande attend un humain** (garde du hub). Pas encore vu en vrai.
- **Protocole** : MQTT local en **TLS 8883**, utilisateur `bblp`, mot de passe = code d'accès. Sujets `device/<série>/report` et `device/<série>/request`.
- **Filament** (`src/ams.rs`) : chaque unité AMS devient un appareil `<série>_AMS_<n>` (emplacements 1 à 4 en clair, « PLA Basic · #FF6A13 · 85 % » ou « vide », indice d'humidité, température, en cours d'utilisation) et la bobine externe `<série>_ExternalSpool` (bobine, en cours d'utilisation), déclarés au premier rapport qui les cite. Les rapports partiels sont fusionnés clé par clé (un delta de l'AMS n'efface pas le reste). Format d'après le rapport MQTT documenté que lit ha-bambulab ; **pas encore vu en vrai**.
- **Configuration** :

```toml
[[driver]]
id = "bambu"
kind = "bambu"
[driver.options]
host = "192.168.1.x"
serial = "<numéro de série>"   # affiché sur l'imprimante et dans Bambu Studio
name = "Bambu A1"              # optionnel
```

- **Secrets** : `access_code` (code affiché sur l'imprimante, posé par l'humain), `cert` écrit par le pilote.
- **Adresse qui change** (`src/find.rs`) : l'imprimante annonce elle-même où elle est, toutes les quelques secondes (`NOTIFY` diffusé sur UDP 2021, comme l'écoute Bambu Studio : `USN` = numéro de série, `Location` = adresse). Injoignable à son adresse, elle est suivie à celle qu'elle annonce **une fois son certificat épinglé vérifié là-bas** (une annonce seule ne prouve rien ; refusée, l'adresse n'est pas revérifiée avant 10 min). Le déménagement est journalisé et retenu dans `data/addresses.json` pour le prochain démarrage ; un `host` changé dans la configuration l'emporte.
- **Points** : `state`, `progress` (%), `remaining` (min), `nozzle_temperature`, `nozzle_target`, `bed_temperature`, `bed_target`, `job`, `layer`, `total_layers`, `error`, `wifi_signal` (dBm), `printing` ; `light` (lumière de chambre) **écrivable**.
- **Identité** : numéro de série.
- **Pièges** : certificat épinglé au premier contact, **avant** l'envoi du code ; imprimante souvent éteinte (prise connectée) : nouvel essai d'épinglage chaque minute, puis pause de 30 s entre reconnexions. Les rapports sont des **deltas** fusionnés dans le dernier état ; rapport complet (`pushall`) demandé toutes les 5 min. Ne jamais journaliser les `MqttOptions` (le `Debug` affiche le mot de passe).
- **Tests** : rapport fusionné → points.

## `moonraker` : imprimantes 3D Klipper (`crates/moli-moonraker`)

- **Couvre** : toute imprimante Klipper avec l'API Moonraker (vue sur un Snapmaker U1 et une Creality K2 Combo ; Voron, Prusa sous Klipper…). Paquet `integrations/klipper` ; le profil `moonraker` (lecture seule) reste pour qui n'a besoin que de l'état.
- **Protocole** : HTTP local, sans authentification (port 7125). Au premier contact : `printer/info` (nom d'hôte = identité), `printer/objects/list` (la **forme** : têtes `extruder…`, plateau, capteur d'enceinte `temperature_sensor cavity|chamber|chamber_temp`, lumière `led …`/`neopixel …`, table de filaments Snapmaker `print_task_config`, firmware Creality reconnu à sa sonde `prtouch…`), `machine/system_info` (modèle, s'il le dit ; une Creality ne le dit pas : « Creality K2 » est tiré de son nom d'hôte `K2-…`). Puis une seule requête `objects/query` toutes les **5 s en impression, 15 s sinon, 30 s éteinte** ; métadonnées du fichier à chaque nouveau travail (estimation du trancheur, vignette) ; totaux de l'historique toutes les 10 min.
- **Configuration** : `host`, `port` (7125), `name` (par défaut le modèle annoncé, sinon le nom d'hôte).
- **Points** : `state` (`standby`, `printing`, `paused`, `complete`, `cancelled`, `error` ; Klipper arrêté = `error` avec sa raison dans `message`), `printing`, `progress` (%), `remaining` (min : moyenne de l'estimation du trancheur et de l'avancée du fichier), `job`, `layer`, `total_layers`, `print_duration` (min), `filament_used` (m), `nozzle_temperature`/`nozzle_target` (tête active), `active_tool`, `tool<N>_temperature`/`_target`/`_filament` (« PLA Basic · Snapmaker », « vide »)/`_color` (`#rrggbb`), `bed_*`, `chamber_temperature`, `message`, `jobs_total`, `print_hours_total`, `filament_total` (m). **Écrivables** : `light` (`SET_LED … RED/GREEN/BLUE/WHITE`), `control` (`pause`, `resume`, `cancel` → `POST /printer/print/<ordre>`), de sémantique `control` : un agent attend un humain.
- **Creality (K2)** : son `display_status.progress` est très en retard sur l'impression (19 % pour 44 %) : pendant l'impression du fichier que `virtual_sdcard.cur_print_data` décrit (même nom de fichier que `print_stats`), l'avancement est `virtual_sdcard.progress`, celui de son écran. Moonraker n'y lit pas le trancheur (`slicer: Unknown`, ni estimation ni vignette) : l'estimation vient de `cur_print_data.metadata.estimated_time` (même condition), les couches de `virtual_sdcard.layer`/`layer_count`.
- **Image** : la vignette du travail (la plus grande que le trancheur a mise dans le G-code) sert d'image de l'appareil (`/api/devices/{id}/snapshot`).
- **Caméra d'une Creality** (`src/creality.rs`) : WebRTC seulement, aucune image fixe (`/server/webcams/list` vide, le `/webcam/` de Fluidd sans rien derrière). Le **navigateur** lit la vidéo : Moli passe son offre au service caméra de l'imprimante (`POST :8000/call/webrtc_local`, `{type, sdp}` en JSON puis base64, comme go2rtc la lit) et rapporte la réponse (`/api/devices/{id}/live`, appareil `live: true`). La caméra ne lit une adresse que si elle est écrite comme go2rtc l'écrit (`… typ host ufrag … generation 0`) : Moli réécrit les lignes `a=candidate` de l'offre avec l'adresse du navigateur qu'il voit (`LiveSource::answer(offer, viewer)`, le nom `.local` du navigateur remplacé ; TCP et IPv6 retirés). La vidéo va de l'imprimante au navigateur : au réseau de la maison seulement (Moli ouvert par son adresse locale), et le navigateur doit joindre l'imprimante (UDP compris). La carte de l'imprimante la montre pendant une impression, à la demande sinon.
- **Pas fait** : lancer une impression (le plateau doit être libre : un humain sur place), la caméra du U1 (son flux ne répond pas en HTTP local), le flux en direct par websocket (le relevé toutes les 5 s suffit).
- **Tests** : réponses réelles du U1 et de la K2 (`integrations/klipper/fixtures/u1.json`, `k2.json`) → forme, points, valeurs ; estimation du temps restant ; Klipper arrêté ; ordres → requêtes.

## `shelly` : Shelly Gen2 et suivants (`crates/moli-shelly`)

- **Couvre** : Shelly Plus, Pro, Gen3, Gen4 alimentés (sorties `switch`, compteurs `em`/`emdata`
  du Pro 3EM, `em1`/`em1data`, `pm1`, entrées, température) ; sur pile, écoutés sur MQTT
  (détecteur de fuite Flood Gen4 : `flood`, `devicepower`). Pas encore : volets, lumières, Gen1.
- **Protocole** : websocket local `ws://<hôte>/rpc` (JSON-RPC 2.0). Au départ
  `Shelly.GetDeviceInfo`, `GetConfig`, `GetStatus` ; ensuite l'appareil pousse ses changements
  (`NotifyStatus`, `NotifyFullStatus` ; un Pro 3EM toutes les 5 s) ; état complet relu chaque
  minute en filet. Commande : `Switch.Set` sur la même connexion.
- **Configuration** : une instance par Shelly.

```toml
[[driver]]
id = "pince"
kind = "shelly"
[driver.options]
host = "192.168.1.x"
# port = 80
# mac = "aa:bb:cc:dd:ee:ff"   # pour le retrouver même avant qu'il ait répondu une fois
```

- **Sur pile** (`src/mqtt.rs`) : l'appareil dort (Flood Gen4 : 2 à 3 s éveillé pour une fuite,
  un réveil toutes les 12 h) et n'est jamais interrogé. Il publie sur le broker de la maison
  (« RPC status notifications over MQTT ») les mêmes `NotifyStatus` / `NotifyFullStatus` que sur
  le websocket, sur `<préfixe>/events/rpc` ; Moli s'y abonne. Appareils déclarés au premier état
  complet (chaque réveil en commence un) ; une alarme entendue avant, Moli redémarré entre deux
  réveils, va à l'appareil connu par la MAC qui termine l'identifiant de l'expéditeur.
  Disponibilité : vrai à chaque message ; faux après deux périodes de réveil et une heure de
  silence (25 h tant que `sys.wakeup_period` est inconnu), le signal d'une alerte « muet ».
  Lecture seule (ordres refusés). Messages ni retenus ni gardés par le broker : une fuite dite
  pendant une coupure de Moli est entendue au réveil suivant.

```toml
[[driver]]
id = "fuite-pompe"
kind = "shelly"
[driver.options]
mqtt = { host = "192.168.1.x", topic_prefix = "shellyfloodg4-<mac>", username = "moli", name = "Fuite pompe" }
```

- **Secrets** : `password` (facultatif) si l'appareil est protégé (digest SHA-256, utilisateur
  `admin`). Sans mot de passe rangé, l'instance attend avec la commande à taper. Sur pile :
  `mqtt_password`, celui du compte de Moli sur le broker. `host` et `mqtt` s'excluent.
- **Appareils** : le boîtier `<mac>` (signal, mise à jour disponible, entrées, température, et
  le compteur d'un Pro 3EM), `<mac>_switch_<n>` par sortie (`on` ✎, puissance, énergie
  consommée et restituée en kWh, alertes), `<mac>_em1_<n>` / `<mac>_pm1_<n>` par voie.
  Pro 3EM : phases câblées reconnues (tension ou énergie comptée) ; une seule = pas de points
  par phase ; puissance **signée** (positive = soutirée, négative = injectée).
- **Adresse qui change** : suivi par MAC (`moli_net::lan::relocate`), identité vérifiée par
  `Shelly.GetDeviceInfo` avant d'adopter la nouvelle adresse.
- **Tests** : `src/model.rs` sur les captures réelles `integrations/shelly/fixtures/`
  (Pro 4PM, Pro 3EM, notification, Flood Gen4 entendu sur MQTT) ; `src/mqtt.rs` (messages,
  silence, options) ; `src/lib.rs` (`host` ou `mqtt`) ; `src/rpc.rs` (digest).

## `tapo` : ampoules et prises TP-Link Tapo (`crates/moli-tapo`)

- **Couvre** : marche/arrêt, luminosité, température de couleur, couleur.
- **Protocole** : 100 % local, HTTP (port 80) avec le chiffrement **KLAP v2** : `handshake1` / `handshake2`, cookie `TP_SESSIONID`, AES-128-CBC + signature SHA-256. Interrogation toutes les 5 s.
- **Configuration** : `host`, `port` (80 par défaut), `mac` (facultative : pour retrouver l'ampoule si la box lui donne une autre adresse avant que Moli ait appris sa MAC).
- **Secrets** : `auth_hash` = `sha256(sha1(utilisateur) + sha1(mot de passe))` en base64, comme HA le garde ; jamais le mot de passe. `moli-os secrets set <instance> auth_hash`.
- **Points** (selon ce que l'appareil annonce), **tous écrivables** : `on`, `brightness` (1-100 %), `color_temp` (2500-6500 K), `hue` (0-360), `saturation` (%), et avec la teinte `color` (`#rrggbb`, la teinte et la saturation à pleine luminosité ; vide en blanc). Une température de 0 (la lampe affiche une couleur) n'est pas publiée : `color_temp` garde le dernier blanc.
- **Identité** : `device_id` renvoyé par l'appareil (à défaut : l'adresse `host`). Nom = `nickname` décodé.
- **Adresse qui change** : comme les profils (`profils.md`, « Une adresse qui change », même `moli_net::lan::relocate`, même `data/addresses.json`) : injoignable (3 relevés en marche, ou au démarrage), l'ampoule est cherchée par sa MAC (retenue, sinon celle de `mac`) ; une candidate n'est prise que si elle réussit la poignée de main KLAP avec la clé du compte (`handshake1` prouve que l'appareil la connaît avant que Moli envoie quoi que ce soit) **et** donne le même `device_id`. Journal « retrouvé à une nouvelle adresse ». Une autre ampoule à une adresse apprise n'est jamais prise ; à l'adresse de la config, jamais seule quand la MAC de la sienne est connue (coupée au mur des heures, c'est normal, et toutes les ampoules du compte réussissent la poignée de main) : pour remplacer une ampoule à la même adresse, donner sa MAC dans `mac`. Une adresse ou une MAC changée par une personne est obéie. Tant qu'elle est introuvable, chaque minute : l'adresse où elle a répondu la dernière fois, puis celle de la config. En marche, un autre `device_id` à l'adresse arrête le pilote (relancé, il cherche).
- **Pièges** : ampoule coupée au mur : statut `waiting` et nouvel essai chaque minute. Session expirée : une nouvelle poignée de main, une fois. Un changement de teinte/saturation remet `color_temp` à 0 (et inversement côté appareil).
- **Tests** : session KLAP identique **octet par octet** à python-kasa ; lecture de `get_device_info`.

## `lifx` : ampoules Wi-Fi LIFX (`crates/moli-lifx`)

- **Couvre** : marche/arrêt, luminosité, et selon le modèle température de couleur et couleur. Une instance pilote **toutes** les ampoules qu'elle trouve (100 au plus).
- **Protocole** : 100 % local, protocole LAN de LIFX en UDP (port 56700), sans compte ni secret ; écrit d'après la documentation publique de LIFX. Interrogation toutes les 5 s : **un seul `LightGet` par ampoule et par relevé**, envoyé une fois (le relevé suivant tient lieu de nouvel essai), et aucun pendant un fondu. Le relevé ne fait que mettre une lecture par ampoule dans la file : chaque lecture est une pièce de travail, une ampoule muette ne retient un ordre que 500 ms.
- **Configuration** (tout est facultatif) :

```toml
[[driver]]
id = "lifx"
kind = "lifx"
[driver.options]
hosts = ["192.168.1.x"]   # adresses interrogées directement
# discovery = true        # diffusion GetService sur le réseau local
# poll_secs = 5           # 1 à 3600
# transition_ms = 0       # fondu de chaque changement, 0 à 60 000
```

  Sans `hosts` et avec `discovery = false`, la configuration est refusée.
- **Secrets** : aucun.
- **Ce que le pilote croit** : le protocole n'a aucune authentification (tout appareil du réseau peut piloter les ampoules, le pilote n'y peut rien). Une réponse ne compte que venue de l'adresse **et** du port interrogés, avec notre identifiant (aléatoire), la séquence (départ aléatoire) et le numéro de série demandés. À la recherche comptent les adresses de `hosts`, et avec `discovery` celles du réseau privé seulement : une ampoule muette n'est jamais suivie vers une adresse publique, dont la source se falsifie.
- **Recherche** : `GetService` aux adresses de `hosts` et en diffusion, deux fois, réponses écoutées 0,6 s à chaque fois ; puis chaque minute tant qu'une ampoule manque (aucune connue, publiée avant, adresse de `hosts` muette, ou hors ligne : une ampoule qui passe hors ligne avance la recherche), sinon toutes les 5 min. Ce qu'elle entend est mis en file et traité **une pièce à la fois, entre les ordres** (ordres d'abord, puis la recherche quand elle est due, puis le relevé, puis la file : une file jamais vide ne retient pas la recherche) :
  - **rencontre** d'un numéro nouveau : il doit répondre à un `LightGet` en 2 s (envois à 0, 0,4 et 1,2 s) ; 8 rencontres en attente au plus, **un seul numéro nouveau par adresse et par recherche** (une ampoule a un numéro), un numéro qui ne répond pas n'est pas redemandé avant 5 min ; au-delà de 100 ampoules, les suivantes sont ignorées avec un avertissement ;
  - **déménagement** : une ampoule connue entendue ailleurs n'y est adoptée que si elle **ne répond plus** à son adresse (`LightGet` avec renvois, 2 s : un datagramme perdu ne suffit pas) et répond à la nouvelle ; une ampoule qui répond ne peut pas être détournée (ligne `lifx found at a new address` dans les traces) ;
  - **complément** : micrologiciel, modèle (redemandé seulement si le micrologiciel a changé ou s'il est inconnu, et gardé tant qu'une réponse ne le remplace pas) et groupe, chacun une fois, reposés à chaque recherche tant qu'ils manquent ; l'appareil est republié une fois complet. À la rencontre, le groupe est demandé avec renvois : la garde connaît par lui une pièce protégée ;
  - **signal** Wi-Fi de chaque ampoule en ligne.
- **Identité** : numéro de série de l'ampoule (cible des trames, 12 chiffres hexadécimaux, la MAC Wi-Fi moins 1). Une autre ampoule qui répond à une adresse connue est une autre ampoule et ne remplace jamais la première.
- **Capacités** : `GetVersion` (produit) et `GetHostFirmware` (version) cherchés dans la table du pilote (`src/products.rs`, faits de la liste publique des produits LIFX : couleur, plage en kelvins et ses évolutions selon le micrologiciel). Modèle inconnu : marche et luminosité seulement, avec un avertissement. Un message que le micrologiciel dit ne pas connaître (`StateUnhandled`) n'est plus envoyé.
- **Points** : `on`, `brightness` (1-100 %), `color_temp` (K, bornes du modèle, si la plage est réglable), `color` (`#rrggbb`, modèles couleur), `rssi` (dBm, lecture seule).
- **Ordres** : avec accusé de réception (`ack_required`), renvoyés à 0, 0,4, 1,2 et 2,7 s dans 4 s au plus ; la valeur n'est publiée qu'une fois l'accusé reçu, sans accusé l'ordre échoue. Luminosité, température et couleur partent en `LightSetWaveformOptional` qui ne change **que** la composante demandée (une couleur changée dans l'appli LIFX depuis le dernier relevé n'est pas écrasée) ; un micrologiciel qui ne le connaît pas reçoit la couleur entière (`LightSetColor`). La température remet la saturation à 0 sur une ampoule couleur. Une ampoule éteinte prend la nouvelle valeur aussitôt puis s'allume en fondu, sans éclair de l'ancienne.
- **Nom et pièce** : le nom LIFX devient `native_name` (suivi s'il change dans l'appli), le groupe LIFX `native_room` (relu tant qu'il manque, sinon au redémarrage).
- **Pièges** : une ampoule LIFX manque souvent un relevé : elle ne passe hors ligne qu'après **3 relevés manqués de suite** (comme HA). Hors ligne (coupée au mur), elle n'est plus interrogée qu'un relevé sur six pour ne pas retarder les autres et les ordres. Chaque ampoule envoie parfois deux fois sa réponse à `GetService` : le double est ignoré.
- **Tests** : trames et lecture des messages (`src/proto.rs`, dont l'exemple `SetColor` de la documentation LIFX à l'octet), conversions, table des produits, ordres selon le modèle ; et le pilote entier à travers le hub face à de fausses ampoules sur `127.0.0.1`, un port chacune (`src/tests.rs`) : publication seulement après accusé, accusé venu d'ailleurs refusé, réponses d'ailleurs ignorées sans découverte, un seul `LightGet` par relevé, dix ampoules muettes sans bloquer les ordres, groupe obtenu malgré une réponse perdue, ampoule qui répond non détournée (même après un relevé perdu), modèle gardé quand le micrologiciel arrive tard, ampoule muette suivie sans qu'une autre prenne sa place, déluge de numéros sans bloquer les ordres, plafond, modèle redemandé, ampoule éteinte, micrologiciel ancien, aucun relevé pendant un fondu, et les deux captures réelles rejouées. Numéros de série factices (`02:00:00:00:00:0x`).

## `govee` : lumières Wi-Fi Govee, API locale (`crates/moli-govee`)

**Jamais essayé sur une vraie lumière** : écrit d'après le manuel public de l'API locale de Govee, aucun appareil disponible. Ce qui suit décrit ce que le pilote fait.

- **Couvre** : marche/arrêt, luminosité, couleur, température de blanc. Une instance pilote **toutes** les lumières qu'elle trouve (100 au plus). L'API locale s'active **lumière par lumière dans l'appli Govee** (« LAN Control ») et tous les modèles ne l'ont pas.
- **Protocole** : 100 % local, API locale officielle de Govee (« LAN API »), sans cloud, sans compte, sans clé. Un datagramme UDP = un objet JSON `{"msg":{"cmd":…,"data":{…}}}`. Recherche `scan` vers le groupe de multidiffusion 239.255.255.250:**4001** ; les lumières répondent au port **4002** de Moli ; relevés `devStatus` et ordres `turn`, `brightness`, `colorwc` vers le port **4003** de la lumière.
- **Configuration** (tout est facultatif) :

```toml
[[driver]]
id = "govee"
kind = "govee"
[driver.options]
hosts = ["192.168.1.x"]   # adresses interrogées directement
# discovery = true        # scan en multidiffusion sur le réseau local
# poll_secs = 5           # 1 à 3600
```

  Sans `hosts` et avec `discovery = false`, la configuration est refusée.
- **Secrets** : aucun.
- **Le port 4002** : les lumières ne répondent qu'à lui, le pilote l'ouvre donc tel quel. Une seule instance `govee` par machine et aucun autre programme à l'écoute de ce port ; sinon le pilote échoue avec un message qui le dit et le superviseur réessaie. En conteneur : réseau de l'hôte.
- **Ce que le pilote croit** : l'API n'a aucune authentification (tout appareil du réseau peut piloter les lumières), ses réponses n'ont pas de numéro de requête et `devStatus` ne porte pas l'identifiant de la lumière. Une réponse est donc rattachée à une lumière par **l'adresse d'où vient le datagramme** (jamais celle écrite dans le `scan`). À la recherche comptent les adresses de `hosts`, et avec `discovery` celles du réseau privé seulement. Une lumière qui répond n'est jamais déplacée par un `scan` portant son identifiant, et une adresse n'est donnée à une autre lumière que si celle qui la tenait est muette (elle reste alors sans adresse jusqu'à ce qu'on l'entende ailleurs).
- **Recherche** : au démarrage (une seconde d'écoute, deux fois si rien ne répond, avant de dire prêt ou en attente), puis chaque minute tant qu'une lumière manque (aucune connue, publiée avant, hors ligne, sans adresse, adresse de `hosts` muette), sinon toutes les 5 min. Une lumière nouvelle est publiée hors ligne, interrogée aussitôt, et passe en ligne à son premier état.
- **Relevés** : un `devStatus` par lumière et par relevé (5 s), envoyé sans attendre : les réponses arrivent dans la boucle, une lumière muette ne retarde ni les autres ni les ordres. **Hors ligne après 3 relevés sans réponse**, dernières valeurs gardées ; elle reste interrogée et revient à sa première réponse.
- **Identité** : l'identifiant donné au `scan`, réduit à ses chiffres hexadécimaux. L'API ne donne ni nom ni pièce : `native_name` = « Govee <modèle> (<4 derniers chiffres>) ».
- **Points**, tous écrivables, mêmes clés et sémantiques que `lifx` et `tapo` : `on`, `brightness` (1-100 %), `color_temp` (2000-9000 K, la plage du manuel), `color` (`#rrggbb`). L'API ne dit pas ce qu'un modèle sait faire et le pilote n'a pas de table de modèles : les quatre sont proposés à toutes. Une température de 0 dans `devStatus` (la lumière affiche une couleur) n'est pas publiée : `color_temp` garde le dernier blanc.
- **Ordres** : l'API n'a pas d'accusé de réception. Un ordre ne part que vers une lumière en ligne qui a répondu depuis moins de 3 relevés + 1 s ; sinon il est **refusé**, jamais gardé. Envoi, 0,3 s laissée à la lumière, `devStatus`, réponse attendue 0,7 s ; si elle ne montre pas l'ordre, il est renvoyé une fois puis relu deux fois (2,7 s au plus, sous les 5 s du hub). L'ordre réussit dès que la lumière a répondu après lui, et c'est **ce qu'elle répond** qui est publié, que ce soit ou non ce qui était demandé ; sans aucune réponse, il échoue. La couleur part avec une température de 0, le blanc avec une couleur nulle, comme le manuel.
- **Découpage** : `src/wire.rs` (messages, lecture tolérante des réponses, aucune prise réseau), `src/lights.rs` (la table des lumières et ses décisions, rendues sous forme d'événements, aucune prise réseau), `src/lib.rs` (options, points, la boucle UDP qui exécute les événements).
- **Tests** : aucun ne touche le réseau. Messages comparés à ceux du manuel, les deux fixtures (construites d'après le manuel, **pas des captures**), réponses incomplètes ou farfelues, identifiants ; table des lumières : publication, 3 relevés manqués, retour, ordre refusé à une lumière muette ou trop ancienne, lumière qui répond non déplacée, lumière muette suivie, adresse reprise, `discovery = false`, plafond ; options, ordres bornés, valeurs publiées. **La boucle UDP elle-même (`run`, `Session`) n'est couverte par aucun test.**
- **Pièges attendus, à confirmer sur du matériel** : multidiffusion filtrée par certains Wi-Fi (donner `hosts`) ; machine à plusieurs interfaces (le `scan` part par la route par défaut) ; `devStatus` peut-être en retard sur un ordre.
- **Sources** : manuel de l'API locale de Govee ; lus pour comprendre, sans rien copier : `govee-local-api` et l'intégration `govee_light_local` de Home Assistant (Apache-2.0 toutes deux). Aucune donnée reprise, donc rien dans `NOTICE`.

## `wled` : rubans et lampes WLED (`crates/moli-wled`)

- **Couvre** : marche/arrêt, luminosité, couleur, effet. Une instance = un contrôleur WLED (ESP8266 ou ESP32).
- **Protocole** : 100 % local, API JSON de WLED en HTTP (80), sans compte ni secret. `GET /json/si` (état et description, 5 s entre deux relevés), `GET /json/eff` (les effets, au démarrage puis quand la version ou leur nombre change), `POST /json/state` (les ordres). Une connexion par échange, pas le websocket de WLED : un ESP8266 en accepte très peu à la fois, et sa page et ses applis s'en servent.
- **Configuration** :

```toml
[[driver]]
id = "wled"
kind = "wled"
[driver.options]
host = "192.168.1.x"
# port = 80
# mac = "aa:bb:cc:dd:ee:ff"   # pour le retrouver s'il change d'adresse avant d'avoir été vu
# poll_secs = 5               # 1 à 3600
# transition_ms = 700         # fondu des ordres de Moli, 0 à 60000 ; défaut : celui du contrôleur
```

- **Secrets** : aucun. L'API n'a pas d'authentification : tout appareil du réseau peut piloter la lumière.
- **Identité** : la MAC (`info.mac`). Comme `shelly`, un contrôleur injoignable est cherché ailleurs sur le réseau par sa MAC et suivi ; un autre WLED à son adresse est refusé.
- **Points** : `on` ✎, `brightness` ✎ (1-100 %), `color` ✎ (`#rrggbb`, si `leds.lc` dit que les LED ont des couleurs), `effect` ✎ (les noms que le contrôleur annonce, sans les numéros réservés `RSVD` ni les doublons), `rssi`. Couleur et effet lus sont ceux du segment principal.
- **Ordres** : demandés avec `"v": true`, donc WLED répond l'état obtenu, et c'est **lui** qui est publié ; une version qui ne répond que `success` est relue. Une couleur ou un effet va à **tous** les segments en service. Une couleur arrête l'effet (`Solid`) : la plupart des effets dessinent avec une palette et la cacheraient. Régler la luminosité, la couleur ou l'effet allume la lumière.
- **Pièges** : `503` quand un autre client occupe son seul tampon JSON (un nouvel essai après 0,2 s). Chaque échange est borné à 2 s : un ordre derrière un relevé muet est répondu dans le temps du hub. **Hors ligne après 3 relevés manqués**, puis nouvel essai chaque minute. Un contrôleur garde le nom « WLED » tant que personne ne le change : `native_name` = « WLED <4 derniers chiffres de la MAC> ».
- **Pas encore** : préréglages, palettes, vitesse et intensité des effets, canal blanc, un appareil par segment, découverte mDNS.
- **Tests** : lecture des deux captures réelles anonymisées (`integrations/wled/fixtures/`), effets, ordres, segments ; et le pilote entier à travers le hub face à un faux contrôleur sur `127.0.0.1` : état publié d'après la réponse, changement fait ailleurs, `503`, ancienne version, contrôleur muet puis revenu, autre contrôleur refusé.

## `wiz` : lumières et prises WiZ (`crates/moli-wiz`)

- **Couvre** : marche/arrêt, luminosité, température de blanc et couleur selon le module ; les prises n'ont que la marche. Une instance = tous les appareils trouvés (100 au plus).
- **Protocole** : 100 % local, JSON sur UDP 38899, sans compte ni secret. Un `getPilot` par appareil et par relevé (5 s), `setPilot` pour les ordres, `getSystemConfig` puis `getModelConfig` (ou `getUserConfig`) à la rencontre, reposés à chaque recherche tant qu'ils manquent.
- **Configuration** :

```toml
[[driver]]
id = "wiz"
kind = "wiz"
# [driver.options]
# hosts = ["192.168.1.x"]     # appareils à adresse fixe, ou hors de portée de la diffusion
# discovery = true            # chercher aussi en diffusion sur le réseau local
# poll_secs = 5               # 1 à 3600
```

- **Secrets** : aucun. Le protocole n'a pas d'authentification : tout appareil du réseau peut piloter les lumières.
- **Identité** : la MAC. Mêmes règles que `lifx` : une réponse ne compte que venue de l'adresse interrogée, avec le numéro de la question et, quand elle en donne une, la bonne MAC ; un appareil n'est suivi ailleurs que s'il est muet à son adresse ; une recherche garde un appareil par adresse et 256 adresses au plus, et hors `hosts` seulement des adresses du réseau privé.
- **Points** : `on` ✎, `brightness` ✎ (1-100 %, sous 10 % ramené à 10), `color_temp` ✎ (plage annoncée), `color` ✎ (`#rrggbb`, à pleine intensité : la luminosité est à part), `rssi` (toutes les 5 min au plus). `color_temp` est vide tant que la lumière montre une couleur ; `color` et `color_temp` le sont tous les deux pendant une scène de WiZ qui ne dit ni l'un ni l'autre (Océan, Fête…).
- **Ordres** : renvoyés jusqu'à l'accusé, 4 s au plus et jamais après l'échéance du hub ; publiés seulement après lui. Un refus de l'appareil est définitif, un silence laisse le hub renvoyer un ordre de marche. Pas de relevé pendant 0,7 s après un ordre : l'appareil fond.
- **Pièges** : l'erreur `-32602` à un `setPilot` vient sans doute d'une appli WiZ qui n'autorise que les commandes locales vérifiées : le message d'erreur dit quoi vérifier. **Hors ligne après 3 relevés manqués** : les ordres sont alors refusés, et l'appareil est relu tous les 6 relevés, ou dès qu'une recherche (chaque minute) l'entend. Au démarrage, les recherches se suivent de près (3 s, puis le double à chaque fois) : en Wi-Fi, une ampoule en bonne santé peut manquer une diffusion sur deux. WiZ ne donne pas localement le nom choisi dans son appli : `native_name` = « WiZ <4 derniers chiffres de la MAC> ».
- **Pas encore** : scènes et effets de WiZ, ventilateurs, puissance des prises, changements poussés (`syncPilot`) : un changement fait ailleurs se voit au relevé suivant.
- **Tests** : captures réelles anonymisées (`integrations/wiz/fixtures/`) ; et le pilote entier à travers le hub face à de faux appareils sur `127.0.0.1` : ordres, accusé perdu, refus, changement fait ailleurs, muet puis revenu, déménagement, fausses réponses, plafond.

## `igd` : box internet (`crates/moli-igd`)

- **Couvre** : toute passerelle UPnP IGD (Livebox, Freebox…) : connexion, IP publique, durée, débit de ligne. **Lecture seule.**
- **Protocole** : UPnP local : SSDP puis SOAP (`WANIPConnection`, `WANCommonInterfaceConfig`). Interrogation toutes les 10 s.
- **Configuration** :

```toml
[[driver]]
id = "box"
kind = "igd"
[driver.options]
location = "http://<box>:<port>/<chemin>/gatedesc.xml"   # optionnel : saute la découverte
```

- **Secrets** : aucun.
- **Points** : `connected`, `external_ip`, `uptime` (s), `line`, `line_down` et `line_up` (Mbit/s). **Aucun débit instantané** : les compteurs UPnP des box sont faux (une Livebox annonce des Go/s).
- **Identité** : numéro de série de la box (`serialNumber`), à défaut son UDN, à défaut l'adresse. Une Livebox tire un nouvel UDN à chaque redémarrage : l'UDN seul coupait la box en deux. Changé le 14 oct. 2026 (avant : l'UDN) : l'appareil de la box change d'identifiant une fois à la mise à jour (étiquette, pièce et historique de la box à reprendre).
- **Découverte** : dans l'ordre, la description où la box a été trouvée la dernière fois (`data/addresses.json`, tant que `location` n'a pas changé), l'URL configurée, tout ce qui répond à `upnp:rootdevice` (3 s). Si une box est déjà connue, seule celle qui a le même numéro de série est prise pendant environ une heure, puis une autre (box remplacée) ; l'URL configurée reste la parole d'une personne. Introuvable : le pilote **écoute les annonces SSDP** (`NOTIFY ssdp:alive`, port 1900 partagé avec les autres logiciels de la machine, socket lié au groupe SSDP et gardé ouvert tant qu'elle est introuvable : rien n'est manqué entre deux essais) et recommence chaque minute ; une box qui redémarre annonce sa nouvelle description. Seules les annonces d'un appareil du réseau privé, dont la description est sur lui-même, sont retenues. En marche, après 6 échecs (1 min) : nouvelle recherche, sinon le pilote repart en écoute.
- **Retrouvée ailleurs** : une ligne au journal (« retrouvé à une nouvelle adresse », ancienne → nouvelle description) ; `location` n'est jamais réécrite.
- **Pièges** : la Livebox ne répond aux recherches SSDP que pour un autre de ses services (`WFADevice`, port 1990), jamais pour sa passerelle (port 60000, chemin tiré au redémarrage) : elle n'est connue que par ses annonces, peu fréquentes hors redémarrage. Fixer `location` accélère le premier démarrage.
- **Tests** : conversion en Mbit/s, identité (numéro de série, UDN, adresse), annonces retenues ; parsing UPnP et annonces dans `crates/moli-net/src/upnp.rs`.

## `freebox` : Freebox (`crates/moli-freebox`)

- **Couvre** : la Freebox par l'API de Freebox OS (Server v7 « Delta », Revolution, Pop, Ultra) : températures et ventilateurs, connexion (état, débits instantanés, débit de la ligne, IP publique), disques (température, espace libre), grappe de disques (dégradée ou non), Wi-Fi (allumé ou non), durée, micrologiciel. **Lecture seule.** L'état de la connexion seul existe aussi par `igd` ; ce pilote donne ce que l'UPnP ne dit pas.
- **Protocole** : `GET http://mafreebox.freebox.fr/api_version` (sans secret : version de l'API, nom de domaine du certificat, `uid` de la box), puis HTTPS à la même adresse locale (443), le certificat **vérifié en entier contre les autorités de Free** (`crates/moli-freebox/src/freebox-roots.pem`, publiées sur dev.freebox.fr : « Freebox ECC Root CA » et « Freebox Root CA », valables jusqu'en 2035) pour le domaine de la box (`moli_net::PinnedHttps::with_roots`) : rien n'est épinglé, le certificat que la box renouvelle tous les trois mois passe tel quel. Lecture toutes les 30 s (`poll_s`).
- **Configuration** :

```toml
[[driver]]
id = "freebox"
kind = "freebox"
# [driver.options]
# host = "mafreebox.freebox.fr"   # ou l'adresse locale de la box
# poll_s = 30
```

- **Secrets** : l'**app token**, donné une fois sur l'écran du Freebox Server (`login/authorize` ; le statut du pilote dit d'accepter, flèche de droite pour « Oui » puis OK), et l'`uid` de la box qui l'a donné, au coffre (`app_token`, `box_uid`). Le jeton ne repasse jamais sur le réseau : chaque session s'ouvre par HMAC-SHA1(jeton, défi) (`login/session`), en-tête `X-Fbx-App-Auth`. Jeton révoqué dans Freebox OS (Gestion des accès) : oublié, la box redemandée. Jeton d'une autre box (`uid` différent) : jamais envoyé, oublié. Personne à l'écran à temps : nouvelle demande 10 min plus tard ; refus : le pilote attend un redémarrage. Aucune permission demandée : la lecture n'en exige pas.
- **Points** (appareil `<instance>:box`) : `temp_*` (°C, un par capteur que la box liste dans `system.sensors`, avec son nom), ventilateurs (`fan*`, rpm, `system.fans`), et pour les plus anciennes API `temp_cpum`, `temp_cpub`, `temp_sw`, `fan_rpm` ; `uptime` (s), `firmware` ; `connected`, `rate_down` et `rate_up` (kB/s), `line_down` et `line_up` (Mbit/s), `external_ip` ; `disk_<id>_temp` (°C, seulement si la box n'a pas ses propres sondes `temp_hdd*` ; un disque endormi à 0 °C est sauté), `free_space` (% libre, toutes partitions) ; `raid_degraded` ; `wifi`. Les points apparaissent avec la première valeur que la box donne : une box sans disque n'en a pas.
- **Dashboard** : la carte « box internet » de la page Infra montre les points que `home.json` désigne (`infra.box`, voir [dashboard.md](dashboard.md)) ; ses alertes entrent dans le bandeau « à voir ».
- **Pièges** : la box renouvelle son certificat tous les 90 jours mais ne charge le nouveau qu'à son redémarrage : un certificat expiré se lit dans le journal du pilote (« certificate expired ») et se règle en redémarrant la box. La racine n'est pas envoyée par la box (seulement l'intermédiaire « Freebox ECC Intermediate CA ») : elle doit être dans le crate.
- **Tests** : mot de passe de session (RFC 2202), réponses et refus de l'API, base de l'API selon la version, températures et ventilateurs (liste et anciens champs), connexion dans les unités du tableau de bord, disques, grappe, Wi-Fi, autorités de Free lues ; dans `moli-net` : autorité propre (chaîne et nom vérifiés, autre nom et autre autorité refusés).
## `ipp` : imprimante réseau (`crates/moli-ipp`)

- **Couvre** : toute imprimante IPP Everywhere / AirPrint (Canon, Epson, HP, Brother depuis ~2013) : état en mots, niveau de chaque cartouche, file, dernière impression ; **imprimer depuis Moli** (photo, pages d'un PDF rendues par le tableau de bord), « Faire clignoter », « Annuler ».
- **Protocole** : IPP 2.0 en HTTP sur 631 (`/ipp/print`), codé dans le crate (RFC 8010, collections ignorées entières). État toutes les 30 s, 4 s pendant une impression.
- **Configuration** : `host` ; `port` (631) et `path` (`/ipp/print`) facultatifs.
- **Secrets** : aucun.
- **Points** : `state` (`idle`/`processing`/`stopped`), `status` (texte), `ink_N` (%, `null` = inconnu), `ink_low`, `jobs`, `job` ; boutons `identify`, `cancel` (Control : un agent passe par un humain).
- **Impression** : `POST /api/devices/<id>/print` (JPEG, 16 Mo par page), tableau de bord de la maison seulement, vérifié avant de lire le corps, 40 pages / 10 s. File en mémoire bornée à 32 Mo (Moli vit dans 128 Mo), envoyée page par page par une tâche à part ; « Annuler » vide la file (époque) et annule la page en cours ; la file attend quand le papier manque ou bourre.
- **Pièges** : une jet d'encre lit le document en imprimant (envoi jusqu'à 15 min) ; une Canon dont les cartouches sont rechargées annonce 0 % ; éteinte au bouton = hors ligne (normal), sauf « Auto power on ».
- **Tests** : réponse réelle d'une Canon MG3600 (`integrations/ipp/fixtures/`), file bornée, annulation, pause sans papier.

## `host` : la machine de Moli et les ordinateurs (`crates/moli-host`)

- **Couvre** : la machine où tourne Moli (l'hôte) par `/proc` et `/sys`, sans privilège : processeur, charge, mémoire, échange, températures (paquet CPU, NVMe), réseau, durée ; et les **ordinateurs de la maison** : allumés (port, ou adresse retrouvée par la MAC dans `/proc/net/arp`), réveillés par Wake-on-LAN (`moli_net::wol`), et avec l'**agent Moli** (`agent/windows/`) tout ce qu'ils font et des ordres en retour.
- **Configuration** :

```toml
[[driver]]
id = "machines"
kind = "host"
[driver.options]
name = "serveur"
[[driver.options.machines]]
id = "pc-bureau"
name = "PC de bureau"
host = "192.168.1.x"
mac = "aa:bb:cc:dd:ee:ff"
agent_sha256 = "<sha256 du jeton de l'agent : le jeton reste sur le PC>"
```

- **Agent** (`agent/windows/`) : `POST /api/machines/<id>/report` toutes les 5 s (jeton porteur) → `{ orders, every }` ; rien n'écoute sur le PC. Ordres : `shutdown` (30 s d'avis), `restart`, `sleep`, `remote` : l'appli Claude (Remote Control) et l'appli Codex (exec-server vers Codex Cloud) ouvertes pour le téléphone, aussi à chaque ouverture de session. Le détail (processus, disques) : `GET /api/machines/<device>` ; le mode à distance : `POST /api/machines/<device>/remote`, **code PIN à chaque fois**, la machine réveillée d'abord si elle dort (après un arrêt, pas de session Windows : la mettre en veille).
- **Points** : serveur : `cpu`, `load`, `ram`, `ram_used`, `ram_total`, `swap`, `cpu_temperature`, `disk_temperature`, `net_down`, `net_up`, `uptime`, `cores`. Ordinateur : `power` (Control) et, avec l'agent, `agent`, `cpu`, `cpu_temperature`, `ram…`, `gpu_load`, `gpu_temperature`, `gpu_memory…`, `gpu_power`, `disk`, `net…`, `uptime`, `claude_app`, `codex_app` ; boutons `restart`, `sleep` (Control).
- **Disques et conteneurs de l'hôte** : un script côté hôte (non fourni ici, lancé chaque minute par cron) écrit `data/infra.json`, servi par `/api/infra`. Moli ne tient pas le socket Docker.
- **Tests** : `/proc` et `hwmon` sur fichiers écrits par les tests, table ARP, jeton et ordres de l'agent (`agents.rs`).

## `helpers` : aides de la maison (`crates/moli-helpers`)

- **Couvre** : les valeurs que la maison garde pour elle, comme les `input_select` /
  `input_boolean` / `input_number` / `input_text` de HA : mode de la maison, alarme active,
  budget… Chaque aide est un appareil `<instance>:<id>` avec un point inscriptible :
  `state` (choix, `select`), `on` (interrupteur, `switch`), `value` (`number`, `text`).
- **Configuration** : `[[driver.options.helper]]` avec `id` (jamais renommé), `name`,
  `kind`, `options` (choix), `min`/`max`/`step` (nombre), `initial`, `room` (facultatif).
- Une commande devient la nouvelle valeur (garde et journal comme pour tout appareil) ; la
  valeur survit aux redémarrages (cache d'état) ; une aide jamais vue démarre à `initial`.
- Exemple : une instance `maison` avec `mode_maison` (Normal, Absent, Nuit, Vacances),
  `alarme_active`, `budget_elec_mensuel`, aux mêmes noms et valeurs que les `input_*` de HA
  qu'elles remplacent.

## `lumieres` : luminaires (`crates/moli-lights`, D12)

Pilote interne, lancé par Moli dès que `moli.toml` déclare un `[[fixture]]` (pas de
`[[driver]]`, l'id `lumieres` est réservé). Un luminaire réunit des ampoules (`bulbs`, ids
d'appareils) et/ou le relais qui les alimente (`power`, point `appareil/clé`) en un appareil
`lumieres:<id>` : `on` ✎, `powered` (sous tension : relais allumé et au moins une ampoule qui
répond), `brightness` ✎ (%), `color_temp` ✎ (mireds, ce que toutes les ampoules acceptent),
`color` ✎. Ses `members` = ampoules + relais : la garde juge un ordre au luminaire sur leurs
pièces ; il commande ensuite les membres en origine `system` (journal : `luminaire « Nom »`).

- **Lecture** : chaque événement d'un membre recalcule l'état (une ampoule injoignable n'est
  jamais allumée ; le luminaire est allumé si une ampoule joignable l'est et que le relais
  n'est pas coupé). Membres de toute marque, par sens (`OnOff`, `Brightness` en % ou sur 254,
  `ColorTemp` en mireds ou en kelvins (convertis : le luminaire parle toujours en mireds),
  `Color` texte ; « ON »/« OFF » ou booléen).
- **Ordres** (fonction pure `plan`, testée) : éteindre → les ampoules joignables, le relais
  seulement si aucune ne répond ; allumer ou régler → le relais d'abord s'il est coupé
  (réponse dès qu'il a obéi, puis les ampoules réglées en tâche de fond quand elles
  reviennent, 15 s au plus), sinon les ampoules (allumées puis réglées) ; aucune ampoule
  joignable sans relais → refus « coupée à l'interrupteur ».
- **Groupe** (`group`, facultatif, #396) : un groupe du pont (`z2m:group-<id>`, voir
  Zigbee2MQTT › Groupes) dont les membres sont exactement les ampoules. Un ordre que toutes
  les ampoules reçoivent à l'identique part au groupe, en un seul message que le réseau porte
  à toutes à la fois (moins d'ordres perdus qu'une ampoule après l'autre) ; il passe par le
  hub comme les autres (garde, heures calmes, journal). L'état reste lu ampoule par ampoule.
  Retour à l'envoi ampoule par ampoule quand le groupe manque ou ne répond pas, quand ses
  membres ne sont pas les ampoules (signalé dans les journaux, à nouveau à chaque changement
  du groupe : une ampoule de trop pourrait allumer une autre pièce, une ampoule absente
  resterait éteinte), quand une ampoule ne répond pas ou que les ampoules ne reçoivent pas
  toutes la même chose, quand le groupe n'a pas un des réglages demandés (une couleur, un
  blanc), ou si le groupe refuse l'ordre. `check-config` refuse un `group` qui n'est pas un id d'appareil, qui est une
  ampoule, qui sert à deux luminaires, ou un luminaire à groupe sans ampoules. Le groupe est
  un membre du luminaire : caché dans les pièces avec ses ampoules, et absent du détail
  « ampoule par ampoule ».

## `dehors` : la météo dehors, mesurée ou prévue, et le soleil (`crates/moli-outdoor`, #210, #258)

Pilote interne (pas de `[[driver]]`, l'id `dehors` est réservé). Il porte deux appareils :
`dehors:meteo`, dès que `moli.toml` déclare `[outdoor]`, et `dehors:soleil` (plus bas), dès
que la position de la maison est connue, `[outdoor]` ou pas. Sans `[outdoor]`, la page Dehors
lit `outdoor.weather` de `home.json` comme avant.

```toml
[outdoor]
forecast = ["meteo:…", "air:…"]  # un id ou une liste
forecast_stale_after = "1h"   # facultatif : 30 min par défaut

[[outdoor.station]]           # les stations, par ordre de préférence
device = "z2m:0x…"
stale_after = "15m"           # facultatif : 30 min par défaut

[[outdoor.station]]
device = "infoclimat:…"       # une station lente écrit sa propre durée
stale_after = "2h"
```

`[outdoor]` ne se cite jamais lui-même : un identifiant de l'instance `dehors` est refusé.

Il publie **un** appareil, `dehors:meteo`, en lecture seule (il n'accepte aucun ordre et n'en
transmet aucun). Ses `members` sont les sources.

- **Les sens** : `temperature`, `humidity`, `pressure`, `illuminance`, `wind_speed`,
  `wind_gust`, `wind_direction`, `rain_rate`, `rain_today`, `uv_index`, chacun sous la clé de
  son nom, s'il a au moins une source. Dans une source, le point retenu pour un sens est celui
  qui porte ce sens **et** le nom du sens (`temperature`), sinon le seul qui porte ce sens
  (`wind_gusts` d'Open-Meteo pour `wind_gust`). Plusieurs sans le bon nom (une température,
  une ressentie, un point de rosée) : la source ne donne pas ce sens, et le journal le dit.
- **Une unité par sens** : celle du sens (`Semantic::fixed_unit`), sinon celle de la première
  source qui le donne. Rien n'est converti : une source dans une autre unité est écartée pour
  ce sens, et le démarrage le dit. Les pilotes convertissent chez eux.
- **Le choix**, sens par sens : la mesure **fraîche** de la première station qui l'a, sinon
  la prévision fraîche, sinon la dernière valeur connue, quelle que soit sa source. Il y a donc
  une valeur dès qu'une source a parlé une fois. Frais = relevé depuis moins de `stale_after`.
- **L'âge** : la valeur garde l'heure du relevé de sa source, pas celle de la recopie ; la règle
  `stale` des automatismes marche telle quelle. Quand une source relit seulement la même valeur,
  l'heure avance à chaque relevé, sans ligne dans l'historique : comme pour tout appareil, le
  hub ne le dit qu'en `seen`, au plus toutes les 5 minutes (#230), et l'âge affiché reste juste
  à 5 minutes près. Une valeur recopiée dont le relevé est plus ancien (la dernière connue d'une
  autre source) est un changement : son âge recule.
- **La source** : `<clé>_source` (texte, lecture seule, sens `config`) porte l'identifiant de
  l'appareil source. Il ne change que quand la source change : son heure dit depuis quand cette
  source est retenue. `stations` et `forecast` (texte, sens `config`) listent les sources
  (ids séparés par des virgules) : la page Dehors s'en sert pour « mesuré » ou « prévu ».
- **Le max/min mesuré du jour** (#246) : avec une station qui mesure la température,
  `measured_max` et `measured_min` (sens `temperature`, même unité) donnent le plus haut et le plus
  bas **mesurés** depuis minuit, à l'heure de la maison (`[server] timezone`). Seulement ce que les
  stations ont mesuré, jamais la prévision : une station muette une partie du jour compte ce
  qu'elle a mesuré ; rien de mesuré depuis minuit, pas de valeur. La valeur garde l'heure du
  relevé qui l'a faite (« le minimum de 6 h 40 »). Au redémarrage, le pilote relit la journée dans
  l'historique avant de continuer. Les `today_max` / `today_min` de la prévision restent à part :
  le prévu dit ce qui vient, le mesuré ce qui a eu lieu. Exemple d'automatisme : « s'il a gelé
  cette nuit », `dehors:meteo/measured_min` `lt` 0.
- **Joignable** tant qu'une de ses sources l'est.
- **Rien à relire en boucle** : le pilote suit les changements de ses sources ; une horloge
  par minute fait seulement passer une source de fraîche à ancienne.

**Le repli vers la prévision est un choix, pas une sécurité.** Une prévision peut annoncer
20 km/h pendant une rafale à 70. Un automatisme qui protège quelque chose exige la mesure :

```json
{ "type": "if", "all": true, "rules": [
  { "kind": "state", "point": "dehors:meteo/wind_speed", "op": "gt", "value": 40 },
  { "kind": "state", "point": "dehors:meteo/wind_speed_source", "op": "eq", "value": "z2m:0x…" }
] }
```

Sans la seconde règle, la prévision suffit à relever le store ; avec, seule la station le fait.

### `dehors:soleil` : où est le soleil (#258)

Calculé **dans la maison**, sans Internet ni station, depuis la position de la maison
(`[automations] latitude/longitude`, ou celle choisie dans la conversation, suivie sans
redémarrage). Mêmes formules que le lever et le coucher des automatismes (`moli_core::sun`,
approximation NOAA) : « soleil levé » et l'élévation ne se contredisent jamais. Sans position
(et dans la maison de démo), pas d'appareil ; une position retirée le retire.

| Point | Valeur |
|---|---|
| `elevation` | hauteur du centre du soleil au-dessus de l'horizon, en degrés (-90 à 90, négative la nuit) |
| `azimuth` | direction du soleil, en degrés, dans le sens des aiguilles d'une montre depuis le nord (90 = est, 180 = sud) |

- Lecture seule, sens `other`, unité `°`.
- **Recalculé chaque minute, publié par pas de 0,5°** : à midi, l'élévation monte d'environ
  0,25° par minute, et le calcul est juste à environ 0,5° près (vérifié contre la formule de
  l'*Astronomical Almanac* toute l'année, dans les deux hémisphères). L'historique prend donc
  une ligne toutes les quelques minutes, pas à chaque minute.
- **Élévation géométrique** (sans la réfraction de l'air) : au lever et au coucher calculés,
  elle vaut environ -0,83° (le bord haut du disque à l'horizon, réfraction comprise). Elle passe
  donc 0° quelques minutes après le lever et avant le coucher.
- Exemple d'automatisme : « allumer dehors quand le soleil passe sous 5° »,
  `when_threshold` sur `dehors:soleil/elevation` avec `below` 5 ; « le soleil est à l'ouest »,
  `dehors:soleil/azimuth` `gt` 225.

#### Le soleil sur chaque façade (`[sun]`)

Pour fermer un volet quand le soleil tape sur sa baie, `moli.toml` déclare les façades.
Plusieurs baies orientées pareil partagent la même façade.

```toml
[sun]
enter = 62            # facultatif : 62° par défaut, pour toutes les façades
exit = 75             # facultatif : 75° par défaut

[[sun.facade]]
id = "sud"            # lettres minuscules, chiffres et _, unique
name = "Façade sud"   # facultatif : l'id sinon
azimuth = 180         # la direction vers laquelle regarde la façade (0 = nord, 90 = est)

[[sun.facade]]
id = "ouest"
azimuth = 270
enter = 55            # une façade peut avoir ses propres seuils
min_elevation = 8     # facultatif (0° par défaut) : une haie masque le soleil bas
```

Pour chaque façade, `dehors:soleil` ajoute deux points, en lecture seule :

| Point | Valeur |
|---|---|
| `<id>_incidence` | l'angle entre le soleil et la perpendiculaire de la façade, en degrés : 0 = pile en face, 90 = rasant, au-delà = derrière la façade (publié par pas de 0,5°) |
| `<id>_sun` | vrai quand le soleil tape sur la façade |

Un point `facades` (texte, sens `config`) donne aussi le nom de chaque façade, une par ligne
(`sud=Façade sud`), pour la page Dehors.

![L'incidence du soleil sur une baie, vue de dessus](../images/soleil-incidence.svg)

- **L'incidence** vaut `acos(cos(élévation) × cos(azimut du soleil − azimut de la façade))`.
  Par m² de vitrage, le rayonnement direct reçu suit le cosinus de l'incidence : environ
  47 % de ce qu'il serait en face à 62°, 26 % à 75°. Le verre en réfléchit aussi davantage
  quand l'incidence est grande.
- **`<id>_sun` a une hystérésis.** Il devient vrai quand l'incidence passe **sous** `enter`
  (et que le soleil est au-dessus de `min_elevation`), et redevient faux quand elle repasse
  **au-dessus** de `exit`, ou quand le soleil descend sous `min_elevation`. Entre les deux,
  il ne change pas : un volet ne fait pas d'allers-retours quand le soleil hésite autour d'un
  seuil. `exit` doit donc être plus grand que `enter`, et le démarrage refuse l'inverse : avec
  `exit` plus petit, une incidence entre les deux serait à la fois « tape » et « ne tape plus ».
- Les seuils se règlent par façade : une grande baie plein ouest peut entrer plus tôt
  (`enter = 70`) sans toucher aux autres.
- Exemple d'automatisme : « fermer le volet du salon quand le soleil tape au sud et qu'il fait
  plus de 24 °C dedans », `when_state` sur `dehors:soleil/sud_sun` avec `to` `true`, puis un
  `if` avec une règle d'état sur la température de la pièce ; « rouvrir quand le soleil a quitté
  la façade », `when_state` sur `dehors:soleil/sud_sun` avec `to` `false`.

![L'incidence d'une baie sur une journée, et quand le soleil tape](../images/soleil-hysteresis.svg)

Au démarrage, `[sun]` est vérifié : au moins une façade, des `id` simples et uniques,
`azimuth` dans 0..360, `enter` dans 0..90, `exit` dans 0..=90 et plus grand que `enter`,
`min_elevation` dans 0..90.

## `pushover` : notifications sur les téléphones par Pushover (`crates/moli-pushover`)

- **Couvre** : les notifications de Moli sur les téléphones (Android, iOS, bureau) par l'appli Pushover, sans appli Moli, sans appairage ni accès entrant : un appel HTTPS sortant vers `api.pushover.net`.
- **Config** : `kind = "pushover"`, options facultatives `devices` (noms des appareils Pushover, 10 au plus ; tous ceux du compte si vide), `priority` (-2 à 1, 0 par défaut), `sound`, `per_minute` (1 à 30, 5 par défaut), `per_hour` (`per_minute` à 600, 30 par défaut). Secrets `token` (jeton de l'application) et `user` (clé de l'utilisateur ou du groupe), 30 lettres et chiffres chacun.
- **Points** : `push` (texte, écriture : « Titre\nMessage », ou une seule ligne titrée « Moli »), `remaining` (messages restants du mois).
- **Identité** : un appareil `pushover` par instance. Le point `push` le range avec les téléphones de l'appli Moli : canal `telephone` des automatismes, rappels de l'assistant.
- **Pièges** : clés et appareils vérifiés au démarrage (`users/validate.json`) ; un refus arrête le pilote. Plafond d'envois par instance, au-delà le message est refusé et journalisé. Un 4xx pendant les envois les arrête jusqu'au redémarrage (Pushover bloque une adresse qui insiste), un 429 jusqu'à la remise à zéro du quota ; réseau et 5xx ne font échouer que le message. Pas de HTML (`html=0`) ni d'URL ; l'image d'une caméra jointe par un automatisme part en `attachment` (`multipart`, 5 Mo au plus, sinon texte seul) ; titre coupé à 250 caractères, message à 1 024. Les clés ne sont jamais dans une erreur ni dans le `Debug`.
- **Tests** : `src/api.rs` et `src/lib.rs` sur un faux Pushover scripté : envoi et options, image jointe (formulaire, trop grande, pas une image), encodage, coupure, plafond, clés refusées, appareils inconnus, quota épuisé puis reprise, pannes.

## `presence` : qui est à la maison (`crates/moli-presence`)

- **Couvre** : la présence de chaque personne d'après le Wi-Fi de son téléphone, en local
  (sans appli ni cloud), comme les trackers `ping`/`nmap` de HA.
- **Protocole** : toutes les `every` s (60), un datagramme UDP vers chaque adresse du réseau
  (`network`, /24 à /30), sur le port 9 et sur le port Bonjour (5353, auquel un iPhone en
  veille répond encore), puis lecture de `/proc/net/arp` (table des voisins de l'hôte :
  Moli est en réseau `host`) ; présent dès qu'une adresse Wi-Fi de la personne répond, absent
  après `away_after` min (10) sans signe. Rien n'est déclaré absent pendant ce délai au
  démarrage.
- **Configuration** : `[[driver.options.person]]` avec `id`, `name`, `macs` (adresses Wi-Fi
  des téléphones ; iPhone : adresse privée « Fixe » pour le réseau de la maison).
- **Points** : `home` (binaire, sémantique occupation), lecture seule.
- **Le réseau a le dernier mot** : quand l'`id` d'une personne est aussi celui d'une personne
  du carnet (`personnes:<id>`), `personnes:<id>/home` est vrai tant que ce pilote la voit sur le
  réseau, quoi que dise la dernière position d'un téléphone muet (en veille, il n'envoie plus
  rien mais reste sur le Wi-Fi). Absente seulement quand ses téléphones le disent **et** que le
  réseau ne la voit plus. Le point `personnes:<id>/source` dit ce qui a décidé (`wifi` ou
  `telephone`).
- **Machines** : `[[driver.options.machine]]` avec `id`, `name`, `ip` (sur le réseau déclaré) : appareil « Machine » (`description` = son adresse), point `online` (allumée tant qu'elle répond, éteinte après deux relevés sans réponse). C'est l'équivalent de l'intégration `ping` de HA pour un ordinateur.

## `esphome` : satellites vocaux et appareils ESPHome (`crates/moli-esphome`)

- **Couvre** : les appareils ESPHome. Les satellites vocaux (Home Assistant Voice Preview
  Edition, ou un ESP32-S3 monté à la main) : le mot de réveil, la conversation, la voix. Les
  autres (prise mesurée, lecteur de compteur P1, pompe à chaleur…) : leurs capteurs, capteurs
  binaires, capteurs texte, interrupteurs, nombres (consignes) et listes de choix (modes).
- **Protocole** : l'API native d'ESPHome, TCP **6053**, chiffrée par **Noise** — écrite depuis la
  spécification, **sans bibliothèque ESPHome** (`noise.rs`, `frame.rs`, `api.rs` ; identifiants et
  numéros de champs de `api.proto`, ESPHome 2026.3, version d'API 1.14). Une connexion tenue
  ouverte, ping toutes les 20 s, silence de 90 s = connexion morte ; l'appareil redémarre après
  15 min sans aucun client.
- **Configuration** : `host`, et **`media_base` sans laquelle il n'y a pas de voix** : l'appareil
  va chercher lui-même le WAV que Moli publie. Le détail (firmware compris) est dans
  [satellite-vocal.md](satellite-vocal.md).
- **Secrets** : `api_key` (base64 : la clé `api: encryption:` du firmware). Un appareil **sans**
  clé en reçoit une de Moli — si `mac` correspond, et seulement s'il n'en tient aucune déjà.
- **Points** : un satellite (l'appareil annonce une voix ou un `media_player`) : `state`
  (`idle`, `listening`, `thinking`, `speaking`), `volume` et `muted` (le `media_player` de
  l'appareil), `wake_word`, `say` (texte, 500 caractères). Tout autre appareil : un point par
  entité, de clé l'`object_id` de l'entité (sinon son nom), réduit en clé : minuscules, accents
  repliés, tout autre caractère (`-`, espace, `__`…) devient un seul `_`. Deux types qui
  partagent une clé : le premier de capteur, capteur binaire, capteur texte, interrupteur,
  nombre, liste de choix la garde, les autres prennent leur type en suffixe (`<clé>_switch`,
  `_number`, `_select`), quel que soit l'ordre de la liste. Les interrupteurs s'écrivent
  (`OnOff`) ; les nombres (`number` : bornes et pas de l'appareil, unité) et les listes de choix
  (`select` : une énumération des options de l'appareil ; une liste vide n'a pas de point)
  s'écrivent aussi, en réglages (`Config`) ; le reste se lit. Les réglages de l'appareil
  (catégorie `config` : `restart`, `safe_mode`, `factory_reset`…), ses diagnostics (catégorie
  `diagnostic` : Wi-Fi, uptime, adresse…) et les entités cachées par défaut sont laissés de
  côté ; au-delà de 500 entités, la connexion est refusée. Une valeur arrive telle quelle (les
  décimales annoncées ne sont qu'une indication d'affichage), sauf un capteur en `kW`, qui
  devient des `W` arrondis aux décimales annoncées moins trois ; une valeur absente
  (`missing_state`, `NaN`) n'est pas publiée.
- **Identité** : la MAC de l'appareil (`ctx.device_id(&hello.mac)`).
- **Pièges** : ⚠️ l'assistant vocal d'ESPHome n'accepte **qu'un client**, et Home Assistant s'y
  abonne dès qu'il gère l'appareil : si les deux sont branchés, **HA gagne et Moli se tait sans
  le dire**. Un seul `media_player` (le pilote retient le dernier annoncé). Les états, eux, vont à
  chaque client : une prise ou un P1 se lit dans Moli et dans Home Assistant à la fois, ce qui
  permet une migration progressive.
- **Tests** : `src/lib.rs` (un appareil qui parle en clair ne remplace jamais la clé que Moli
  tient ; provisionnement borné par la MAC ; un point par entité, kW → W, diagnostics écartés),
  `src/api.rs` (numéros de champs des listes et des états).

## `solarman` : onduleurs derrière un enregistreur Solarman (`crates/moli-solarman`)

- **Couvre** : les micro-onduleurs Deye (`model = "deye"`, par défaut) et les onduleurs string
  Solis S6-GR1P (`model = "solis"`) derrière leur enregistreur Wi-Fi. **Lecture seule** : seules
  les fonctions Modbus de lecture 0x03 (registres de maintien, Deye) et 0x04 (registres d'entrée,
  Solis) sont envoyées.
- **Écrits d'après une carte publique, jamais vus sur un vrai onduleur** : les micro-onduleurs
  TSUN TITAN (`model = "tsun-titan"`, TSOL-MP3000 et MP2250) et GEN4 (`model = "tsun-gen4"`,
  TSOL-MX dont le MX3000D), les ZCS Azzurro 1PH TL-V3 (`model = "zcs-tl"`) et HYD-ZSS-HP
  (`model = "zcs-hyd"`, hybride : batterie, réseau et consommation en lecture). Leurs fixtures
  sont des trames construites à la main à partir de la carte. Une famille de plus = une
  implémentation de `regs::Map` (blocs à lire, appareil, valeurs), lue par `run_map`.
- **Trame native TSUN** (`v5::native_request`, `native_parse`) : les TITAN ne parlent pas Modbus
  RTU dans l'enveloppe V5 mais une trame à eux (codes de lecture 0xA1 à 0xA4, mots octet faible
  en premier, CRC octet fort en premier, réponse précédée de `7E`), décrite par tsun-gen3-proxy
  sur le port local 8899 et jamais essayée par ce pilote.
- **Transport** : TCP 8899, une connexion par lecture. `transport = "v5"` (par défaut) : trame
  Modbus RTU dans l'enveloppe V5 de l'enregistreur, numéro de série obligatoire.
  `transport = "modbus_tcp"` : Modbus TCP nu (en-tête MBAP), pour les clés qui ne parlent pas V5
  (une clé Solis en est) ; ces clés ne servent qu'un client à la fois.
- **Configuration** : `host`, `serial` (V5), `slave` (1), `model`, `transport`, `timezone`.
- **Registres** : cartes de ha-solarman (MIT, voir `NOTICE`) : `deye_micro.yaml`,
  `solis_s6-gr1p.yaml`, et pour ZCS `sofar_string.yaml` (1PH TL-V3, 0x0000 à 0x001C) et
  `sofar_g3.yaml` (HYD-ZSS-HP, cinq blocs de 0x0404 à 0x069B). Solis : registres 3004 à 3043 en
  deux blocs. TSUN : cartes de tsun-gen3-proxy (BSD-3-Clause, voir `NOTICE`), TITAN 3000, 3600 et
  3800, GEN4 0x1100, 0x1200 et 0x1300 ; le nombre d'entrées vient du bloc d'identité (6 tant
  qu'il n'a pas répondu). Rien n'est repris de l'intégration tsun-local (GPL-3.0).
- **Compteurs** : la production totale (`energy`) ne recule jamais, et un compteur qui saute plus
  loin que ce que l'onduleur a pu produire depuis la lecture précédente est écarté. Solis : le
  total à vie de l'onduleur est en kWh entiers ; Moli le complète au dixième avec le compteur du
  jour. Une lecture tout à zéro ne publie pas de total. Les valeurs hors de ce que l'onduleur
  peut lire (puissance, tensions, courants, fréquence, température) sont écartées.
- **La nuit** : l'onduleur dort et l'enregistreur avec lui : l'appareil passe hors ligne sans
  avertissement.
- **Tests** : `src/v5.rs` (trames V5, Modbus TCP et natives TSUN, trame courte refusée),
  `src/deye.rs`, `src/solis.rs` (valeurs comparées à Home Assistant au même instant, compteurs),
  `src/tsun.rs` et `src/zcs.rs` (trames construites à la main : la carte est lue comme elle est
  écrite, rien de plus ; une seule réponse réelle, d'un TITAN, publiée par tsun-gen3-proxy),
  `src/lib.rs` (noms des modèles, lectures seules).

## `jackery` : batteries Jackery HomePower / SolarVault (`crates/moli-jackery`)

- **Couvre** : la batterie, par son lien MQTT local. Elle est un client MQTT : on lui donne
  un broker de la maison dans l'appli Jackery, Moli se connecte au même broker.
- **Transport** : MQTT (rumqttc). Questions sur `<préfixe>/device/<série>/action` (un tour
  toutes les 30 s, un message par seconde : flux `105`, état et réglages `2`), réponses sur
  `…/status` et `…/event`. Le jeton de l'appli (secret `token`) accompagne chaque question.
- **Points** : `battery` (%), `charge_power`, `discharge_power`, `solar_power`, `grid_power`
  (signé, absent si la batterie ne voit plus son compteur), `home_power` (W), `status`,
  `reserve` (%), `charge_limit` (%), `max_output_power` (W), `temperature`, `signal`, `packs`.
- **Écrit** : `reserve` seulement (5 à 49 %, bornes de la batterie posées sur le point). Un
  ordre pour la valeur déjà annoncée ne part pas ; les réglages sont relus juste après.
  Batterie muette ou broker absent : l'ordre est refusé, rien n'attend dans une file.
- **Silences** : au repos la batterie quitte le broker pendant des minutes et revient seule.
  Hors ligne après 100 s sans réponse, dernières valeurs gardées, aucune relance. La mesure du
  réseau se lit de préférence sur le compteur lui-même (profil `jackery-meter`).
- **Pas encore** : prises et compteurs rattachés, limite de charge et puissance de sortie en
  écriture, veille automatique, détail par batterie. Aucune charge forcée.
- **Tests** : `wire.rs` (trois réponses réelles rejouées, injection négative, compteur perdu,
  état inconnu, forme des questions et de l'ordre), `lib.rs` (écriture seulement si la valeur
  change, plancher, segments de sujet, configuration).

## `kasa` : prises TP-Link Kasa, protocole local historique (`crates/moli-kasa`)

- **Couvre** : les prises Kasa qui parlent encore le protocole local d'origine (HS100, HS110…),
  d'abord une HS110 matériel 1.0 (prise avec mesure). Les firmwares récents en KLAP (port 80)
  relèvent de `tapo`.
- **Protocole** : JSON sur TCP **9999**, chaque message chiffré par XOR à clé glissante (171),
  précédé de sa longueur (4 octets gros-boutiens) ; une connexion par requête. Aucun compte.
- **Configuration** : `host`, `port` (9999), `poll_seconds` (10, de 2 à 3600).
- **Points** : `on` (relais, la même clé que `tapo`, `shelly` et `melcloud`) et `led` (voyant)
  écrits par `set_relay_state` / `set_led_off` (le code d'erreur de la prise est vérifié) ; avec
  mesure (`feature` contient `ENE`) : `power` W, `voltage` V, `current` A, `energy` kWh (compteur
  à vie). Matériel 1 en W/V/A/kWh (essayé sur une HS110 1.0) ; matériel 2 en mW/mV/mA/Wh, lu
  d'après sa description, **non essayé**. Une mesure qui ne répond pas ne rend pas la prise
  indisponible.
- **Identité** : la MAC de la prise, réduite à ses 12 chiffres hexadécimaux (toute autre forme
  est refusée).
- **Tests** : `src/lib.rs` (chiffrement XOR aller-retour, `get_sysinfo`, les deux générations de
  mesure, période refusée), fixtures anonymisées de `integrations/kasa/fixtures/`.
- **Vérifié sur du vrai matériel** : HS110(EU) matériel 1.0, firmware 1.2.6 : lecture (relais,
  voyant, puissance, tension, courant, énergie), voyant allumé puis éteint, relais allumé (la
  charge mesurée à 2,2 kW) puis éteint, depuis Moli. Matériel 2 : pas encore.

## `recycleapp` : collectes de déchets (`crates/moli-recycleapp`)

- **Couvre** : le calendrier des collectes d'une adresse belge, d'après RecycleApp (Fost Plus).
- **Protocole** : l'API web publique de recycleapp.be (`api.fostplus.be/recyclecms/public/v1`,
  adresse lue dans `www.recycleapp.be/config/app.settings.json`, en-tête `x-consumer:
  recycleapp.be`), sans compte. Code postal → `zipcodes?q=`, rue → `POST streets?q=&zipcodes=`,
  puis `collections?zipcodeId=&streetId=&houseNumber=&fromDate=&untilDate=` (8 semaines).
- **Configuration** : `zipcode` (4 chiffres), `street`, `house_number` ; `language` (`fr`),
  `timezone` (`Europe/Brussels`).
- **Points** : par type connu (identifiant du logo de la fraction), `<type>` = prochaine date
  (`AAAA-MM-JJ`) et `<type>_days` = jours d'ici là ; `today`, `tomorrow` = ce qui est collecté
  (noms, ou vide). Une collecte remplacée (`exception.replacedBy`) est écartée.
- **Rythme** : calendrier toutes les 6 h, jours recomptés toutes les 15 min.
- **Tests** : `src/model.rs` (adresse, prochaine collecte par type, collecte remplacée, type
  inconnu, nom manquant dans la langue), `src/lib.rs` (adresse vérifiée, requêtes encodées).

## `calendar` : les jours et les calendriers de la maison (`crates/moli-calendar`)

- **Couvre** : le genre du jour (week-end, jours fériés français) et des calendriers iCalendar
  déposés dans le dossier `data`, pour les automatismes qui ne tournent pas pareil un jour calme
  (annonces plus tard le matin, programme de chauffage…), et la page « Calendrier » du tableau
  de bord. Rien ne sort de la maison ; un calendrier en ligne est seulement lu.
- **Jours fériés** (`src/holidays.rs`) : calculés sur place. Les 11 jours fériés nationaux, dont
  le lundi de Pâques, l'Ascension et le lundi de Pentecôte (Pâques par l'algorithme anonyme
  grégorien de Meeus) ; avec `alsace_moselle`, le Vendredi saint et la Saint-Étienne.
- **Calendriers** (`src/ics.rs`) : un fichier `.ics` par calendrier (RFC 5545), lu à la journée.
  `VEVENT` seulement (`VTIMEZONE`, `VALARM`… sautés) ; `SUMMARY`, `DTSTART` (date, heure UTC,
  `TZID` ou flottante, lue dans `timezone`), `DTEND` ou `DURATION`, `STATUS:CANCELLED` écarté ;
  lignes repliées recollées, texte déséchappé. Un événement compte pour chaque jour local qu'il
  touche (fin exclue ; un événement qui finit à minuit ne déborde pas sur le lendemain ; une fin
  égale au début compte pour ce jour, comme le pont de l'Ascension 2027 du calendrier scolaire).
  Répétition : `RRULE:FREQ=YEARLY` (`INTERVAL`, `COUNT`, `UNTIL`) ; toute autre règle n'est pas
  suivie (l'événement compte une fois, compté dans le journal `calendar read … unrepeated`).
- **Configuration** : `alsace_moselle` (`false`), `timezone` (`Europe/Paris`), et des
  `[[driver.options.calendar]]` : `id` (minuscules, chiffres, `_`, `-` ; pas `days`), `name`,
  `file` (chemin relatif au dossier `data`, sans `..` : un fichier hors du dossier est refusé
  avec les options ; par défaut `calendars/<id>.ics`), `quiet` (`false`), `online` (`false`),
  `color` (`#rrggbb`, facultative) ; `school_holidays_quiet` (`false`).
- **Carnet de la famille** (`src/famille.rs`) : `famille.json` du dossier `data`, lu seulement
  (jamais écrit), relu quand sa date ou sa taille change. Ses événements `quiet` (`day` à `last`
  inclus) comptent dans `quiet_day` comme ceux d'un calendrier `quiet` ; pas de carnet : aucun.
  Avec `school_holidays_quiet`, les vacances de `school_zone` aussi, lues dans la copie
  `vacances-scolaires-<zone>.ics` écrite à côté par `GET /api/famille/vacances` (« enseignant »
  écarté) ; copie absente : avertissement, et un jour ouvré reste inconnu. Carnet illisible :
  avertissement, ce qui était lu reste compté.
- **Calendriers en ligne** (`src/online.rs`) : `online = true` ; l'adresse secrète iCal est le
  secret `url_<id>` de l'instance, donné par une personne de la maison dans Système › Calendrier
  (`PUT /api/calendars/online`, `humain`, gardée à la maison ; 2048 caractères au plus ;
  `webcal://` lu `https://`). Relue toutes les **10 minutes**, **2 minutes** après un échec ;
  4 redirections au plus, jamais de `https` vers `http` ; la réponse doit être un `VCALENDAR` ;
  écrite d'un coup (`.part` puis renommage) dans `file`. Adresse absente ou agenda injoignable :
  avertissement du pilote, sans jamais l'adresse ; le fichier déjà reçu reste lu.
- **Points** (lecture seule). Appareil `<instance>:days` (« Jours ») : `weekend`, `holiday`,
  `holiday_name` (traduit, vide sinon), `workday` (ni week-end ni férié), `quiet_day` (week-end,
  férié, ou un événement aujourd'hui dans un calendrier `quiet` ; `null` un jour ouvré tant
  qu'un calendrier `quiet` n'a jamais été lu). Un appareil `<instance>:<id>` par calendrier :
  `on`, `event` (noms du jour), `next` (`AAAA-MM-JJ`), `next_event`, `next_days`.
- **Rythme** : points recalculés chaque minute (ils changent à minuit) ; chaque fichier relu
  quand sa date ou sa taille change. Absent ou illisible : avertissement du pilote ; un
  calendrier jamais lu est hors ligne, un calendrier déjà lu garde ses événements.
- **Les mois à venir** (`src/upcoming.rs`) : pour `GET /api/calendars` et la carte « Calendrier »
  de Système, chaque calendrier relu à la demande dans les mêmes fichiers que le pilote : ses
  événements des **12 mois** à venir (un événement commencé avant aujourd'hui et pas fini y est ;
  une répétition annuelle y revient), **200** au plus par calendrier (`more` au-delà), du premier
  au dernier jour inclus ; et les jours fériés de la même période. Un fichier absent ou trop gros
  est dit (`read: false`, `problem`), sans empêcher les autres.
- **L'agenda** (`src/agenda.rs`) : pour `GET /api/agenda?from=AAAA-MM-JJ&days=n` (7 par défaut,
  **62** au plus) et la page « Calendrier ». Les événements à l'heure, dans le fuseau de la
  maison (`AAAA-MM-JJTHH:MM` ; à la journée `AAAA-MM-JJ`, fin exclue), **1500** au plus
  (`more`). Répétitions suivies : `FREQ` `DAILY`, `WEEKLY`, `MONTHLY`, `YEARLY` avec `INTERVAL`,
  `COUNT`, `UNTIL`, `BYDAY` (rangé ou non), `BYMONTHDAY`, `BYMONTH`, `WKST` ; `EXDATE` ; les
  occurrences déplacées ou annulées par `RECURRENCE-ID` (même `UID`). Une autre règle
  (`BYSETPOS`…) : l'événement compte une fois (`unrepeated`). 12 000 pas de répétition au plus.
- **Tests** : `src/holidays.rs` (Pâques, jours de l'année, Alsace-Moselle), `src/ics.rs`
  (calendrier scolaire réel, heures et fuseaux, durées, répétition annuelle, règle non suivie,
  événement annulé, alarme imbriquée, ligne repliée, fichier quelconque), `src/lib.rs` (options,
  chemins hors du dossier `data`, genre du jour, jour calme), `src/upcoming.rs` (mois à venir,
  événement commencé, répétition, borne de 200, fichier illisible, lecture dans `data`),
  `src/agenda.rs` (règles hebdomadaires et mensuelles, exceptions, occurrences déplacées,
  fuseaux, bornes), `src/online.rs` (serveur local : réponse, redirection, refus, écriture).

## `engie` : compte ENGIE Belgique (`crates/moli-engie`)

- **Couvre** : un compte client ENGIE Belgique : prix du contrat, pics du tarif capacitaire,
  véhicules de la recharge intelligente ENGIE.
- **Protocole** : l'API de l'appli ENGIE Smart (`api.engie.be`, HTTPS, jeton Bearer), non
  officielle. Connexion OAuth 2 + PKCE sur `account.engie.be` : la personne se connecte sur la vraie
  page (mot de passe et code SMS/e-mail chez ENGIE) et colle l'adresse de fin
  (`be.engie.smart://login-callback/…?code=…`) dans la carte du tableau de bord (point `sign_in`).
  Le jeton de rafraîchissement **tourne** à chaque usage : le nouveau est rangé aussitôt.
- **Configuration** : rien d'obligatoire ; `language` (page de connexion, `fr`), `timezone`
  (`Europe/Brussels` : jours et mois des pics, heures de départ lues et écrites dans ce fuseau), `vehicles` (les véhicules suivis,
  par nom ou numéro ; vide : tous ; les autres ne sont jamais lus et leur appareil est retiré).
- **Secrets** : `refresh_token`, posé par la connexion, jamais tapé.
- **Points** : compte : `status`, `sign_in_url`, `sign_in`, `reward_balance` (solde de
  récompenses disponible), `reward_payout_threshold`. Contrat : un prix par énergie, sens et
  plage de la période en cours (`electricity_offtake_peak`… €/kWh TVA comprise ; la plage mêlée
  `EN` est écartée, comme dans Home Assistant), `peak_month_kw`, `peak_month_at`,
  `peak_today_kw`, `peak_previous_month_kw`. Véhicule : `soc`, `range_km`, `charge_power_kw`,
  `charge_status`, `plugged`, `reachable`, `departure`, `target_level`, `direct` (les trois
  derniers s'écrivent), `session_kwh`, `session_cost`, `session_reward`, `session_outcome`,
  `reward_month`, `reward_total`. Unités données telles quelles (`€/kWh`, `kW`, `€`) : jamais
  confondues avec la puissance ou l'énergie de la maison.
- **Rythme** : véhicules toutes les 5 min ; prix, pics et gains du mois toutes les heures ;
  gains des mois d'avant une fois par jour. En panne, un essai après 1 min, puis deux fois plus
  tard à chaque fois, jusqu'à 30 min. Le pilote attend une personne (`wait_for`) tant que le
  compte n'est pas connecté. Un 403 laisse de côté la seule ressource refusée (dit une fois) ;
  seul un 401 après renouvellement redemande une connexion.
- **Pièges** : ⚠️ une connexion avec le même compte dans l'appli ou sur engie.be révoque la
  session de Moli (`status = sign_in` à nouveau). Une écriture renvoie les trois réglages de la
  session (départ, objectif, `direct`) : ENGIE les veut ensemble. Départ à 7 jours au plus.
- **Tests** : `src/auth.rs` (page PKCE, adresse collée vérifiée par son `state`, réponses du jeton),
  `src/model.rs` (fixtures fictives de `integrations/engie/fixtures/`), `src/lib.rs` (heures de
  départ, jours et mois dans le fuseau du compte).

## `navimow` : tondeuses robots Segway Navimow, par le cloud (`crates/moli-navimow`)

- **Couvre** : les tondeuses du compte, leur état (`vehicleState` : tond, à la base, en pause, retour,
  soulevée…) et leur batterie ; cinq ordres (tondre, arrêter, pause, reprendre, retour à la base),
  en commande de machine (`control`).
- **Protocole** : l'API Smart Home que Segway ouvre à son intégration Home Assistant officielle,
  relue toutes les 30 s (`poll_secs`) et 4 s après un ordre. Connexion depuis Système → Compte
  Navimow (le mot de passe reste chez Navimow), session et jeton de renouvellement dans le coffre.
- **Configuration** et détails : `integrations/navimow/README.md`.

## `victron` : Victron Energy, par le MQTT local d'un GX (`crates/moli-victron`)

- **Couvre** : un appareil par service du GX (Cerbo GX, Venus OS) : batterie, régulateur
  solaire, onduleur-chargeur, borne EVCS, compteur réseau, onduleur PV, système, réglages ESS.
- **Protocole** : le broker MQTT du GX (« MQTT on LAN »), `N/<portail>/…` en lecture,
  keepalive toutes les 30 s, écritures sur `W/…` relues une par une. Le GX qui revient après
  une coupure rend ses appareils disponibles.
- **Écritures** (toutes `control` : l'ordre d'un agent attend un humain ; le tableau de bord et
  un automatisme validé écrivent tout de suite ; `[[guard.code_each_time]]` pour le code à chaque
  fois) : borne (charge autorisée, mode, courant 6 à 32 A par ampère, jamais au-dessus de son
  `MaxCurrent`) ; charge minimale de l'ESS (10 à 100 %, par 5). Mode de l'onduleur en lecture
  seule. Jamais une protection.
- **Réseau** : MQTT en clair, sans mot de passe ni TLS ; instances numériques, 64 appareils au
  plus ; `portal_id` en lettres et chiffres.
- **Configuration** et détails : `integrations/victron/README.md`.

## `vicare` : pompes à chaleur et chaudières Viessmann (`crates/moli-vicare`)

- **Couvre** : un appareil Viessmann relié par sa passerelle Wi-Fi (Vitoconnect) : la PAC
  (températures, compresseur, COP, eau chaude) et un appareil par circuit de chauffage (mode,
  programme, consignes, pompe). Une page **Chauffage** apparaît dans le tableau de bord dès qu'un
  tel appareil existe ; ces appareils n'ont **pas** de carte dans une pièce, ils vivent sur cette page.
- **Protocole** : le cloud Viessmann (`api.` et `iam.viessmann-climatesolutions.com`, deux hôtes
  écrits en dur, HTTPS seulement). L'API est celle que Viessmann documente ; la connexion **sans
  navigateur** (e-mail et mot de passe en Basic sur `/authorize`, puis code PKCE) est celle de
  l'appli ViCare et **n'est pas le parcours documenté** par Viessmann : elle peut changer sans
  préavis. Pas de double authentification, pas de compte Google ou Apple.
- **Configuration** : `installation` (numéro, seulement s'il y en a plusieurs), `redirect_uri`
  (seulement pour une clé d'API qui en déclare une autre).
- **Secrets** : `client_id` (clé d'API du portail développeur, client public), `username`,
  `password`. Voir `integrations/vicare/onboarding.md`.
- **Rythme** : une lecture toutes les 2 min 30 (le cloud limite à environ 1 450 appels par jour et
  120 par 10 minutes). Un refus pour quota, en lecture comme sur un ordre, suspend les appels
  jusqu'à l'heure de reprise donnée par le cloud.
- **Identifiants refusés** : le pilote attend une personne (`wait_for`) et **ne réessaie pas** :
  corriger le secret puis redémarrer Moli (retenter un mauvais mot de passe ferait bloquer le
  compte). Une coupure réseau, elle, ne refait jamais une connexion par mot de passe : le jeton
  de rafraîchissement est gardé pour l'essai suivant.
- **Commandes** : mode du circuit, consignes confort / normale / réduite, consignes d'eau chaude,
  charge unique. Les bornes viennent des commandes du cloud ; sans bornes, le point reste en
  lecture seule. Un mode, une phase ou un programme que Moli ne connaît pas s'affiche avec son
  identifiant brut.
- **Tests** : `src/model.rs` (fixtures anonymisées de `integrations/vicare/fixtures/`), `src/lib.rs`
  (PKCE, attente du quota).

## `synology` : NAS Synology, DSM (`crates/moli-synology`)

- **Couvre** : l'état d'un NAS (température, processeur, mémoire, durée d'allumage), un appareil par
  volume (occupation, espace libre), par disque (température, état, SMART, secteurs, usure), l'onduleur
  branché au NAS (s'il est activé) et une tâche Hyper Backup chacune (dernier résultat). Chaque partie qui peut aller mal
  porte `problem` (binaire, sens `alert`) et `detail` (texte). Ordres du NAS : `wake`, `shutdown`, `reboot`.
- **Protocole** : l'API web de DSM, **HTTPS seulement** (5001), certificat **épinglé au premier contact**
  (`PinnedHttps`, empreinte sous `cert`, avant l'envoi du mot de passe). POST de formulaire pour tout : ni mot
  de passe ni jeton de session dans une adresse. Une session ; perdue (106, 107, 119), elle est rouverte et l'appel renvoyé **une fois**
  (DSM n'a alors rien exécuté).
- **Configuration** : `host`, `port` (5001), `poll_secs` (60, de 5 à 3600), `mac` (pour `wake` ; apprise dans la
  table de voisins si `host` est une IPv4 locale).
- **Secrets** : `username`, `password` (compte DSM dédié, sans double authentification ; administrateur si l'on
  veut `shutdown` et `reboot`). Voir `integrations/synology/onboarding.md`.
- **Dashboard** : chaque partie qui a `problem` apparaît seule dans **Parc**. La page **Infra** montre une carte « NAS » (`web/src/maison/ui/infra/NasCard.svelte`, parts regroupées par instance dans `lib/nas.js`) : charge, mémoire, température, volumes, disques, onduleur, sauvegardes ; ses problèmes entrent dans le bandeau « à voir ». Elle ne porte aucun bouton : `control` passe par l'API et les automatismes.
- **Un NAS qui dort est normal** : l'appareil `nas` est publié dès le démarrage et ne disparaît pas ; l'échec d'une
  lecture est une **valeur** (`up` faux, mesures inconnues, autres appareils hors ligne), pas un échec du pilote,
  qui viderait la file d'ordres et emporterait `wake`. Un compte sans droit sur une partie (code 105) perd cette partie.
- **Ordres** (sens `control`) : `wake` (paquet Wake-on-LAN, `moli_net::wol`, seulement proposé si la MAC est connue),
  `shutdown` et `reboot` (`SYNO.Core.System`, `force=false`, **exécutés au plus une fois** : renvoyés seulement
  si DSM répond « session perdue »).
- **Connexion refusée** : avertissement (`warn`), NAS « éteint », ordres refusés, **un seul nouvel essai par pause,
  de plus en plus longue** (15 min, 30, 60, puis 2 h ; `retry_after` : DSM refuse aussi pendant son démarrage, et bloque l'adresse après
  quelques échecs rapprochés). **Certificat changé** : attente d'une personne (`wait_for`). Un certificat Let's Encrypt renouvelé change l'empreinte épinglée :
  `moli-os secrets forget <instance> cert` à chaque renouvellement.
- **État** : lecture éprouvée sur un DS1019+ (DSM 7.4), fixtures = réponses réelles anonymisées ; `reboot` **essayé pour de vrai**, `shutdown` et `wake`
  (Wake-on-LAN désactivé) **jamais envoyés**, onduleur activé et pannes non éprouvés (fixtures `*-faulty` reconstituées). Détail : `integrations/synology/README.md`.
- **Tests** : `src/model.rs` (fixtures de `integrations/synology/fixtures/`) ; `src/tests.rs` (faux DSM en TLS :
  publication, ordre d'arrêt, session perdue, identifiants refusés, certificat changé, NAS éteint qui garde ses ordres).

## `proxmox` : Proxmox VE, lecture seule (`crates/moli-proxmox`)

- **Couvre** : le nœud (processeur, mémoire, disque système, durée d'allumage, mises à jour en attente, version), un
  appareil par conteneur et machine virtuelle (en marche, processeur, mémoire, disque des conteneurs), par stockage
  actif (occupation, libre), la dernière sauvegarde (`vzdump` : résultat, heure, durée, âge de la dernière réussie) et
  un par disque (SMART, vie restante). Chaque partie qui peut aller mal porte `problem` (sens `alert`) et `detail` :
  ce qui ne va pas, sinon une courte phrase sur son état (« en marche depuis 3 j · mémoire 35 % · disque 41 % »,
  « réussie il y a 3 h · 10 min »), pour la page « Parc ».
- **Protocole** : l'API REST de Proxmox, HTTPS (8006), certificat **épinglé au premier contact** (`PinnedHttps`,
  empreinte sous `cert`) ; `GET` seulement, en-tête `PVEAPIToken` : ni session ni mot de passe, rien dans une adresse.
- **Configuration** : `host`, `token_id` (`utilisateur@royaume!nom`), `port` (8006), `node` (défaut : le seul nœud),
  `poll_secs` (60), `full_percent` (90), `vm_full_percent` (aucun : pas d'alerte mémoire pour une VM, dont Proxmox compte le cache comme occupé), `backup_hours` (26). **Secret** : `token_secret` (rôle `PVEAuditor`).
  Voir `integrations/proxmox/onboarding.md`.
- **Lectures** : disques toutes les 10 min, mises à jour toutes les heures, configuration d'un invité seulement s'il est
  arrêté (`onboot`, 32 au plus par lecture). Réponses bornées : 4 Mio (`moli-net`), 256 entrées par liste (invités
  de chaque sorte, stockages, disques, tâches). Une partie illisible est laissée de côté ; seul `/status` dit si le
  nœud répond.
- **Nœud injoignable** : une valeur (`up` faux, `problem` vrai), pas un échec du pilote. **Jeton refusé** : avertissement,
  nouvel essai dans 15 min. **Certificat changé** : attente d'une personne.
- **État** : éprouvé sur Proxmox VE 9.2 (un nœud, six LXC), fixtures = réponses réelles anonymisées ; machines
  virtuelles, cluster et pannes non éprouvés. Pas encore : température, ordres. Détail : `integrations/proxmox/README.md`.
- **Tests** : `src/model.rs` (fixtures de `integrations/proxmox/fixtures/`) ; `src/tests.rs` (faux Proxmox en TLS :
  publication, jeton dans l'en-tête seulement, certificat épinglé, invité arrêté qui devrait tourner, jeton refusé).
## `tesla` : la voiture (`crates/moli-tesla`)

- **Couvre** : la voiture Tesla de la maison, un appareil par véhicule du compte, par
  l'API officielle (celle que l'appli officielle utilise) : batterie, autonomie, recharge,
  puissance, prises, portes, mode vigie, températures. En **lecture seule** : les
  voitures récentes refusent toute commande non signée (Vehicle Command Protocol —
  essayé pour de vrai le 16 décembre 2026 sur une Model Y : verrou, vigie, charge
  refusés) ; les commandes signées arriveront dans une version prochaine, et toute
  écriture essuyée est refusée net.
- **Protocole** : HTTPS Fleet API régionale — `fleet-api.prd.eu.vn.cloud.tesla.com`
  (Europe, défaut), `fleet-api.prd.na.vn.cloud.tesla.com` (Amérique du Nord, Asie),
  `api.tesla.cn` (Chine) —
  `GET /api/1/vehicles`, `GET /api/1/vehicles/{id}/vehicle_data` — devant le point
  de jeton `auth.tesla.com`
  (`/oauth2/v3/token`, OAuth PKCE avec l'application personnelle de la maison ; l'échange
  de code porte l'`audience` de la Fleet API régionale). Avant tout appel, l'application
  doit être enregistrée dans la région (`POST /api/1/partner_accounts` avec un jeton
  `client_credentials` : idempotent, le pilote le fait à chaque connexion). La lecture
  complète (`vehicle_data`) n'est demandée que pendant la recharge effective
  (`poll_charging_s`, 5 min) ; une voiture branchée sans charge est au repos
  (`poll_idle_s`, 10 min) et endormie (`poll_asleep_s`, 1 h) : seules les sondes bon
  marché `/vehicles` (état réveil/sommeil) continuent à ces périodes. Les défauts
  sont dimensionnés pour tenir dans le crédit mensuel de 10 $ de la Fleet API à
  usage personnel (≈ 80 requêtes de données/jour, bien en dessous du plafond
  qui déclenche `EXCEEDED_LIMIT`). Un 408 par
  véhicule ne casse pas la session : la voiture est marquée endormie, les autres sont
  servies. Les hôtes `api_host`/`auth_host` sont une liste fermée (adresses officielles
  Tesla), refusée au chargement : un fichier copié ne peut pas rediriger le secret du
  client et le jeton de rafraîchissement vers un tiers. Si Tesla rate-limit (429), Moli respecte le
  `Retry-After` demandé.
- **Connexion** : une fois, depuis le tableau de bord, réservée au propriétaire
  (routes `humain` : origine UI + rôle propriétaire + code frais dans la
  demande) : le pilote affiche l'adresse de la page de connexion de Tesla ; on
  s'y connecte, puis on colle l'adresse de la dernière page (elle porte le
  `code=` et le `state` qui la lie à la page affichée — un code d'une page
  ancienne est refusé). Les points `sign_in_url`/`sign_in`/`sign_out` sont
  internes (ni lecture ni écriture par la maison ni les agents) : la valeur
  collée est délivrée au pilote en commande masquée, jamais journalisée ni
  proposée en approbation. La déconnexion (action « Déconnexion », code
  requis) efface le jeton de rafraîchissement du coffre et ramène le pilote à
  l'attente avec une page fraîche. Le jeton de
  rafraîchissement reçu est à usage unique et tourne à chaque échange : le dernier vit au
  coffre chiffré (`refresh_token`), jamais dans un fichier ; il expire après trois mois
  (reconnecter le compte, pareille opération). Le client public partagé de Tesla
  ayant été retiré (2026), une application personnelle (developer.tesla.com) est
  obligatoire : permissions `openid`, `offline_access`, `user_data`,
  `vehicle_device_data` ; secrets `client_id` et `client_secret`
  (tous deux obligatoires : l'enregistrement de l'application dans la région utilise un
  jeton `client_credentials`) au coffre chiffré, jamais dans un fichier.
  Sans `client_id`, le pilote se gare avec l'invitation à les déposer ;
  `redirect_uri` (option du pilote, obligatoire) doit être l'URI de redirection
  enregistrée sur l'application ; `partner_domain` (option du pilote, défaut : l'hôte
  de `redirect_uri`) doit être le domaine racine des origines autorisées de
  l'application, où la clé publique EC P-256 (PEM) doit être hébergée de façon
  permanente (`https://domaine/.well-known/appspecific/com.tesla.3p.public-key.pem`) ;
  sans cette clé accessible, l'activation régionale échoue (424).
- **Plafond de facturation** : l'API est facturée à l'usage (plafond par
  défaut : 0 $). Quand le compte dépasse son contingent, Tesla le désactive :
  chaque appel répond `403 account disabled: EXCEEDED_LIMIT`, jusqu'à ce que le
  plafond soit relevé (developer.tesla.com) ou que le cycle de facturation
  recommence. Moli le marque « plafond atteint » sur l'état du compte et
  espace ses tentatives à 6 h ; le pilote reprend tout seul à la réactivation.
- **Points** (normalisés en SI, tous en lecture seule) : `soc` (%), `range` (km),
  `charging`, `charge_power` (W), `plugged_in`, `doors_locked` (sémantique verrou :
  vrai = verrouillé — la garde retiendra les ordres d'ouverture quand les commandes
  signées arriveront), `sentry`, `awake`,
  `inside_temp` / `outside_temp` (°C). Unités à l'entrée : tous les `*_range` de l'API
  (dont `battery_range`) sont **toujours en miles, quel que soit le réglage
  GUI de la voiture** — le pilote les convertit systématiquement en km (pas de
  lecture de `gui_range_units`) ; les températures suivent `gui_settings`
  (°F→°C quand la voiture est réglée en impérial).
- **Vie privée** : rien ne quitte la maison pour un tiers ; seul le compte Tesla de la
  personne est interrogé, avec ses permissions.

## `profile` : profils déclaratifs (`crates/moli-profile`)

Un seul pilote générique pour tout appareil HTTP décrit en TOML. Voir [profils.md](profils.md).

## `vehicles` : voitures, boîtier OBD-II et Torque Pro (`crates/moli-vehicles`)

Torque Pro (Android : téléphone ou autoradio) lit la voiture par un boîtier ELM327 et envoie ses
relevés par « Upload to web server » : une requête par intervalle,
`/api/torque/<jeton>?session=…&kd=52&kc=1850&kff1006=…`, à laquelle Moli répond `OK!` (sinon
Torque garde les données et recommence). Le jeton est celui du véhicule ; la configuration
n'en garde que le SHA-256. C'est la seule route qu'un appelant de dehors atteint sans
Cloudflare Access (`Via::Vehicle`, `caller.rs`), comme les rapports des téléphones.

- **Clés** : `k` + le PID OBD-II du mode 01 en hexadécimal sans zéro de tête (`kd` vitesse,
  `kc` régime, `k5` liquide), `kff…` pour ce que Torque calcule (GPS `kff1006`/`kff1005`,
  tension du boîtier `kff1238`). Les clés connues deviennent des points nommés (`speed`,
  `latitude`…), les autres `pid_<clé>`, avec le nom et l'unité que Torque envoie au début de
  chaque session (`userFullName…`, `userUnit…`), 60 au plus.
- **Compteur** : `odometer` = relevé d'une personne (`odometer_set`, ou les km d'un entretien)
  + distance comptée depuis : PID 01 31 (distance depuis l'effacement des codes, du
  calculateur) s'il est journalisé, sinon vitesse × temps (trous de plus de 15 s ignorés).
  PID 01 A6 (compteur du calculateur, voitures récentes) l'emporte s'il existe.
- **Voyant et codes** : `mil` vient d'un PID perso `0101` (`mil_key`, octet A : bit 7 =
  voyant, bits 0-6 = nombre de codes) ou des codes reçus. Torque n'envoie jamais les codes
  défaut : une appli compagnon peut les ajouter au même envoi (`dtc=P0401,P2002`, vide =
  effacés).
- **Carnet** : `[[driver.options.vehicle.maintenance]]` (`id`, `name`, `every_km`,
  `every_months`) ; `maintenance_done` (texte : `vidange`, `vidange 123456` ou JSON avec
  `item`, `km`, `date`, `note`) ajoute une ligne à `data/vehicles.json` (sauvegardé). Points
  `<id>_km_left`, `<id>_days_left`, `<id>_due` ; `alert` (sémantique `alert`) + `detail`
  quand le voyant est allumé ou qu'un entretien est dû. `GET /api/vehicles` rend le carnet.
- **En route** : `driving` vrai à chaque envoi, faux après 2 min sans envoi.
- **Écran de la voiture** : la voiture est une entité à part. Avec son jeton, elle lit ses propres
  points et, de la maison, seulement ce que `[[driver.options.vehicle.share]]` liste (`id`, `point`) ;
  elle ne lance que les ordres de `[[driver.options.vehicle.action]]` (`id`, `name`, `point`,
  `value`), qui passent par la garde comme le tableau de bord sans code. Routes : `api.md`.
- **Vie privée** : la position est un point comme un autre, gardée dans l'historique de la
  maison (`history_days`) et nulle part ailleurs.

## Tests : où et comment

- Tout passe par `.\scripts\dev.ps1 sh scripts/check.sh` (fmt, clippy `-D warnings`, `cargo test --workspace`, dans Docker ; voir [exploitation.md](exploitation.md)). Une crate seule : `.\scripts\dev.ps1 cargo test -p moli-tuya`.
- Les tests de pilotes sont des tests unitaires purs (sans réseau), souvent sur des captures réelles : fixtures Z2M et Hue, réponses Reolink, Meross, Daikin, Moonraker.
- `crates/moli-net` : épinglage (premier certificat adopté puis exigé, empreinte `AB:CD…` normalisée ; le vérificateur ne fait que hacher les octets, aucun vrai certificat nécessaire) et corps bornés.
- `crates/moli-runtime/tests/hub.rs` couvre le contrat côté cœur : aller-retour de commande, refus, clés inconnues ignorées, pilote qui panique relancé, appareils étrangers refusés.
- `crates/moli-os/src/config.rs` vérifie que `moli.example.toml` est valide.
- Sur du vrai matériel : propriétés inoffensives, jamais dans une pièce protégée, état initial remis (voir `AGENTS.md`).

## Outil annexe : pièces depuis Home Assistant

`tools/home-assistant/ha-areas-import.py` lit (en lecture seule) les registres de pièces et
d'appareils de HA, retrouve chaque appareil Moli par identité (identifiants Z2M, Hue,
Tuya…, ou MAC), et propose `room = <pièce HA>` pour les appareils **sans pièce** (ni étiquette,
ni pièce native). Il ne déplace jamais rien. Sans argument : plan à blanc ; `--apply` :
écrit les étiquettes via `PUT /api/labels/<id>` (origine `cli`) sur `127.0.0.1:8790`.

## Tableau récapitulatif

« Vérifié » = le pilote a tourné contre ce modèle réel (au moins en lecture) ; « pas encore »
= écrit d'après le protocole documenté, jamais vu répondre.

| Pilote | Crate | Protocole | Écriture possible | Vérifié sur du vrai matériel |
|---|---|---|---|---|
| `z2m` | `moli-z2m` | MQTT local (Zigbee2MQTT) | oui, selon les `exposes` | Zigbee2MQTT (appareils variés) |
| `zigbee` | `moli-zigbee` | EZSP sur ASH (série ou TCP), clé Silicon Labs | oui : `permit_join` du coordinateur (sémantique `control` : accord humain pour un agent), `state`, `brightness`, `color_temp`, `color`, thermostat | ZBDongle-E (EmberZNet 7.4.4.0) + Innr RB 287 C |
| `zwave` | `moli-zwave` | MQTT local (zwave-js-ui) | on/off, niveau | zwave-js-ui (capture réelle anonymisée + on/off sur nœud neutre) |
| `hue` | `moli-hue` | HTTPS CLIP v2 + SSE, local, épinglé | oui : lumières, pièces ; zones non | pont Philips Hue (CLIP v2) |
| `melcloud` | `moli-melcloud` | HTTPS vers le MELCloud classique, clé de contexte | oui : marche, mode, consigne, ventilateur, ailettes | deux unités air-air (lecture) ; commandes sur l'une |
| `overkiz` | `moli-overkiz` | HTTPS local 8443, certificat épinglé | selon capacités ; portails/fenêtres explicitement revus et gardés | modèle rejoué hors réseau ; transport et commandes sur simulateur TLS |
| `voltalis` | `moli-voltalis` | HTTPS vers le service, compte puis jeton de session | oui : marche, mode, consigne, programme | quatre radiateurs `VX_WIRE` (lecture) ; commandes sur l'un |
| `dirigera` | `moli-dirigera` | HTTPS 8443 + WebSocket, local, épinglé (API non officielle) | oui : lampes, prises, stores | hub Dirigera (firmware 2.975) : lampes TRADFRI et ORMANAS (commandes comprises), détecteur MYGGSPRAY (lecture), redémarrage du hub ; prises, boutons, stores, autres capteurs : pas encore |
| `enedis` | `moli-enedis` | HTTPS vers la Conso API, jeton du client | non | un compteur Linky (lecture, pas de 15 minutes) |
| `grdf` | `moli-grdf` | HTTPS vers l'espace client GRDF, e-mail et mot de passe du client | non | un compteur Gazpar (compte réel, novembre 2026) |
| `solcast` | `moli-solcast` | HTTPS vers l'API Solcast, clé du compte | non | aucun matériel ; réponses reconstituées d'après la documentation (vrai compte : à confirmer) |
| `tuya` | `moli-tuya` | TCP 6668 chiffré 3.3/3.4/3.5, UDP 6666/6667/7000 ; cloud en lecture | oui : DP booléens, entiers, enum (local seulement) | prises Tuya (local, écriture comprise) ; capteurs sur pile et passerelles (cloud) |
| `reolink` | `moli-reolink` | HTTPS API locale, épinglé (X.509 v1) | non (+ images) | Reolink Home Hub (caméras, sonnette) |
| `sonos` | `moli-sonos` | UPnP/SOAP HTTP 1400 ; annonces en WebSocket TLS 1443 | oui : lecture, volume, sourdine, annonces | Sonos Beam |
| `airplay` | `moli-airplay` | RAOP : RTSP 5000, RTP/UDP | oui : annonces, volume | Freebox Delta Player |
| `philips` | `moli-philips` | JointSpace HTTPS 1926, digest, WoL ; Android TV Remote, Cast | oui : alimentation, volume, sourdine, Ambilight, touches, appli | Philips Google TV (lecture) |
| `androidtv` | `moli-androidtv` | Android TV Remote, Cast, ADB (aucun protocole propre) | oui : appli, touches, maintien, texte, lecture, notifications | Freebox Player POP (état, lecture, ADB, touches, lancement d'appli, notifications) |
| `frigate` | `moli-frigate` | MQTT + HTTP interne 5000 | oui : détection, enregistrement, instantanés | Frigate |
| `bambu` | `moli-bambu` | MQTT TLS 8883, épinglé | lumière, `control` (humain pour un agent) | pas encore (cible : Bambu Lab A1) |
| `moonraker` | `moli-moonraker` | HTTP local 7125 | lumière, `control` (humain pour un agent) | Snapmaker U1, Creality K2 Combo |
| `tapo` | `moli-tapo` | HTTP 80 + KLAP v2 | oui : tout | pas encore (cible : Tapo L530) |
| `lifx` | `moli-lifx` | UDP 56700 (protocole LAN), diffusion | oui : marche, luminosité, température, couleur (selon le modèle) | LIFX White et Mini W (micrologiciel 3.90) : lecture et ordres ; couleur et température non testées |
| `govee` | `moli-govee` | UDP 4001/4002/4003 (API locale Govee), multidiffusion | oui : marche, luminosité, couleur, température | pas encore (aucune lumière Govee disponible) |
| `valetudo` | `moli-valetudo` | MQTT local (Valetudo, convention Homie) | oui : démarrer, pause, arrêt, retour à la base, sonner, aspiration | Xiaomi Mi Robot Vacuum 1re génération (Valetudo 2025.10.1) : lecture et tous les ordres |
| `wled` | `moli-wled` | API JSON de WLED, HTTP 80 | oui : marche, luminosité, couleur, effet | WLED 16.0.1 sur ESP8266 : lecture et ordres |
| `wiz` | `moli-wiz` | JSON local, UDP 38899, diffusion | oui : marche, luminosité, température, couleur (selon le module) | ampoules couleur ESP24_SHRGBC_01 (lecture et ordres) et ESP25_SHRGB_01 (lecture seulement) |
| `shelly` | `moli-shelly` | WebSocket local 80 (JSON-RPC Gen2), notifications poussées, digest SHA-256 | oui : sorties (`on`) | Pro 4PM, Pro 3EM (une phase câblée) : lecture identique à HA au Wh près ; ordre sur une sortie : pas encore |
| `igd` | `moli-igd` | UPnP IGD (SSDP + SOAP) | non | Livebox |
| `freebox` | `moli-freebox` | API Freebox OS : HTTP 80 (`api_version`) puis HTTPS 443, autorités de Free | non | Freebox Server v7 (Delta) |
| `ipp` | `moli-ipp` | IPP 2.0 HTTP 631 | identifier, annuler, imprimer (tableau de bord) | Canon MG3600 |
| `host` | `moli-host` | /proc, /sys ; WoL ; agent HTTP sortant | allumer, éteindre, veille, Claude et Codex pour le téléphone (PIN) | hôte Linux ; PC Windows avec l'agent |
| `presence` | `moli-presence` | UDP + table ARP de l'hôte | non | téléphones sur le Wi-Fi |
| `esphome` | `moli-esphome` | API native ESPHome, TCP 6053, Noise écrite à la main | oui : volume, sourdine, `say`, interrupteurs | pas encore (cible : satellite ESP32-S3) |
| `phones` | `moli-phones` | rapports HTTP de l'appli (jeton) | `notify` (notification) | iPhone (appli Moli) |
| `vehicles` | `moli-vehicles` | envoi web de Torque Pro (jeton dans l'adresse) | compteur, carnet d'entretien | Torque Pro sur Android + ELM327 : envois simulés dans les tests, essai réel à faire |
| `telegram` | `moli-telegram` | HTTPS, API des bots | `notify` (message) | oui (API des bots) |
| `pushover` | `moli-pushover` | HTTPS, API Pushover | `push` (notification) | faux serveur ; compte réel à confirmer |
| `solarman` | `moli-solarman` | V5 ou Modbus TCP sur TCP 8899, lecture seule | non | micro-onduleurs Deye 2 et 4 entrées ; Solis S6-GR1P (Modbus TCP) ; **pas encore** : TSUN TITAN et GEN4, ZCS Azzurro 1PH TL-V3 et HYD-ZSS-HP |
| `jackery` | `moli-jackery` | MQTT local (broker de la maison), jeton de l'appli | `reserve` (5 à 49 %) | HomePower, 2 batteries, micrologiciel 1.6.0 : lecture ; écriture pas encore essayée |
| `vicare` | `moli-vicare` | HTTPS, cloud Viessmann (deux hôtes fixes) | oui : modes, consignes, eau chaude | PAC Viessmann (régulation CU401B_S, passerelle Vitoconnect) |
| `synology` | `moli-synology` | HTTPS (5001), certificat épinglé, API web DSM | oui : réveil, arrêt, redémarrage | DS1019+ (DSM 7.4) ; `reboot` essayé, `shutdown` et `wake` non |
| `proxmox` | `moli-proxmox` | HTTPS (8006), certificat épinglé, API REST, jeton `PVEAuditor` | non (lecture seule) | Proxmox VE 9.2, un nœud, LXC ; machines virtuelles et cluster pas encore |
| `kasa` | `moli-kasa` | JSON sur TCP 9999, XOR, local | relais, voyant | HS110(EU) matériel 1.0 (lecture, relais, voyant) ; matériel 2 : pas encore |
| `profile` | `moli-profile` | HTTP/HTTPS GET, Meross signé | oui si le profil déclare `[[write]]` (Daikin, relais des prises Meross) | Daikin BRP069 (lecture), Meross EM06, Open-Meteo, Tempo, iopool EcO ; prises Meross MSS110, MSS210, MSS310 et multiprises : **pas essayées** (voir [profils.md](profils.md#les-profils-du-catalogue)) |
| `tesla` | `moli-tesla` | HTTPS, API officielle (OAuth PKCE) | non (lecture seule ; commandes signées à venir) | Model Y (lectures en direct depuis décembre 2026 ; commandes non signées refusées par la voiture) |
| `helpers` | `moli-helpers` | aucun (valeurs gardées par Moli) | oui | sans objet |
| `lumieres` (interne) | `moli-lights` | aucun (lit et commande d'autres appareils via le hub) | oui | ampoules Hue derrière un relais |

## Matter natif

`moli-matter` contrôle les appareils Matter sur le réseau IP, directement ou derrière
un pont. Les capacités annoncées activent OnOff, variation/couleur (une luminosité à 0 %
éteint la lampe au lieu de la ramener à son niveau minimal), stores de levage,
thermostats et serrures sous garde ; température, humidité, occupation, contact,
fuite et mesure électrique (puissance, tension, courant, index d'énergie en kWh des
clusters `0090`/`0091`) restent en lecture seule. Reachable conditionne les endpoints pontés.
Le tissu utilise le coffre chiffré et des racines d'attestation explicites.
L'appairage humain passe par la CLI, sur le réseau IP (multi-admin) ; aucun
provisionnement BLE/Thread n'est compilé, et un appareil Thread se commissionne
avec un autre contrôleur puis se joint via un routeur Thread externe. Un essai physique historique Hue
valide OnOff ; les familles étendues sont testées sur serveurs virtuels indépendants.
La radio BLE/Thread reste non validée sur matériel.
Installation et limites : [Matter](../../integrations/matter/README.md).
