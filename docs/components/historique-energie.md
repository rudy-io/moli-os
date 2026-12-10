# Historique et énergie

## Historique (`crates/moli-history`)

- SQLite `data/history.db`, enregistrement **au changement** (le hub n'émet que les
  changements), 30 jours (`retention_days`), la dernière valeur de chaque point jamais
  purgée (une valeur stable a toujours une valeur « avant la fenêtre »).
- Lecture : `series(point, from, to, max_points)` → valeurs brutes, ou seaux (moyenne, min,
  max, nombre) quand il y en a trop.
- **Points gardés à vie** (`[server] history_hourly`, par exemple la température
  extérieure) : chaque heure devient une statistique (moyenne pondérée par le temps que
  chaque valeur a tenu, plus basse, plus haute) dans `hourly_stats`, jamais purgée. Calculée
  toutes les heures, toujours avant la purge ; une valeur nulle ou non numérique est un trou
  (l'heure sans valeur connue n'a pas de ligne). `series` lit ces heures dès que la fenêtre
  remonte plus loin que les changements gardés : rien que des seaux, une heure pesant autant
  qu'une autre.
- **Reprise** : `moli-os history import` (lignes JSON `{"point", "hour", "avg", "min",
  "max"}` sur l'entrée standard, par exemple les statistiques long terme de HA ou une archive
  météo) ; seulement les heures d'avant les statistiques de Moli pour ce point
  (`hourly_since`), sans écraser une heure connue. Rejouable, Moli en marche.
- Surfaces : `/api/history` (courbes du dashboard), outil MCP `history` (statistiques +
  série compacte) et **`history_sql`** pour les agents : une seule requête `SELECT`, `ATTACH`,
  `PRAGMA`, `BEGIN` interdits, 2 s et 200 lignes maximum, 64 Ko par valeur, sur les vues
  `history(point, ts, kind, num, txt)` et `hourly(point, hour, avg, min, max)`.
- Utilisé par : les courbes, les passages du jour (caméras), « dernier passage » à la porte,
  Moli (questions sur le passé), le nœud d'automatisme… (les automatismes lisent l'état
  courant, pas l'historique).
- Ordre de grandeur : ~2,5 Mo pour environ 70 appareils sur 30 jours.

## Énergie (`crates/moli-energy`)

Les compteurs cumulés deviennent des **kWh et des euros heure par heure**, gardés à vie dans
`data/energy.db`.

