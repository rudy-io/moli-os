# Automatismes (`crates/moli-automation`)

Objectif : des automatisations **plus simples que Home Assistant, plus rapides, une
expérience agréable, l'IA au cœur**, avec un éditeur visuel « à la n8n de la maison ».
Livré le 3 oct., durci après une revue adversariale (1 critique, 5 élevés corrigés).

## Règles non négociables

1. **Un humain valide, la maison exécute.** Une automatisation ne tourne que si un humain
   (session PIN du dashboard) a validé *la version qu'il avait sous les yeux* : valider,
   allumer et lancer envoient l'**empreinte** (SHA-256 complet du graphe + mode) de ce qui est
   affiché ; si quelqu'un l'a changée entre-temps → **409**, il faut relire.
   Exception voulue par le propriétaire : son agent d'administration, muni d'une clé
   d'administration MCP (`moli-os admin-key new <nom>`, voir `api.md` § 4.5), peut valider et
   allumer par l'outil `approve_automation`, au journal sous `<nom> (admin)`, la maison
   prévenue. Jamais un automatisme dont un ordre demande le code à chaque fois : la clé ne vaut
   pas le code de la maison.
2. **Enregistrer n'approuve jamais et n'allume jamais.** Seule la validation le fait. Créé
   ou modifié par Moli, un agent MCP, l'API sans PIN ou un import : brouillon. Un agent ne
   peut **qu'éteindre**. Un changement de logique d'un automatisme validé le fait cesser de
   tourner (et annule ce que l'ancienne version avait lancé) jusqu'à nouvelle validation ;
   « Revenir à la version validée » restaure la dernière version approuvée. Le nom et la
   note sont hors de l'empreinte, mais le nom titre ses messages (Telegram, notices) : une
   fois qu'une personne l'a validé, seule une personne les change (sinon refusé, `422`).
3. Une automatisation validée agit comme `Origin::Automation` : la garde la laisse passer
   (c'est l'intention d'un humain). L'éditeur prévient avant validation si elle touche une
   pièce protégée.
4. **L'IA n'est jamais dans la boucle de contrôle.** Elle *crée*, *explique*, *corrige* et
   *écrit des messages* (nœud « Moli écrit »), mais aucune décision d'allumer/éteindre
   n'est prise par un LLM à l'exécution. Le moteur est déterministe.
5. Lancer pour de vrai : humain seulement, sur la version validée. Les agents ont l'essai à
   blanc (lit les conditions, n'agit jamais, n'attend jamais, n'appelle pas le LLM).
6. Pas de boucle folle : plus de 20 exécutions par minute → l'automatisation se coupe et le
   dit. Files d'attente plafonnées à 10. Supprimer : humain seulement.
7. Bornes : 60 nœuds, 120 liens (doublons retirés), textes 2 000 caractères, 400
   automatismes ; la phrase française a un budget de calcul (pas d'explosion).

## Performance

La liste des automatismes **actifs** est en cache, recalculée seulement quand un
automatisme change : le moteur ne hache rien à chaque seconde ni à chaque événement (c'était
la régression attrapée par la mesure : CPU 0,58 % → 0,23 %).

## Modèle

Une automatisation = un **graphe** de nœuds reliés (comme n8n), stocké dans
`data/automations.json` (écriture atomique). Ports : `out` ; `yes`/`no` (Si) ;
`ok`/`timeout` (Attendre que).

| Famille | Nœud (`type`) | Paramètres |
|---|---|---|
| Déclencheurs | `when_state` | `point`, `to?`, `from?`, `for_s` (maintenu N s) |
| | `when_threshold` | `point`, `above?`, `below?`, `for_s` (franchissement) |
| | `at_time` | `at` « HH:MM », `days` (1 = lundi … 7), `weeks` (1 à 8, défaut 1 : une semaine sur N) et `from` (date de la semaine de départ, obligatoire dès que `weeks` > 1 ; les semaines vont du lundi au dimanche) |
| | `at_sun` | `event` rise/set, `offset_min`, `days` |
| | `every` | `minutes` |
| | `on_start`, `manual` | — |
| Logique | `if` | `rules[]` (état / plage horaire / jour-nuit / silence du capteur), `all` (ET) ou OU |
| Actions | `set` | `point`, `value` |
| | `toggle` | `point` |
| | `wait` | `seconds` |
| | `wait_for` | `rule`, `timeout_s` → `ok` / `timeout` |
| | `notify` | `title?`, `message`, `channels` (`maison`, `voix`, `telephone`, `telegram`), `open_app?`, `image?` (id d'une caméra) |
| | `write` | `prompt` → texte `{{texte}}` pour la suite (IA, jamais de contrôle) |

Messages : `{{<appareil>/<clé>}}` = valeur actuelle (avec unité), `{{texte}}` = dernier texte
de Moli, `{{heure}}`. Le texte écrit par un `set` sur un point qui ne fait que parler (`say`,
`announce` : une annonce sur une seule enceinte) les prend aussi ; ailleurs un `{{` reste tel quel
(le texte de l'IA ne devient jamais un ordre, `command` d'un assistant compris). Une valeur ainsi
construite n'est connue qu'à l'exécution : la garde la juge comme un `toggle`.

**Valeur lue dans un autre point.** Là où une automatisation attend une valeur (`value` d'un
`set`, d'une règle `state`), elle peut la lire au moment de l'étape au lieu d'une constante :
`{"from": "<appareil>/<clé>", "add": -0.5, "plus": "<appareil>/<clé>"}` (`add` et `plus`
facultatifs, nombres seulement : `plus` ajoute la valeur d'un second point, par exemple le
décalage « Plus chaud, moins chaud » de l'Accueil, voir [dashboard](dashboard.md)). Usage
type : une aide `number` de la maison (« Confort salon ») qui pilote une consigne ; la changer
dans le tableau de bord change le comportement sans toucher au graphe (donc sans nouvelle
validation). Jamais de valeur inventée : un point sans valeur, d'un appareil qui ne répond
plus, ou pas encore relu depuis le démarrage (valeur reprise du cache), que ce soit la source
ou le point de `plus`, fait échouer le `set` (raison au journal) et rend la règle fausse. Le vérificateur signale
un point introuvable, une forme illisible, un genre de valeur qui ne va pas (un nombre vers un
interrupteur…) ; le résumé dit le nom du point, le test à blanc la valeur lue (« → 21,5
(Confort salon) »).

Garde : un automatisme validé passe la garde, donc une valeur lue ailleurs laisserait celui
qui écrit ce point (un agent, quelqu'un sans le code) choisir ce qu'il écrit. D'où : **jamais**
vers une serrure, un portail, l'arrêt d'une machine ou un point qui demande le code de la maison (`[[guard.code_each_time]]`) (valeur fixe obligatoire) ; vers une
pièce protégée, seulement depuis un point protégé lui aussi (une aide rangée dans une pièce
protégée) ; jamais depuis une valeur privée (position d'un téléphone…). Lancer à la main depuis
le tableau de bord sans code juge un tel `set` comme une bascule (ce qui ouvre est retenu). Les seuils des déclencheurs `when_threshold`
restent des constantes : pour comparer à un réglage, un `every` suivi d'un `if`.

Modes (comme HA) : `restart` (défaut : minuteries « mouvement → lumière 5 min »), `single`,
`queued`.

La règle `stale` (`point`, `for_s` entier de 1 à 86 400 secondes) est utilisable dans
`if.rules[]` et `wait_for.rule`. Elle est vraie si aucun relevé du point n'a jamais été
reçu, ou si le dernier remonte à au moins `for_s` secondes. Chaque nouveau relevé remet
le délai à zéro, même si sa valeur reste identique. Pour vérifier régulièrement ce
silence, relier un déclencheur `every` à un `if` contenant la règle `stale`.

Un déclencheur `when_state` sur un appui (point de sens `press`, #211) se lit comme un
appui, avec les mots de la pastille : « quand Bouton reçoit un appui double », « quand
Bouton reçoit un appui » sans valeur (ou sur `initial_press`, le début d'un appui Hue) ; un
appui long Hue (`long_release`) se dit « maintenu » ; une valeur inconnue, telle quelle. Sur
une télécommande à plusieurs boutons, le bouton est nommé : « quand Variateur · Bouton 2
reçoit un appui simple ». Un appui ne dure pas : un `for_s` sur un appui est signalé en
avertissement (le déclencheur partirait après le dernier appui, pas pendant).

Un relais à impulsion (portail, porte de garage : point `cycle` de sens `control`) n'a pas
d'état : chaque impulsion que son pilote confirme est un événement (`pulsed`, #430), d'où
qu'elle vienne (tableau de bord, automatisme, Moli). Un déclencheur `when_state` sur ce point,
sans `to` ou avec `to: "cycle"`, part à chaque fois, sans `from` ni `for_s` (une impulsion ne
dure pas). Le « pourquoi » du passage dit qui l'a donnée : « Portail → impulsion (Tableau de
bord) ». Un ordre retenu, refusé ou que le relais n'a pas pris ne déclenche rien. Un
automatisme qui relance l'impulsion qui le déclenche est arrêté comme toute boucle.

## Journal et coupure

Chaque modification d'un automatisme entre au journal du hub (`Action::Automation` :
créé, modifié, validé et allumé, coupé, revenu à la version validée, supprimé), avec qui
l'a faite (une personne, Moli, un agent, l'import) et l'empreinte de la version. Couper
(par `enabled` ou par un enregistrement avec `enabled: false`) **arrête toujours** ses
exécutions en cours, files d'attente comprises. Quand un non-humain coupe un automatisme ou
lui fait perdre sa validation, la maison est prévenue (notice dans le dashboard).

## Moteur

- Abonné au bus du hub : changements d'état (le hub n'émet qu'en cas de changement),
  et appuis (`pulse`, `pulse_state` d'un pilote) : un appui déclenche même s'il répète le
  précédent ou s'il est le premier vu depuis le démarrage,
  valeur précédente gardée pour `from` et les franchissements de seuil. `for_s` = minuterie
  annulée si la valeur repart (sans `to` : chaque nouveau changement relance la minuterie).
- Horloge : un tic par seconde en heure locale (jiff, fuseau de la config) ; chaque
  déclencheur horaire retient la dernière minute où il a tiré (jamais deux fois, y compris
  après un redémarrage dans la même minute). L'heure sautée au passage à l'heure d'été ne
  tire pas (comme HA).
- Soleil : calcul astronomique local (NOAA, ±1 min, vérifié contre un almanach) depuis
  `[automations] latitude/longitude`, dans `moli_core::sun` : les mêmes formules donnent
  `dehors:soleil` (élévation, azimut, #258, voir [pilotes.md](pilotes.md)) ; à défaut, le dernier point `daylight` frais
  de la météo. Sans position ni mesure fraîche, les conditions jour/nuit utilisent
  la dernière observation connue, même après redémarrage avec la météo hors ligne.
  Ce repli est une estimation qui reste figée tant que la météo ne revient pas ;
  il ne rend pas les autres conditions d'état ni les déclencheurs historiques actifs.
- Exécution : parcours du graphe depuis le déclencheur, **branches dans l'ordre des liens**
  (qui fait partie de ce qu'on valide ; la position à l'écran n'y est pour rien), 100 étapes
  maximum. Chaque run a un jeton enfant de celui de l'automatisme : l'éteindre annule tout,
  files d'attente comprises ; un run en file revérifie qu'il est toujours la version validée.
- Chaque étape est journalisée (`data/automation-runs.jsonl`, 500 gardés, détails tronqués) et
  diffusée en direct (`/api/automations/live`) : l'éditeur colore les nœuds.
- Notifications : `maison` = événement `notice` du hub (toast dans le dashboard) ;
  `voix` = dit à voix haute par chaque enceinte qui sait annoncer (point `announce` du
  Sonos, commande d'automatisme au journal) ;
  `telegram` = une commande (titre, ou nom de l'automatisme, puis le message) sur chaque
  point `notify` inscriptible, c'est-à-dire l'appareil du pilote Telegram
  (`integrations/telegram/`), journalisée au nom de l'automatisme ;
  `telephone` = la même commande sur chaque point `push` inscriptible (l'appli Moli, et
  l'appareil du pilote Pushover, `integrations/pushover/`).
  Un canal demandé qui ne joint personne (aucun point `notify`, aucun téléphone appairé,
  aucune enceinte) envoie le message dans la maison, pour ne jamais le perdre ; un message
  arrivé sur le téléphone n'y est pas affiché en plus.
- Image jointe (`image`) : l'id d'un appareil qui donne des images (une caméra), jamais une
  adresse libre ; la vérification refuse tout autre appareil. Quand le message part sur
  Telegram ou par téléphone, le moteur demande **une** image au hub (le même instantané pour
  tous les points), 5 s au plus ; en retard ou en panne, le texte part seul et l'étape le dit
  (« sans l'image de … »), sans échouer. L'image va au pilote à côté de la commande
  (`Hub::command_with_image`, champ `attachment` de `CommandRequest`) : même garde, même
  journal (le texte seul, jamais l'image), rien sur disque. Telegram l'envoie en photo,
  Pushover en pièce jointe, chacun **à côté de la file de son pilote** (un envoi d'image peut
  durer plus que les 5 s qu'attend le hub : les ordres suivants n'en pâtissent pas ; l'étape
  est faite dès que l'ordre est accepté, un échec est dit à la maison) ; l'appli Moli reçoit le
  texte seul. Un ordre retenu pour un
  humain part sans l'image une fois accepté.
- Caméra d'une pièce protégée (ou d'un appareil protégé) : son image ne sort jamais sans une
  personne. La vérification la **refuse** (erreur, donc aucune validation possible, même avec
  une clé d'administration), sauf si une personne l'a écrite à la main dans
  `[guard] notify_images` (`moli.toml`, aucune route ni page ni outil MCP ne la change) : une
  caméra de garage qui filme l'allée, par exemple. Même listée, elle compte parmi les pièces
  protégées de l'automatisme : un adulte valide en le sachant, et le résumé dit « avec
  l'image de … ». La pièce est **relue à l'envoi** : une caméra déplacée depuis dans une pièce
  protégée, et non listée, laisse partir le texte seul (l'étape et le journal disent
  pourquoi). La liste ne vaut que pour les messages : instantanés MCP, tableau de bord et
  télé gardent leurs règles. Une entrée qui n'est pas une caméra est signalée au démarrage
  (`check-config` refuse ce qui n'a pas la forme d'un id d'appareil). Telegram n'envoie pas
  plus de deux photos à la fois, les suivantes attendent leur tour.
- Persistance : `data/automations.json` écrit à part, `fsync`, puis renommé ; version
  précédente en `.bak` ; un fichier abîmé est mis de côté et Moli repart sur le `.bak`.

## Surfaces

- REST (détail dans [api.md](api.md)) : `GET/POST /api/automations`,
  `GET/PUT/DELETE /api/automations/{id}`, `POST …/{id}/approve {fingerprint}` (humain),
  `…/{id}/enabled {on, fingerprint}` (allumer = valider ; éteindre : tout le monde),
  `…/{id}/restore` (humain), `…/{id}/run {fingerprint}` (humain), `…/{id}/test` (à blanc),
  `POST /api/automations/check` (validation + phrase en français), `…/draft` (Moli),
  `…/import` (HA, humain), `GET …/runs`, `GET …/live` (SSE).
- MCP : `list_automations`, `get_automation`, `save_automation_draft` (brouillon non
  validé, documentation du format dans la description de l'outil), `test_automation`.
- Moli (conversation) : « préviens-moi quand… » → brouillon + carte « Valider ».

## Éditeur (onglet « Automatismes »)

- **Liste** : barre « Décris-le à Moli », idées prêtes en un clic, cartes (phrase en
  français, interrupteur, état Actif / À valider / Coupé / À corriger, dernière exécution),
  section repliable « Importés de Home Assistant », fil « Ce qui s'est passé ».
- **Éditeur** (`web/src/maison/auto/`) : canevas façon n8n (glisser, relier depuis un port ;
  lâcher dans le vide = ajouter une étape là ; zoom à la molette ou au pincement ; rangement
  automatique ; Suppr), panneau de réglage (appareil choisi par nom et pièce avec sa valeur
  actuelle, valeur adaptée au type, jours, durées, conditions), phrase écrite par le serveur
  en direct, « noms donnés dans Moli » (nom d'origine et identifiant de chaque appareil
  renommé, à vérifier avant de valider), problèmes signalés sur les nœuds, « Modifier avec Moli », essai à blanc,
  exécutions avec surlignage, nœuds qui s'allument en direct, validation par code PIN.

## Moli, le créateur

Voir [moli.md](moli.md) : une phrase → un graphe (JSON à schéma strict, vérifié, un tour de
correction), modèle `builder_model` (gpt-4.1), 5 à 9 s ; inventaire complet ; outil
`automation` dans la conversation.

## Import de Home Assistant

`tools/home-assistant/ha-automations-export.py` → `POST /api/automations/import`. Essai sur
un HA réel : 86 des 90 automatisations traduites en brouillons (61 sans erreur), dans leur
section repliable, **à relire** (quelques minuteries avaient une attente en double : consigne
corrigée depuis). Les présences par zone deviennent « à lancer à la main » faute d'appli
mobile ; les annonces Sonos deviennent « prévenir la maison ».

Garde-fous de l'import (détail dans [moli.md](moli.md)) :

- lancer un import exige une **session humaine** (PIN) du client qui appelle, sinon `403` ;
- chaque traduction passe par le **même sas que la conversation** (`admit()`, en laissant
  10 tours de la fenêtre à la famille) ; doublons écartés par nom enregistré et par SHA-256
  du YAML ; le plafond de 400 (existants + à traduire) est vérifié avant toute dépense ;
- **lien avec HA** : l'export garde l'identifiant HA (`ha_id`) ; la note du brouillon dit de
  quelle automatisation HA il vient et qu'il faut **désactiver l'original dans HA en le
  validant**, sinon les deux agissent. L'éditeur affiche ce début de note en avertissement
  (style `.warn`, comme la pièce protégée) tant que l'import n'a jamais été validé, et le
  rappelle après validation ; la section « Importés de Home Assistant » de la liste le dit
  aussi, et l'interrupteur d'une carte importée le rappelle en validant.

## Plus tard

Annonces vocales Sonos (TTS + `audioClip`), présence
(appli mobile), suggestions d'automatismes tirées de l'historique, Telegram testé en réel.