- Configuration `[energy]` de `moli.toml` : tarif (période courante lue sur un point, prix
  par période : par exemple HC 0,14 €, HP 0,17 €), et `[[energy.meter]]` avec un rôle :
  - `grid` : ce que le fournisseur facture (index Linky HC / HP, au kWh près) ;
  - `total` : toute la maison mesurée finement (par exemple un compteur EM06 sur l'arrivée
    générale, au Wh) ;
  - `circuit` : un circuit du tableau (par exemple « Chauffe-eau »).
  - `appliance` : un **appareil** mesuré à sa prise (par exemple la télé) : affiché
    **dans** son circuit (`within = "<id du circuit>"`) ou dans « le reste de la maison »
    (sans `within`), jamais ajouté au total ni retranché du reste (pas de double compte).
  - `integrate = true` : `point` est une **puissance** (W) ; Moli en fait l'énergie
    (puissance tenue × temps, au plus 15 min d'un coup, un tic toutes les 5 min, rien de
    compté hors ligne ni pendant un arrêt de Moli). Pour les prises Tuya, dont `add_ele`
    repart de zéro à chaque envoi et n'est pas un compteur fiable.
  - `estimate = true` (appareil seulement, sans `integrate` ni `power`) : une **lumière connectée** qui ne mesure rien ; `point` = un point de la lampe ou d'un luminaire `lumieres:…`. Moli estime sa puissance d'après le profil mesuré de son modèle (powercalc, licence MIT, condensé par `scripts/light-profiles.py` dans `crates/moli-energy/src/estimate.rs` : LCA006, LTW001, LWA017, L530) : luminosité, blanc ou couleur, veille éteinte, **0 quand elle est coupée au mur** ; un luminaire = la somme de ses ampoules. Comptée dans le temps comme `integrate`, jamais ajoutée aux totaux, `estimated: true` dans l'API, « ≈ estimé » à l'écran. Modèle inconnu : pas d'estimation (jamais de chiffre inventé).
  - `share = { of = "<id>", while = "<point oui/non>" }` (appareil `integrate`) : **une prise,
    deux choses**, par exemple un ordinateur et une imprimante 3D sur la même prise mesurée.
    Les deux compteurs ont le même `point` ; celui qui porte `share` (l'imprimante) prend, tant
    que `while` est vrai (`imprimante:…/printing`), ce que la prise tire **au-dessus de sa
    médiane des 10 minutes d'avant** (la médiane ignore la chauffe qui précède de quelques secondes
    l'« en impression ») ; celui nommé par `of` (l'ordinateur) garde le reste, et
    tout quand `while` est faux. Si la prise reste sous cette base pendant 10 minutes
    (l'ordinateur s'est endormi pendant l'impression), la base descend au plus haut de ces
    10 minutes. Moli démarré pendant une impression (ou la prise entendue avant l'imprimante) : la base vient
    de l'historique (dernier passage de `while` à vrai, médiane des 10 minutes d'avant) ; sans
    historique, la plus basse lecture depuis.
    C'est une estimation : l'ordinateur peut tirer plus ou moins pendant l'impression qu'avant.
    Les deux compteurs n'exposent pas `power` (le point mesure les deux) : `power_w` vient du
    partage.
  - Pas repris de HA : ses capteurs « powercalc » (estimations, pas des mesures).
  - **Prises mesurées ajoutées seules** (`auto_plugs`, actif par défaut ; `auto_plugs = false`
    dans `[energy]` pour s'en tenir aux compteurs écrits) : au démarrage, chaque appareil qui
    se commande (un `on_off` écrivable) et donne **une seule** puissance en W devient un
    `appliance` en `integrate`, d'id `auto-<id de l'appareil>` (`tuya:bf00…` →
    `auto-tuya-bf00…` ; lettres et chiffres gardés, `:` devient `-`, tout autre caractère
    s'écrit `_` et son code hexadécimal, `foo:bar-baz` → `auto-foo-bar_2dbaz` : deux appareils
    n'ont jamais le même id), au nom de son étiquette. Lu dans l'inventaire gardé du lancement
    précédent (`Hub::known_devices`), pour les instances configurées : une prise appairée
    depuis apparaît au démarrage suivant. Jamais ajoutée au total ni retranchée du reste :
    aucun chiffre de la maison ne change, une ligne s'ajoute (en ligne à part quand aucun
    compteur de toute la maison ne donne « le reste »). Un appareil déjà lu par `[energy]`
    (compteur, `power`, `price_point`, `feeds`, `[energy.live]`, `[energy.battery]`) garde sa
    déclaration ; pour déclarer une prise ajoutée seule sans perdre son historique, reprendre
    son id `auto-…`.
  - `history = true` : `point` donne une consommation déjà découpée par heure, en texte JSON
    (`[{"hour": ms, "kwh": …}]`), pour un service qui répond un jour après (pilotes `enedis` et
    `grdf` ; pour le gaz, `role = "gas"`, en kWh, sans `kwh_per_unit`). Chaque
    heure est classée à sa place, jamais étalée sur le moment du relevé ; ce qui est déjà classé
    reste. Le prix vient de `price`, pas de la période tarifaire. Si tous les compteurs `grid` et
    `total` sont ainsi en retard (ou tous les compteurs `gas`), la projection du mois de cette
    énergie se fait sur les **heures reçues** : un jour manquant (service en panne) ne compte ni
    comme vide ni comme écoulé (`latest::reach`). Le résumé donne alors aussi `last_days` : pour
    chaque énergie en retard, son dernier jour reçu et la moyenne des 7 jours précédents qui ont
    un relevé (`latest::last_days`). Le jour du gaz est la **journée gazière**, de 6 h à 6 h (heure
    locale, celle que GRDF publie et facture) : « le 20 » du gaz est ce que GRDF dit du 20, pas un
    jour de minuit à minuit fait de deux journées gazières. L'historique, lui, reste découpé par
    heure et par jour du calendrier.
  - `feeds = ["<device id>"]` : les appareils qu'un compteur alimente (par exemple le
    circuit d'une clim → cette clim) : leur carte montre sa puissance (« circuit partagé »
    s'il alimente autre chose). Les adaptateurs Daikin BRP069 vérifiés ne mesurent **pas**
    leur conso (`get_day_power_ex` / `get_year_power_ex` à 0 même clim en marche,
    `cmpfreq=999`) : seul le tableau la donne.
  - `[energy.live]` (optionnel) : `power` = le point de puissance instantanée du compteur du
    fournisseur (Linky PAPP, en VA), `max` = l'abonnement dans la même unité (par
    exemple 9 000 pour un abonnement de 9 kVA), `warn` = à partir d'où la conso est
    « soutenue » (par exemple 2 000 ; défaut un quart de `max`) : la jauge vire à l'orange,
    puis au rouge au double. Sert la jauge « en direct » et la ligne du prompt de Moli.
  - **Prix de la maison** (sans compteur connecté, ou un prix qui change chaque mois) : choisi
    sur la page Énergie (carte « Prix du kWh ») ou par `PUT /api/energy/price`, par une
    personne (code) ou un propriétaire ; chaque changement est journalisé (`setting`,
    `energy.price`, avec le prix d'avant). Gardé dans `energy.db` (table `house_price`, chaque
    prix avec sa date de début), il chiffre les compteurs sans `price`, quand la période
    tarifaire n'en donne pas : un `price` de `moli.toml` reste prioritaire. Il compte **aux
    heures qui suivent**, sans redémarrage ; une heure déjà comptée garde le prix de son
    époque (rien n'est recalculé). Un prix au-dessus de 5 par kWh est refusé : c'est un prix
    tapé en centimes.
  - **Historique des prix de la maison** : toute la liste se modifie d'un coup (bouton
    « Modifier l'historique » de la carte « Prix du kWh », ou `PUT /api/energy/prices`) : un
    tarif ajouté avec sa date passée, un prix corrigé, un tarif retiré. Chaque prix vaut de sa
    date jusqu'au suivant. Les heures déjà comptées **à partir du premier changement** sont
    alors recalculées (une heure prend le prix en vigueur en son milieu, aucun avant le premier
    prix), pour les compteurs que ce prix chiffre : ceux qui consomment, sans `price` ni
    `price_point`, dans une maison sans `[energy.tariff]` (dont les périodes passées ne sont pas
    gardées : rien n'est recalculé). Journalisé (`setting`, `energy.prices`).
  - **Prix d'un fournisseur** (`price_point`, `price_extra`, par compteur) : `price_point` = le
    point qui donne le prix du kWh du fournisseur (le pilote `engie` :
    `engie:contract-…/electricity_offtake_peak`), suivi quand il change ; `price_extra` = ce que
    ce prix laisse de côté, ajouté à chaque kWh (coûts de réseau, accises, certificats, TVA
    comprise ; 0 à 5). Le prix d'une heure est celui du point au moment où elle est comptée.
    Sans valeur au point (pilote pas encore connecté, ou une valeur au-dessus de 5), le `price`
    fixe du compteur sert, et c'est aussi lui qui chiffre l'historique importé. Pour un compteur
    d'injection (`export`), `price_point` seul : la revente n'a ni réseau ni taxes.
  - **Gaz** (`role = "gas"`) : un index de gaz (celui d'un compteur P1, en m³) avec
    `kwh_per_unit` = le facteur de conversion du fournisseur (environ 11,4 kWh/m³, sur la
    facture). Compté et chiffré à part (`gas` dans chaque période, carte « Gaz ce mois ») :
    jamais ajouté à l'électricité, jamais chiffré par la période tarifaire ni le prix de la
    maison, seulement par son `price` ou son `price_point` (+ `price_extra`). `kwh_per_unit`
    sert aussi à tout compteur dont le point n'est ni en Wh ni en kWh.
  - `monthly_fee` (optionnel) : l'abonnement par mois TTC (par exemple 20 €) : la facture
    estimée = kWh du mois au rythme actuel + abonnement, comme le « Projection facture fin de
    mois » de HA. `budget` (optionnel) : le point qui tient le budget mensuel (par exemple
    une aide `maison:budget_elec_mensuel/value`).
- **Appareil « Énergie »** (`energie:maison`, `points.rs`) : Moli le fait tourner tout seul
  dès que `[energy]` existe (l'id de pilote `energie` est réservé). Points en lecture seule,
  recalculés toutes les 5 min : `today_kwh/_cost`, `yesterday_kwh/_cost`, `month_kwh/_cost`
  (kWh seulement), `projection_kwh`, `bill_projection` (abonnement compris, absent le premier
  jour du mois), `over_budget` (si `budget` : facture estimée > budget, jamais avant 5 jours
  écoulés, comme HA qui attendait le 6). Sémantique `other`, jamais `energy` : ce sont des
  résumés, pas des compteurs à additionner. Sert les automatismes (par exemple une alerte de
  budget mensuel) et les agents.
- Robustesse : saut impossible (> 36 kW) ou baisse = suspect ; remise à zéro comptée une fois
  confirmée ; nouveau socle après 3 relevés cohérents (le suspect est gardé dans
  `meter_suspect` et survit à un redémarrage ; un relevé qui le suit n'est jamais compté depuis
  l'ancien socle juste parce que le temps passé rend le saut « possible ») ; un compteur dont on change le `point`
  (un autre appareil sous le même `id`) repart de son premier relevé, sans compter l'écart
  entre les deux totaux, et garde son historique ; chaque heure au prix de sa période
  (l'index HC n'est étalé que sur du temps HC).
- Chiffre principal = la plus complète des deux mesures (`grid` et `total`, par exemple Linky
  et EM06).
- **Jours entiers** (`history`) : une entrée peut aussi être un jour entier (`{"day": ms, "to": ms,
  "kwh": …}`, de minuit à minuit, 23 à 25 heures), quand le service ne donne que le total du jour
  (pilote `enedis` sans courbe). Il est réparti également sur ses heures **seulement si aucune heure
  de ce compteur n'est déjà classée ce jour-là** : une courbe reçue, même en partie, n'est jamais
  complétée, et rien ne compte deux fois.
- **Historique repris de HA** (statistiques long terme, lecture seule) :
  `tools/home-assistant/ha-energy-export.py … | docker exec -i moli-os /moli-os energy
  import`, relançable sans doublon.
- Surfaces : `/api/energy` (en direct, aujourd'hui, hier, mois + projection, mois dernier,
  part non mesurée), `/api/energy/series?step=hour|day|month`, outil MCP `energy`, page
  Énergie, carte Accueil ; la ligne « Électricité en direct » du prompt de Moli.
- **Production solaire** : rôles `solar` (index de production à vie d'un onduleur, sans prix) et
  `export` (index de ce que la maison injecte, par exemple `energy_returned` d'une pince Shelly
  Pro 3EM ; `price` = ce que la revente rapporte). Chaque période donne alors `production`,
  `export`, `self_consumed` (production − injection, jamais négatif ni au-delà de la
  production), `consumption` (acheté + autoconsommé : ce que la maison a vraiment utilisé),
  `self_consumption_rate` (autoconsommation) et `self_sufficiency` (autoproduction). `total`
  reste ce qui a été **acheté** (la facture). Avec des panneaux, « le reste de la maison »
  (pince − circuits) compte aussi l'autoconsommé, sans coût (les circuits ont tourné en
  partie au solaire). `/api/energy` ajoute `flows` : `production_w` (puissance des compteurs
  `solar`), `grid_w` (puissance signée du compteur `total` : > 0 achat, < 0 injection),
  `consumption_w`. L'appareil `energie:maison` gagne `today_production_kwh`,
  `today_export_kwh`, `today_self_consumed_kwh`, `today_self_consumption_rate`,
  `today_self_sufficiency`, `month_production_kwh`, `month_self_consumption_rate` (%).
- **Batterie de la maison** : rôles `charge` (index de ce qui entre dans la batterie) et
  `discharge` (index de ce qui en sort), sans prix, jamais dans `total`. Chaque période donne
  `battery_charge` et `battery_discharge` ; le bilan solaire en tient compte : `consumption` =
  acheté + autoconsommé − stocké + rendu (ce que la maison a vraiment utilisé sur la période),
  `self_sufficiency` = (consommation − acheté) / consommation, `self_consumed` reste production −
  injection (utilisé ou stocké). « Le reste de la maison » retranche ce qui est stocké et ajoute
  ce qui est rendu, dans le bilan comme dans les graphiques par appareil (`energy-own.js`, qui
  y ajoute aussi l'autoconsommé, comme `unmeasured`) ; chaque part y est alors comptée au prix
  payé par kWh utilisé, plus par kWh acheté. Sans compteur `charge` ni `discharge`, rien ne
  change. `[energy.battery]` (optionnel) : `soc` (le point de la charge, en %), `power` (W,
  positif en charge ; avec `discharge_positive = true`, un point positif en décharge est
  retourné), `capacity_kwh` (ce que la charge contient en kWh). Sans `power`, la puissance vient
  des `power` des compteurs `charge` et `discharge` (entré − sorti, chacun positif), comme
  `solar` donne la production : une batterie qui donne deux puissances positives (Jackery :
  `charge_power`, `discharge_power`) se déclare en deux compteurs `integrate = true`, sans
  `[energy.battery] power`. `/api/energy` ajoute `battery` (charge, puissance signée, kWh
  contenus ; aussi sans `[energy.battery]`, dès qu'un compteur `charge` ou `discharge` a une
  puissance) et `flows.battery_w` ; `consumption_w` = réseau + production − batterie.
  L'appareil `energie:maison` gagne `today_battery_charge_kwh` et `today_battery_discharge_kwh`.
  Page Énergie : carte « Batterie » (charge, en charge / alimente la maison / au repos, kWh du
  jour) ; le flux en direct (Accueil, Énergie) montre la batterie sous la maison. Pas encore :
  piloter la batterie, ni distinguer ce qu'elle a pris au réseau de ce qu'elle a pris au soleil.
  Deux limites, connues : l'autosuffisance du jour suppose que tout ce qui est stocké vient du
  soleil (chargée en heures creuses, la journée paraît moins autonome qu'elle n'est, le lendemain
  plus : sur le mois, cela se compense aux pertes près) ; une batterie qui injecte vers le réseau
  voit ce qu'elle a envoyé effacé par la borne « jamais plus d'injection que de production »,
  seulement quand l'injection dépasse la production sur la période.
  Ce qu'un premier pilotage de batterie (sous Home Assistant, un hiver) a appris, à respecter le
  jour où le pilotage entrera ici :
  - la mesure du réseau ne passe jamais par la batterie : elle peut se couper du réseau au
    repos, et la maison perdrait la pince avec elle (lire le compteur en direct, voir le
    profil `jackery-meter`) ;
  - une batterie se vide aussi toute seule : une limite de décharge arrête la fourniture à la
    maison, pas sa propre consommation. La réserve se pose avec une marge au-dessus du
    plancher du fabricant (`min` du point, que le hub fait respecter), et une alerte prévient
    avant de l'atteindre ;
  - une consigne ne s'écrit que si elle change vraiment, par paliers (quelques points de
    charge), pas à chaque relevé : un réglage réécrit toutes les cinq minutes ne sert à rien
    et sollicite l'appareil ;
  - ce que Moli ne peut pas commander (une charge forcée depuis le réseau, par exemple) reste
    dit comme tel à la famille : jamais de promesse qu'un réglage ne peut pas tenir.
- **Charges pilotées** (`[[energy.load]]`, `crates/moli-energy/src/load.rs`) : un chauffe-eau
  (ou toute charge qui stocke) sur un relais, mis en marche sur le surplus solaire et complété
  en heures creuses. Logique **déterministe** (jamais de modèle dans la boucle), testée, un tour
  toutes les 15 s ; ordres au relais par le hub en origine `system` (garde, journal
  « charge « Nom » »). Chaque charge est un appareil `charges:<id>` : `mode` ✎ (`auto`,
  `heures_creuses`, `marche`, `arret`, gardé entre deux démarrages), `reason` (ce que fait
  Moli : `surplus_solaire`, `achat_reseau`, `complement_heures_creuses`, `attente_surplus`,
  `compteur_absent`, `duree_minimale`…), `ran_minutes` (temps de marche du cycle).

```toml
[[energy.load]]
id = "chauffe_eau"                       # jamais renommé
name = "Chauffe-eau"
switch = "relais:aabbccddeeff_switch_0/on"
grid = "pince:aabbccddeeff/power"        # puissance signée à l'arrivée (W)
power_w = 2400                           # ce que la charge tire en chauffe
offpeak = ["22:00-06:00"]                # sinon : la période du tarif (« HC… »)
daily_minutes = 120                      # au moins, par cycle, complété en heures creuses
# min_on_minutes = 10 ; min_off_minutes = 10
```

  En `auto` : marche quand la maison injecte au moins 90 % de `power_w` depuis 3 min, arrêt
  quand elle achète plus d'un quart de `power_w` depuis 3 min (jamais avant les durées
  minimales) ; un cycle va de la fin d'une plage creuse à la fin de la suivante ; en heures
  creuses, tant que le cycle n'a pas atteint `daily_minutes`, la charge tourne. Sans lecture
  de la pince : comportement « heures creuses ». Un relais bougé à la main recommence la
  durée minimale. Une charge dont le relais commande la bobine d'un contacteur (sur « Auto »)
  convient telle quelle.
