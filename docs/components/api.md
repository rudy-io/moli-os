# Surfaces externes : REST, SSE, MCP, CLI (`crates/moli-api`, `crates/moli-os`)

Référence de tout ce qu'un humain, un script ou un agent peut appeler de l'extérieur.
Sources : `crates/moli-api/src/*.rs`, `crates/moli-core/src/event.rs`,
`crates/moli-runtime/src/{hub.rs,guard.rs}`, `crates/moli-os/src/{main.rs,config.rs}`.
Les autres composants sont décrits à côté : [automatismes.md](automatismes.md),
[moli.md](moli.md), [historique-energie.md](historique-energie.md), [dashboard.md](dashboard.md).

Conventions de ce document : tous les horodatages sont en **millisecondes depuis l'epoch**
(UTC) ; un « point » s'écrit `<device_id>/<clé>` (ex. `z2m:0x00124b0000000001/state`) ; un
`device_id` s'écrit `<instance>:<id natif>` (le `/` y est interdit, remplacé par `_`).

---

## 1. Principes

### 1.1 Un seul routeur, un seul port

`crates/moli-api/src/lib.rs` (`router()`) sert **toutes** les surfaces sur le même port
(`[server] listen`, défaut `0.0.0.0:8790`) :

| Préfixe | Surface |
|---|---|
| `/api/*` | REST (JSON) |
| `/api/events`, `/api/automations/live` | flux SSE (server-sent events) |
| `/mcp` | Model Context Protocol, transport « streamable HTTP » (rmcp) |
| tout le reste | dashboard Svelte embarqué dans le binaire (`web/dist`, repli SPA sur `index.html`) ; un chemin `/api/...` inconnu répond `404` sans corps |

Détails transverses :

- HTTP/1.1 uniquement (axum compilé avec la seule fonctionnalité `http1`), compression
  gzip/brotli sur les réponses.
- Pas d'en-têtes CORS. Les routes JSON exigent `content-type: application/json` (sinon
  `415`, rejet natif d'axum) : avec le cookie `SameSite=Strict`, c'est ce qui empêche une
  page web étrangère d'écrire dans la maison (CSRF).
- Taille de corps : **256 Ko** pour tout le JSON ; 4 Mo pour `/api/assistant/listen`
  (voix) et `/api/automations/import` (export HA). Au-delà : `413`.
- Bornes : un point fait au plus 256 caractères, un acteur déclaré 64 (au journal, sans
  caractère de contrôle), un texte de valeur 4 000 (`MAX_TEXT`) ; une commande hors bornes
  est refusée et journalisée sans son contenu.
- **Débit** (`limit.rs`), par appelant et par tranche de 10 s, sur ce qui écrit seulement :
  `POST /api/command` et `PUT /api/labels/*` 30 (100 depuis le dashboard, un curseur envoie
  beaucoup de valeurs), `POST /api/approvals/*` 30, `POST /mcp` 120. Au-delà : `429`.
- Demandes d'autorisation : 50 en attente au plus (`MAX_PENDING`), 32 par appelant
  (`MAX_PENDING_PER_CALLER`, une ambiance sur 32 lampes y tient). Une nouvelle demande ne
  remplace que celle du **même appelant**, pour le même point et la même origine (la carte
  affichée est toujours sa dernière) : deux personnes qui demandent la même chose gardent
  chacune la sienne. L'appelant est celui que la maison a reconnu (`Caller::asker` : la
  personne quand elle est connue, sinon la clé de l'appelant, voir 1.2 bis), jamais l'`actor`
  déclaré ; il est gardé à côté de la demande, jamais diffusé (ni `/api/events`, ni
  `/api/approvals`). Au-delà de 32, la plus ancienne de cet appelant cède sa place ; au-delà
  de 50, celle de l'appelant qui en tient le plus, la nouvelle comptée (à égalité, celle qui
  attend depuis le plus longtemps) : un flot ne chasse jamais la demande d'un autre qui en
  tient moins que lui. Une demande expirée part avant d'être comptée. Les ordres dont
  l'appelant est inconnu (ceux que la maison donne d'elle-même) comptent comme un seul
  appelant, sans limite propre : entre eux, la règle d'avant (même point et même origine, la
  plus ancienne cède au-delà de 50). Journal : `remplacée par une demande plus récente`, ou
  `cédée à une demande plus récente : trop de demandes en attente`. Sur le réseau local, la
  clé est l'adresse : une machine qui en prend plusieurs (toute adresse libre du réseau ; en
  IPv6, si Moli y écoute, bien davantage) compte pour autant d'appelants, ici comme pour le
  débit et les flux en direct (`SECURITY.md`). Un ordre MCP arrivé sans son appelant (jamais
  par la route `/mcp`, où `identify` passe avant) laisse un avertissement dans les logs du
  serveur : `MCP order without its caller`.
- À l'arrêt (SIGTERM / Ctrl-C), les flux SSE se ferment : l'arrêt n'attend jamais un
  tableau de bord ouvert.
- Il n'y a **pas d'authentification en lecture** : tout client qui passe la garde `Host`
  lit l'état, le journal, l'historique, l'énergie. Seules certaines écritures exigent un
  humain (voir 1.3).

### 1.2 Garde `Host` (anti DNS-rebinding)

`crates/moli-api/src/guard.rs`, middleware posé sur **chaque** route (REST, SSE, MCP,
dashboard). Une page web peut faire envoyer des requêtes à ce serveur par un navigateur du
réseau local, mais ne peut pas forger l'en-tête `Host`.

- Acceptés : `localhost`, `127.0.0.1`, `::1`, toute adresse IP écrite telle quelle (le
  rebinding DNS passe par un **nom** que l'attaquant contrôle, jamais par une IP), plus chaque
  entrée de `[server] allowed_hosts` dans `moli.toml`.
- Comparaison insensible à la casse, port retiré des deux côtés (`maison.lan:8790`,
  `[fe80::1]:8790` et `maison.lan` sont équivalents).
- `Host` absent ou inconnu : `403` texte brut `host not allowed (add it to
  server.allowed_hosts)`.
- La validation d'hôte propre à rmcp est désactivée (`disable_allowed_hosts()`) : c'est
  cette garde unique qui protège aussi `/mcp`.

Ce n'est pas une authentification : c'est une protection contre les sites tiers.

### 1.2 bis Qui appelle (`crates/moli-api/src/caller.rs`, `access.rs`)

Juste derrière la garde `Host`, le middleware `identify` établit **une fois par requête**
qui est au bout du fil (`Caller`) :

| `via` | Quand | Clé de session (`Caller::key`) |
|---|---|---|
| `local` | client en boucle locale, **sans** en-tête Cloudflare | l'adresse |
| `lan` | adresse privée, lien local ou ULA (IPv4 mappée ramenée en IPv4) | l'adresse |
| `access` | requête venue par le tunnel (en-têtes `cf-ray` / `cf-connecting-ip` **depuis la machine elle-même**) **et** assertion `Cf-Access-Jwt-Assertion` valide : signature RS256 vérifiée contre les clés publiques de l'équipe (`https://<team>.cloudflareaccess.com/cdn-cgi/access/certs`, rafraîchies au plus une fois par minute, gardées si Cloudflare est injoignable), audience = l'application, émetteur = l'équipe, non expirée (60 s de tolérance), e-mail présent | `access:<e-mail>` |
| `outside` | tout le reste : tunnel sans assertion valide, adresse publique, appareil du réseau qui imite Cloudflare. **Refusé (403) sur toutes les routes.** | `cf:<ip>` ou l'adresse réelle |

Un appareil relié au réseau de la maison par un VPN (WireGuard, par exemple) arrive avec
une adresse privée : c'est un appelant `lan`, du foyer, sans Cloudflare ni aucun tiers.
C'est le cas, par exemple, d'un téléphone hors de la maison. Donner l'accès au VPN,
c'est donc donner l'accès du foyer.

Le tunnel se termine sur la machine elle-même : sans assertion valide, une requête venue
par Cloudflare est une **inconnue**, jamais `local` ni `cli`. Sans `[server.access]`
dans `moli.toml`, personne n'est reconnu par Cloudflare. Les en-têtes de Cloudflare ne
comptent que venus de la machine elle-même (le tunnel) : un appareil du réseau local qui
en ajoute est une inconnue, refusée, et sa clé reste son adresse réelle (il ne peut pas
s'en choisir une pour échapper au blocage du PIN). Exemple : `maison.example.org`, une
application Access dont la politique n'admet que les e-mails du foyer.

La règle Access peut survivre à un séjour ou à une personne. Une assertion valide dont
l'e-mail est celui d'une personne **qui n'est plus de la maison** (invité dont le séjour
est fini, personne retirée, e-mail retiré de sa fiche) devient `outside` : refusée, jamais
le foyer. Moli garde pour cela les e-mails retirés dans `data/former-emails.json`, à part
pour qu'une version antérieure lise toujours `people.json` ; un e-mail redonné à quelqu'un
lui revient, et un propriétaire de `[server.access] owners` qu'on a retiré n'est pas recréé
au démarrage. Si ce fichier est illisible, Moli fait comme avec `known_only` et ne le
réécrit pas. Un e-mail que la maison n'a jamais eu reste le
foyer, comme la règle Access le dit, sauf avec `[server.access] known_only = true` : dès
que la maison a des personnes, seuls leurs e-mails entrent. Les e-mails retirés avant
cette version ne sont pas connus : les ôter de la règle Access, ou passer `known_only`.

### 1.3 Origine d'une action

Chaque écriture porte une `Origin` (`crates/moli-core/src/event.rs`), décidée **par le
serveur**, jamais déclarée librement :

| Origine | Attribuée quand | Surface |
|---|---|---|
| `ui` | en-tête `x-moli-origin: ui` **et** une session humaine valide (cookie `moli_session` ouvert par PIN, même `Caller::key`, moins de 30 jours) | dashboard |
| `household` | en-tête `x-moli-origin: ui` **sans** session, depuis le foyer (`lan`, `local`, `access`), si `[guard] dashboard = "trusted"` (défaut). N'importe quel programme du réseau peut l'envoyer : la garde le traite comme une personne **sauf** dans une pièce protégée, sur un point `Control` (machine) et pour sortir un appareil d'une pièce protégée, où l'ordre attend le code (202). Les heures calmes ne le retiennent pas | dashboard sans code |
| `cli` | en-tête `x-moli-origin: cli` **et** `via = local` (jamais à travers le tunnel) | scripts sur la machine |
| `api` | tout le reste en REST : pas d'en-tête, valeur inconnue, `ui` sans session, `cli` depuis le réseau, `mcp`… | scripts, applications |
| `mcp` | tout appel d'outil MCP | agents |
| `assistant` | ordres donnés par Moli pendant `POST /api/assistant`, **quel que soit** l'interlocuteur (acteur `Moli`) | conversation du dashboard |
| `automation` | actions d'un automatisme dont un humain a validé cette version exacte (acteur = nom de l'automatisme) | moteur d'automatismes |
| `system` | expiration d'un ordre retenu, opérations internes | cœur |

La fonction `origin()` de `crates/moli-api/src/rest.rs` s'applique à
`POST /api/command`, `POST /api/ambiance`, `PUT /api/labels/{id}`, à l'impression et au
lancement d'un automatisme (acteur au journal, pour `ui` et `household` : `tableau de bord
(<e-mail ou adresse>)`, établi par le serveur ; un `actor` envoyé par le client n'est
gardé que pour les autres origines). **Ce qui engage** exige une session humaine (PIN),
même depuis un dashboard de confiance : `POST /api/approvals/{id}` (libérer ce qu'un agent
a demandé), valider / allumer / restaurer / supprimer un automatisme, l'image d'une caméra
de pièce protégée, une pièce protégée ou une machine. Lancer un automatisme validé sans
code n'est permis que si aucune de ses actions n'atteint une pièce protégée ou une
machine. Décision D0 du 3 oct., resserrée le 12 oct. : la famille commande sans code hors
des pièces protégées ; le PIN sert à valider, à autoriser, et pour les chambres. Sur le
tableau de bord Maison, un ordre retenu ouvre la feuille du code ; une fois le code tapé
(session de 30 jours sur ce navigateur), tout passe directement.

**Navigateurs** (`crates/moli-api/src/guard.rs`) : une écriture (`POST`, `PUT`, `DELETE`…)
dont l'en-tête `Origin` désigne un autre hôte, ou que le navigateur marque `Sec-Fetch-Site:
cross-site`/`same-site`, est refusée (403). Chaque réponse porte `X-Frame-Options: DENY`,
`Content-Security-Policy: frame-ancestors 'none'`, `X-Content-Type-Options: nosniff` et,
sous `/api/`, `Cache-Control: no-store` quand la route n'en dit pas d'autre.

`GET /api/session` renvoie `human`, `pin_configured`, `locked`, et aussi `trusted` (ce
dashboard commande sans code), `via` et `who` (l'e-mail reconnu par Access).

**Sessions humaines** (`crates/moli-api/src/session.rs`) :

- Le code : celui choisi dans le tableau de bord (gardé chiffré, il l'emporte), sinon
  `MOLI_UI_PIN` ou `MOLI_UI_PIN_FILE`, jamais dans un fichier de config. Moins de 4 caractères :
  sessions humaines désactivées (personne n'est humain, les ordres retenus ne peuvent
  qu'expirer).
- Une maison **qui n'a jamais eu de code** (aucun choisi, rien dans l'environnement, aucune
  session jamais gardée), avec un coffre : un code d'installation à usage unique, valable une
  heure, écrit dans les journaux ; `POST /api/session/setup {code, pin}` choisit le code de la
  maison (6 chiffres au moins sans propriétaire Access, 4 sinon) et ouvre la session ; la
  maison en est avertie. Une maison qui a perdu son code ne se rouvre jamais ainsi.
- Changer le code (`PUT /api/session/pin {pin, current?}`) : le propriétaire Access librement ;
  dans une maison sans propriétaire qui puisse se connecter (mot de passe, ou e-mail derrière
  Access), quiconque prouve le code actuel (mêmes verrous). La maison en est avertie, toutes
  les sessions se ferment. Sans `[server.access]`, un e-mail n'ouvre rien : un propriétaire
  qui n'a qu'un e-mail ne compte pas, le code garde la main (avertissement au démarrage).
  Retirer Access d'une maison dont les propriétaires n'ont pas de mot de passe rend donc la
  gestion des personnes au code.
- Cookie `moli_session` : `HttpOnly; SameSite=Strict; Path=/; Max-Age=2592000` (30 jours),
  lié à la clé de l'appelant qui l'a ouvert : son adresse sur le réseau local, son e-mail
  à travers Access (l'adresse publique d'un téléphone change sans arrêt). Un cookie volé
  est inutile ailleurs.
- Seul le SHA-256 du jeton est conservé, dans le coffre chiffré (`core/ui_sessions`), avec
  une empreinte du PIN : changer le PIN ferme toutes les sessions. 20 sessions au plus
  (la plus ancienne est évincée).
- 5 échecs depuis un même appelant : blocage 15 min, doublé à chaque récidive jusqu'à
  24 h. Le blocage est **par appelant** : un agent ne peut pas deviner le PIN.
- En plus, **20 codes faux en une heure depuis le foyer** (réseau de la maison, cette
  machine, Access) suspendent une heure la connexion par code du foyer, avec un avis (les
  commandes du foyer, elles, marchent toujours) : personne ne devine le code en changeant
  d'adresse. Internet (mots de passe, invitations, personnes connectées de là) a son propre
  budget de 20, avec son avis, et ne suspend jamais le code du foyer. Une session déjà
  ouverte n'est jamais touchée.
- Débits : `/api/session` 10 essais / 10 s par appelant ; Moli (`/api/assistant`) et les
  images de plan 20 / 10 s. Le budget large du tableau de bord (100 commandes / 10 s) ne
  vaut que pour le foyer, pas pour un simple en-tête.

### 1.4 Qui la garde croit

`crates/moli-runtime/src/guard.rs` (`GuardPolicy::check`). La politique vit dans
`[guard]` de `moli.toml`, éditée par des humains seulement : aucune surface ne la modifie.

| Origine | Verdict |
|---|---|
| `ui`, `system`, `automation` | toujours obéi |
| `api`, `mcp`, `cli`, `assistant` | **retenu** (approbation humaine) si l'une des règles ci-dessous s'applique, sinon exécuté |

Règles, dans l'ordre :

0. **Code à chaque fois** (`[[guard.code_each_time]]` : `point`, `values` ; aucune valeur =
   toutes) : cet ordre est retenu **même venant d'une personne avec sa session** (désarmer
   l'alarme : `point = "alarme:maison/mode"`, `values = ["off"]`). Raison `le code de la
   maison, à chaque fois` ; la demande porte `code: true`. La valider exige le code dans la
   décision (`pin`), vérifié à ce moment, avec le même verrouillage que la connexion, et
   seulement pour une personne en session (sans session : `403`, aucun code essayé) ; sans
   lui, `401` et la demande reste en attente. La valeur se compare par son sens (`0`, `0.0`
   et `"0"` sont un même nombre), telle que l'appareil la recevra. Seul un automatisme validé
   y échappe, et c'est pourquoi **valider ou allumer un automatisme qui porte un tel ordre**
   (`set` sur une de ces valeurs, `toggle` sur le point) **demande le code** (`pin` dans
   `/approve` ou `/enabled`, `401` sans lui) ; le tableau de bord sans code ne le lance pas.
   Les ordres du système (scènes, luminaires, charges pilotées) sont retenus comme les
   autres ; une scène ou une charge qui viserait un tel ordre est refusée dès la lecture de
   `moli.toml`.
0 bis. **Ce que les agents peuvent** (`[[guard.agents_may]]` : `point`, `values`) : un ordre qu'une
   personne a permis aux agents dans le fichier (armer l'alarme à la voix : `point =
   "alarme:maison/mode"`, `values = ["home", "night", "away"]`) passe sans personne pour la commande
   ou l'appareil protégé ; les pièces protégées et les heures calmes valent toujours. Jamais réglable
   depuis un écran ni l'API.
1. **Pièce protégée** (`protected_rooms`) : l'appareil, ou un membre s'il s'agit d'un
   groupe, est dans une pièce protégée. Toutes ses pièces comptent : l'étiquette de
   l'utilisateur **et** la pièce native (Hue…). Comparaison insensible à la casse, aux
   espaces multiples et aux accents (« chambre bebe » = « Chambre bébé »).
   Raison affichée : `pièce protégée (<pièce>)`.
   **Appareil protégé** (`protected_devices`, ids) : même règle quelle que soit la pièce,
   sur tous ses points, ou un membre s'il s'agit d'un groupe. Un id inconnu est signalé
   dans `guard.unmatched_protected_devices` et dans les logs. Raison : `appareil protégé (<nom>)`.
   **Valeur protégée** (`protected_points`, `"<appareil>/<clé>"`) : la même règle pour une seule
   valeur d'un appareil (la prise derrière un ordinateur ou un congélateur, qu'un geste ou une
   phrase mal comprise ne doit pas couper), quelle que soit la pièce ; les autres valeurs du
   même appareil (les autres prises d'une multiprise) restent libres. Le dashboard sans code
   attend lui aussi. Une entrée sans `/` est refusée au démarrage. Raison : `valeur protégée par
   la maison : un humain décide`.
2. **Appareil sans pièce** (`protect_unassigned = true`) : raison `appareil sans pièce
   connue`.
3. **Mode `pin`** (`dashboard = "pin"`) : tout ordre est retenu, quels que soient la pièce
   et l'heure. Raison `code demandé pour chaque commande (mode pin)`. `cli` n'y échappe
   pas : son en-tête n'est cru que depuis la machine elle-même, mais tout programme de la
   machine peut l'envoyer ; qui l'administre vraiment change `moli.toml`. `assistant` non
   plus : les messages de Moli (récapitulatif, message à la porte, « dis à la maison »)
   attendent eux aussi le code, comme aux heures calmes.
4. **Heures calmes** (`quiet_hours` : `from`, `to` en `HH:MM` dans le fuseau de la maison
   (`[server] timezone`), `rooms` facultatif ; liste vide = toute la maison) : la fenêtre peut passer minuit, `from == to`
   = toute la journée, l'heure d'été est suivie. Raison `heures calmes (21:00 → 07:30)`.
   Exception, coupée par défaut : `voice_lights = true` laisse un satellite vocal physique
   allumer ou éteindre une lumière pendant les heures calmes ; les règles 0 à 3 valent
   toujours ([SECURITY-MODEL.md](../SECURITY-MODEL.md), « les lumières à la voix »).
   `guard.voice_lights` n'apparaît dans l'état de la garde que s'il est allumé.

Règles annexes :

- **Étiquettes** : une origine autre que `ui`/`system` ne peut pas changer la **pièce**
  d'un appareil situé dans une pièce protégée, sans pièce (si `protect_unassigned`), ou
  dans une pièce visée par des heures calmes ciblées (sinon un agent renommerait la pièce
  d'une lampe de chambre, puis la commanderait). **Nom** : un agent peut nommer un appareil
  qui n'en a pas encore (onboarding), jamais **renommer** un appareil déjà nommé (la phrase
  qu'un humain valide parle de ce nom). Refus : `403`. Nom et pièce sont nettoyés (pas de
  caractère de contrôle, espaces simples) et bornés à 60 caractères (`MAX_LABEL`).
- **Images** : caméra dans une pièce protégée = image réservée à une session humaine
  (REST) et toujours refusée en MCP. Les heures calmes et `protect_unassigned` ne
  s'appliquent pas aux images (voir § 7).
- **Pièces protégées orphelines** : une pièce protégée qui ne correspond à aucun appareil
  est signalée dans `guard.unmatched_protected_rooms` et dans les logs (protection qui ne
  s'applique plus, après un renommage côté Hue par exemple).

### 1.5 Ordres retenus et approbation humaine

Chemin d'une commande (`Hub::command`, `crates/moli-runtime/src/hub.rs`) :

1. **Validation d'abord** : le point existe, il est inscriptible, la valeur respecte sa
   spécification (type, bornes, valeurs d'énumération ; les nombres sont normalisés en
   flottant). Une valeur invalide est refusée même dans une pièce protégée.
2. **Garde** : si la commande doit être retenue, une demande est créée :
   - `id` unique, jamais réutilisé d'un redémarrage à l'autre (≥ horodatage ms courant) ;
   - `expires` = +10 minutes ;
   - nom de l'appareil, nom natif et pièces **figés au moment de la demande** (renommer
     l'appareil ensuite ne déguise pas ce que l'humain approuve) ;
   - l'appelant (`Hub::command_from`) gardé à côté : la demande ne remplace que la sienne,
     pour le même point et la même origine (limites en 1.1) ;
   - événement `approval_requested`, entrée de journal au résultat `pending`.

   Réponse REST : **`202 Accepted`** `{"ok": false, "pending": <id>, "reason": "..."}`.
   Réponse MCP : succès avec `status: "awaiting_human_approval"` (voir § 4).
3. **Sinon** : envoi au pilote propriétaire, attente de sa réponse (5 s), entrée de
   journal. Le pilote confirme l'**envoi** ; la confirmation d'état arrive par l'événement
   `state` suivant.

Décision humaine : `POST /api/approvals/{id}` avec `x-moli-origin: ui`, le cookie de
session, et le corps `{"approve": true|false, "point": "<point affiché sur la carte>",
"pin"?: "<code>"}` (`pin` exigé pour une demande `code: true` ; faux : `401`, trop
d'essais : `429`).

| Contrôle | Échec |
|---|---|
| origine `ui` (session valide, même IP) | `403` `only a human, from the dashboard, can decide` |
| la demande existe encore | `410` `unknown or already decided request` |
| le point envoyé est celui de la demande | `409` `this request is about another point than the one shown` |
| la demande n'a pas expiré | `410` `request expired` |
| (approuvée) l'ordre part maintenant | erreurs de commande (`422`, `503`, `504`, `502`…), demande consommée quand même |

Puis événement `approval_resolved` et entrée de journal `approval` (origine `ui`, acteur
`tableau de bord`). Toutes les 15 s, la maintenance expire les demandes échues
(`decision: "expired"`, origine `system`). Les demandes en attente vivent **en mémoire** :
un redémarrage les efface.

### 1.6 Journal

Toute écriture est journalisée, réussie ou non (`JournalEntry`, `crates/moli-core/src/event.rs`) :
**qui** (`origin` + `actor`), **par quelle surface** (`origin`), **quoi** (`action`),
**résultat** (`outcome`), durée.

| Champ | Type | Sens |
|---|---|---|
| `id` | entier | croissant, continu après redémarrage |
| `ts` | ms | fin de l'opération |
| `origin` | `ui` `api` `mcp` `cli` `system` `assistant` `automation` | surface |
| `actor` | texte, facultatif | nom déclaré (corps REST `actor`, paramètre MCP `actor`, `Moli`, nom d'automatisme, `tableau de bord`) |
| `action` | objet, voir ci-dessous | quoi |
| `outcome` | `{"result":"ok"}`, `{"result":"err","error":"…"}`, `{"result":"pending","error":"en attente d'autorisation humaine #<id> : <raison>"}` | résultat |
| `duration_ms` | entier | durée |

`action` (étiqueté par `kind`) :

- `{"kind":"command","point":"…","value":…}`
- `{"kind":"label","device":"…","label":{"name":"…","room":"…"}}` (label vide si refus)
- `{"kind":"visibility","device":"…","hidden":true}` (masquage local réversible)
- `{"kind":"driver_added","instance":"…","driver_kind":"airzone","read_only":true}` (installation locale d’une passerelle)
- `{"kind":"driver_configured","instance":"…","driver_kind":"airzone","enabled":false,"read_only":true}` (connexion modifiée ou retrait réversible ; aucune adresse enregistrée dans le journal)
- `{"kind":"approval","request":<id>,"point":"…","value":…,"decision":"approved|denied|expired"}`
- `{"kind":"setting","name":"energy.price","from":…?,"to":…}` : un réglage de la maison changé
  par une personne (aujourd'hui le prix du kWh), avec sa valeur d'avant

Stockage : `data/journal.jsonl` (ajout seul) + les 500 dernières entrées en mémoire.
Lecture : `GET /api/journal`, outil MCP `get_journal`, événements SSE `journal`.

### 1.7 Historique des changements de réglages et « Défaire »

À côté du journal (qui dit ce qui a été tenté), l'**historique des changements**
(`crates/moli-runtime/src/changes.rs`) garde ce qu'un agent ou une personne a changé dans les
réglages, avec de quoi le défaire. Aujourd'hui : l'étiquette d'un appareil (nom, pièce, noms des
prises) et les automatismes (nom, mode, graphe, note ; jamais leur validation ni leur
allumage). Les écritures de la maison elle-même (`system`, `automation`) n'y entrent pas.

| Champ | Sens |
|---|---|
| `id`, `ts` | numéro croissant (continu après redémarrage), heure en ms |
| `origin`, `actor` | qui, par quelle surface (comme le journal) |
| `session` | la session de l'agent : même surface, même nom, même client (session MCP ou connexion), moins de 30 min entre deux écritures. Aucune pour une personne |
| `reason` | pourquoi, la phrase de l'agent (paramètre MCP `reason`, 300 caractères) |
| `target` | `{"kind":"label","device":"…"}` ou `{"kind":"automation","id":"…"}` |
| `before`, `after` | ce que c'était, ce que c'est devenu (`null` : n'existait pas, n'existe plus) |
| `undoes` | les changements que celui-ci défait ; `point` : le point de restauration visé |

**Point de restauration** : avant la première écriture d'une session d'agent, les fichiers de
réglages (`CONFIG_FILES` de `crates/moli-os/src/backup.rs` : `moli.toml`, `labels.toml`,
`home.json`, `automations.json`, `plan.json`…) sont copiés dans `data/restore-points/<id>/`
avec un manifeste au format de `moli-os backup` marqué `config_only` (les 30 derniers sont
gardés). Moli arrêté, `moli-os restore data/restore-points/<id> --force` remet ces fichiers
sans toucher au reste.

**Trois gestes**, chacun passant par les mêmes chemins gardés que le changement qu'il défait
(déplacer un appareil d'une pièce protégée reste à une personne ; un automatisme remis n'est
jamais validé par le geste) et enregistré lui-même comme un changement :

- **défaire un changement** : seulement si personne ne l'a modifié depuis (`409` sinon) ;
- **défaire une session** : chaque chose revient à ce qu'elle était avant que la session y
  touche, sauf ce que quelqu'un d'autre a modifié depuis (laissé, listé dans `skipped`) ;
- **revenir à un point** : tout ce qui a changé depuis le point revient à ce qu'il était,
  quel qu'en soit l'auteur. **Une personne connectée seulement.**

Un agent ne défait jamais le changement d'une personne. Stockage : `data/changes.jsonl` (les
5 000 derniers), compris dans `moli-os backup`. Lecture : `GET /api/changes`, outil MCP
`list_changes`, page « Ce que les assistants ont fait » (`#/historique`, depuis Système).

---

## 2. REST

Base : `http://<hôte>:8790`. Corps et réponses en JSON. Les erreurs émises par les
handlers ont la forme `{"error": "<message>"}` ; les rejets d'extracteurs axum (JSON mal
formé, champ manquant, requête invalide) répondent en **texte brut** (`400`, `415`,
`422`).

Légende « Accès » : **libre** = aucune condition au-delà de la garde `Host` ;
**humain** = session humaine valide (cookie `moli_session` depuis la même IP).

### 2.1 Tableau de toutes les routes

**État, appareils, système**

| Méthode | Chemin | Accès | Entrée | Réponse | Erreurs |
|---|---|---|---|---|---|
| GET | `/api/health` | libre | aucune | `{name:"moli-os", version, stats, guard, drivers}` | aucune |
| GET | `/api/devices` | libre ; un invité : ses pièces seulement (§ 3.1) | aucune | `Snapshot` : `{devices:[DeviceView], drivers:[DriverView], approvals:[ApprovalRequest], guard}` | aucune |
| GET | `/api/devices/{id}` | libre ; un invité : ses pièces seulement | `id` = device_id | `DeviceView` | `404` unknown device ; `403` invité, hors de ses pièces |
| POST | `/api/devices/{id}/live` | comme `/snapshot` (invités refusés ; **humain** dans une pièce protégée) | `{sdp}` : l'offre WebRTC du navigateur (64 Kio au plus) | `{sdp}` : la réponse de l'appareil ; la vidéo va ensuite de l'appareil au navigateur, sans passer par Moli (au réseau de la maison seulement : l'adresse du navigateur vue par Moli est passée à l'appareil) | `400` pas une offre ; `403` ; `404` appareil inconnu / pas de vidéo en direct ; `502` pas de réponse en 10 s ou échec |
| GET | `/api/devices/{id}/snapshot` | libre ; **humain** si la caméra est dans une pièce protégée | aucune | image brute, `content-type` de la caméra, `cache-control: no-store` | `403` pièce protégée ; `404` appareil inconnu / pas une caméra ; `502` pas d'image en 20 s ou échec |
| GET | `/api/home` | libre | aucune | contenu de `data/home.json` (disposition du dashboard famille), `{}` si absent ; chaque pièce avec `outside` (dehors ou non), et en fin de `rooms` les pièces extérieures que seuls les appareils ou le Plan nomment (`"added": true`) | `500` JSON invalide |
| POST | `/api/home/cards/{name}` | **humain** | aucune | `{home}` : la carte (`custom:<id>` ou une carte de l'Accueil) mise sur l'Accueil, à la fin de `home.json` › `home` (sans liste, déjà là) ; journalisé | `403` ; `409` sans `home.json` lisible ; `422` carte inconnue |
| DELETE | `/api/home/cards/{name}` | **humain** | aucune | `{home}` : la carte retirée de l'Accueil (sans liste, une est écrite : l'Accueil d'avant sans elle) ; seule `home` change, écrite comme les autres réglages de `home.json` ; journalisé | `403` ; `409` ; `422` |
| DELETE | `/api/home/custom/{id}` | **humain** | aucune | `204` : une carte de la maison supprimée, de `cards` et de `home` (un agent le demande par `delete_card`, une personne décide) ; journalisé (`home.cards.<id>`) | `403` ; `404` carte inconnue ; `409` sans `home.json` lisible |
| POST | `/api/home/custom/{id}/keep` | **humain** | aucune | `204` : la carte reste, la demande de suppression d'un agent (`delete_asked`) est retirée ; journalisé (`home.cards.<id>.delete_asked`) | `403` ; `404` ; `409` |
| POST | `/api/famille/propositions/{id}/ajouter` | humain (pas un invité) | aucune | l'événement qu'un agent a proposé (`propose_calendar_event`) entre au calendrier de la famille, tel qu'il a été lu ; renvoie le carnet ; journalisé | `403`, `404` déjà décidé |
| DELETE | `/api/famille/propositions/{id}` | humain (pas un invité) | aucune | la proposition est refusée et disparaît ; renvoie le carnet ; journalisé | `403`, `404` déjà décidé |
| GET | `/api/calendars` | foyer (pas un invité) | aucune | les 12 mois à venir des pilotes `calendar` : `{today, until, calendars:[{instance, id, name, quiet, read, problem?, events:[{name, first, last}], more}], holidays:[{day, name}]}` (dates `AAAA-MM-JJ`, jours inclus ; 200 événements au plus par calendrier) ; listes vides sans pilote | aucune |
| GET | `/api/system` | libre | aucune | `{version, timezone, stats, drivers, bricks, surfaces, perf, coverage}` (carte du système, § 2.3) | aucune |
| GET | `/api/bench` | libre | aucune | `data/bench.json` tel quel (comparaison avec Home Assistant, écrite par un script côté hôte, hors de ce dépôt) | `404` no comparison available yet |

**Commandes, étiquettes, approbations, journal**

| Méthode | Chemin | Accès | Entrée | Réponse | Erreurs |
|---|---|---|---|---|---|
| GET | `/api/integrations/tuya-cloud` | libre | aucune | `{instances:[{instance, configured}]}` (jamais les clés) | aucune |
| PUT | `/api/integrations/tuya-cloud` | **humain** | `{access_id, access_secret, instance?}` (lettres et chiffres) | `{stored, instance}` ; le pilote redémarre avec elles en moins d'une minute | `403` ; `404` pas de pilote tuya ; `422` pas des clés Tuya ; `500` coffre |
| POST | `/api/integrations/airzone/discover` | **humain**, origine `ui`, invités refusés | `{}`, champs inconnus refusés, 1 Kio maximum | `{gateways:[{host,port,tls_fingerprint,mac,gateway_type,api_version,firmware,systems,zones,incomplete,read_only:true,existing_instance,existing_enabled}],scanned,target_count,incomplete}` | `403` session ; `422` saisie ; `429` recherche en cours ou trop récente ; `503` indisponible |
| POST | `/api/integrations/airzone/probe` | **humain**, origine `ui`, invités refusés | `{instance,host,port,tls_fingerprint?}` | `{instance,mac,gateway_type,api_version,firmware,systems,zones,incomplete,read_only:true}` | `403` session ; `409` doublon ; `422` saisie ; `429` occupé ; `502` vérification ; `503` indisponible |
| POST | `/api/integrations/airzone` | **humain**, origine `ui`, invités refusés | même saisie + `expected_mac` issu de la vérification | `{instance,stored:true,read_only,already_installed}` ; nouvel ajout en lecture seule, reprise idempotente avec le mode courant ; sans garantir la disponibilité réseau | mêmes refus ; `409` identité modifiée ; `500` sauvegarde |
| GET | `/api/integrations/airzone` | **humain**, origine `ui`, invités refusés | — | `{gateways:[{instance,host,port,tls_fingerprint,mac,enabled,source,read_only,running,configuration_lock,temporary_revocation}]}` ; inclut les entrées TOML et les passerelles retirées | `403` session ; `429` occupé ; `503` indisponible |
| POST | `/api/integrations/airzone/{instance}/probe` | **humain**, origine `ui`, invités refusés | saisie de connexion avec la même `instance` | même aperçu ; exige l’identité matérielle existante | `404` inconnue ; `409` identité modifiée ; `503` identité antérieure inconnue |
| PUT | `/api/integrations/airzone/{instance}` | **humain**, origine `ui`, invités refusés | saisie de connexion + `expected_mac` issu de la vérification | même résultat que l’ajout ; met à jour ou réactive en lecture seule | mêmes refus, sauvegarde avant activation |
| POST | `/api/integrations/airzone/{instance}/withdraw` | **humain**, origine `ui`, invités refusés | `{}` | `{instance,stored:bool,enabled:false,read_only}` ; relève arrêtée avant la réponse | `404` inconnue ; `429` occupé ; `503` indisponible ; `stored:false` si le retrait ne peut pas être enregistré |
| POST | `/api/integrations/airzone/{instance}/mode` | **humain**, origine `ui`, invités refusés ; propriétaire + code frais pour activer | `{read_only:bool,expected_read_only:bool,pin?:string}`, champs inconnus refusés, 1 Kio maximum | `{instance,stored:bool,read_only,running}` ; ancien pilote arrêté avant réponse | `401` code incorrect ; `403` session, propriétaire ou code absent ; `409` mode modifié ailleurs, passerelle en pause ou identité modifiée ; `422` saisie ; `429` occupé ; `500` sauvegarde ; `502` vérification ; `503` indisponible ou identité inconnue |
| POST | `/api/integrations/devices/probe` | **humain**, origine `ui`, invités refusés | `{host, key?}` : une IPv4 privée écrite telle quelle ; `key` (128 caractères au plus) seulement quand l'appareil l'a demandée ; 1 Kio maximum | `{status}` : `recognized` (avec `profile, name, manufacturer, model, identity, mac?, key` où `key` dit `none`, `empty`, `known` ou `given`, jamais la clé ; `existing_instance`/`existing_device` s'il est déjà dans la maison), `needs_key` (`manufacturer`), `unknown` ou `silent`. Une lecture par profil candidat, aucune écriture | `403` session ; `422` saisie ; `429` une recherche ou un ajout à la fois, six par 10 s ; `502` délai (45 s) |
| POST | `/api/integrations/devices` | **humain**, origine `ui`, invités refusés | `{host, identity, name, room?, key?}` : l'identité vue à l'aperçu, le nom (60 caractères au plus), la pièce | `{instance, device, labelled}` : l'appareil est redemandé, doit être le même ; clé au coffre (`<instance>/<secret>`), entrée dans `data/devices-added.json`, pilote démarré sans redémarrer Moli, puis nom et pièce posés dès qu'il répond (20 s ; `labelled:false` sinon). Journal : `driver_added` | `409` `identity_changed` ou `duplicate_device` (`existing_instance`) ; `422` saisie, `needs_key`, `not_recognized` ; `429` `busy` (une recherche en cours) ; `502` `silent`, ou `probe_failed` si le pilote ne démarre pas (rien ne reste, clé retirée, `driver_added` en erreur au journal) ; `500` `persistence_failed` (rien d'ajouté, clé retirée) |
| POST | `/api/integrations/matter/pairings` | **humain**, origine `ui`, à la maison seulement | `{code, via, thread_dataset?, instance?}` : le code Matter (11/21 chiffres ou `MT:…`), `via` `network` (déjà sur le réseau, partagé par une autre application) ou `bluetooth` (appareil Thread neuf, Bluetooth relayé par l'écran) ; `thread_dataset` (hex, celui de `ot-ctl dataset active -x`) collé quand le routeur de bordure ne répond pas, gardé au coffre (`<instance>/thread_dataset`) ; 4 Kio maximum | `{id, discriminator?, short?}` : l'ajout part au pilote Matter qui tourne, en mémoire (le code n'est ni écrit ni journalisé), sans redémarrage ; `discriminator`/`short` pour filtrer le balayage Bluetooth. Un ajout à la fois dans la maison | `403` session ; `400` `invalid_via` ; `409` `busy` ; `422` `invalid_code`, `no_thread_network` (ni `otbr` qui réponde ni dataset gardé), `invalid_dataset` ; `503` `no_matter`, `unavailable` |
| POST | `/api/integrations/matter/pairings/{id}` | **humain**, origine `ui`, à la maison seulement | `{reports:[…], events?}` : ce que l'appareil a fait, dans l'ordre (`{type:"connected", advert?}`, `written`, `listening`, `{type:"indication", data}`, `closed` ; octets en base64, 512 au plus chacun, 32 par envoi) ; `events:false` les remet sans attendre ; 64 Kio maximum | `{events:[…]}` : ce qu'il faut faire, attendu jusqu'à 20 s (`{type:"write", data}` à écrire sur C1 avec réponse, `listen` pour activer les indications de C2, `{type:"stage", stage}`, `done`, `{type:"failed", reason}`) ; une seule requête qui attend à la fois garde l'ordre. Un ajout que personne ne suit plus depuis 60 s est abandonné | `403` session ; `400` `invalid_report`, `no_bluetooth` ; `404` `no_pairing` ; `413` `too_many_reports` |
| DELETE | `/api/integrations/matter/pairings/{id}` | **humain**, origine `ui`, à la maison seulement | — | `204` : l'ajout est arrêté (le lien Bluetooth se ferme, l'appairage en cours échoue et se défait) | `403` session |
| GET | `/api/integrations/tesla/{instance}` | **humain**, origine `ui`, invités refusés ; propriétaire | — | `{instance, status, sign_in_url}` (URL de la page de connexion, vide sinon) | `403` session ou non-propriétaire ; `503` pilote non démarré |
| POST | `/api/integrations/tesla/{instance}/sign-in` | **humain**, origine `ui`, invités refusés ; propriétaire + code de la maison frais dans le corps | `{code, pin}`, champs inconnus refusés, 4 Kio maximum | `200` : le code est transmis au pilote en commande **masquée** (jamais journalisée, jamais proposée en approbation) | `401` code incorrect ; `403` session, non-propriétaire, code absent ou désactivé ; `408` délai dépassé ; `422` code vide ; `429` compteur d'essais ou pilote occupé ; `502` refus du pilote ; `503` pilote non démarré |
| POST | `/api/integrations/tesla/{instance}/sign-out` | idem sign-in (le corps ne porte que le code) | `{pin}`, champs inconnus refusés, 1 Kio maximum | `200` : le pilote efface le jeton de rafraîchissement du coffre et repasse en attente | `401` code incorrect ; `403` session, non-propriétaire, code absent ou désactivé ; `408` délai dépassé ; `429` compteur d'essais ou pilote occupé ; `502` refus du pilote (ex. coffre) ; `503` pilote non démarré |

| GET | `/api/integrations/matter/nodes` | **humain**, origine `ui`, propriétaire | — | `{nodes:[{node_id,label,fabric_id,vendor_id,product_id,online}]}` : `node_id`/`fabric_id` en chaîne (entiers 64 bits) ; rien n'est envoyé à l'appareil | `403` session ou propriétaire ; `503` `no_matter` |
| GET | `/api/integrations/matter/nodes/{node_id}/fabrics` | **humain**, origine `ui`, propriétaire | — | `{fabrics:[{fabric_index,fabric_id,node_id,vendor_id,label,active,moli_test_vendor,removal}]}` : `moli_test_vendor` identifie le marqueur partagé `0xFFF1`, pas l'installation créatrice ; `removal` vaut `allowed`, `active`, `third_party` ou `unknown`. La page prévient que d'autres Moli/outils de test utilisent ce marqueur | `403` session ou propriétaire ; `404` `unknown_node` ; `502` `device_unreachable` ; `503` `no_matter` |
| POST | `/api/integrations/matter/nodes/{node_id}/forget` | **humain**, origine `ui`, propriétaire + code frais | `{confirm:true,pin:string}`, champs inconnus refusés, 1 Kio maximum | `{forgotten:bool}` : Moli efface seulement son propre enregistrement ; **rien n'est envoyé à l'appareil**, qui garde le fabric. L'action est journalisée sans code | `401` `invalid_pin` ; `403` session, propriétaire, code absent ou `pin_disabled` ; `404` `unknown_node` ; `422` `confirmation_required` ; `429` `pin_rate_limited` ; `503` `no_matter` |
| POST | `/api/integrations/matter/nodes/{node_id}/fabrics/{fabric_index}/remove` | **humain**, origine `ui`, propriétaire + code frais | `{confirm:true,pin:string}`, champs inconnus refusés, 1 Kio maximum | `{removed:true}` : supprime un fabric marqué `0xFFF1`. La table est relue juste avant ; le fabric actif et les autres identifiants fabricant sont refusés. `0xFFF1` est partagé par Moli et les outils de test Matter : la page avertit que ce marqueur ne prouve pas quelle installation l'a créé. Une réponse incertaine n'est jamais réessayée. L'action est journalisée sans code | `401` `invalid_pin` ; `403` session, propriétaire, code absent ou `pin_disabled` ; `404` `unknown_node`, `unknown_fabric` ; `409` `active_fabric`, `third_party_fabric`, `outcome_uncertain` ; `422` `confirmation_required`, `device_rejected` ; `429` `pin_rate_limited` ; `502` `device_unreachable` ; `503` `no_matter` |
| GET | `/api/ambiances` | libre | aucune | `[{id, name, icon, colors:["#rrggbb"], white (K), brightness (%), effect?}]` (`crates/moli-ambiance`) | aucune |
| POST | `/api/ambiance` | libre ; chaque ordre passe par la garde comme `/api/command` | `{lights:[id…] (1 → 32, un groupe vaut ses membres), ambiance? \| color? ("#rrggbb") \| white? (1500 → 10000 K), actor?}` | `{done:[id], held:[{device, point, approval, reason}], failed:[{device, error}], skipped:[id]}` | `400` ; `404` ambiance inconnue |
| POST | `/api/command` | libre ; origine via `x-moli-origin` (§ 1.3) | `{point, value, actor?}` | `200 {ok:true}` ; **`202 {ok:false, pending:<id>, reason}`** si retenu | `404` point inconnu ; `403` point en lecture seule ; `422` valeur invalide ; `503` pilote indisponible / file pleine ; `504` pas de réponse en 5 s ; `502` erreur du pilote |
| PUT | `/api/labels/{id}` | libre ; changer la pièce d'un appareil gardé exige `ui` | `{name?, room?}` : absent = inchangé, `""` = effacé | `Label` `{name?, room?, points?}` | `404` unknown device ; `403` changement de pièce gardé ; `500` écriture de `labels.toml` |
| PUT | `/api/labels/{id}/points/{key}` | libre ; un agent nomme un point sans nom, jamais ne le renomme (un nom donné par `home.json` `outlets` compte ; jugé sous le verrou d'écriture) | `{name}` : le nom du point (la prise d'une multiprise), `""` = oublié ; nettoyé et borné comme un nom d'appareil | `Label`, ses noms de points dans `points` `{clé: nom}` | `404` unknown device / unknown point ; `403` renommage par un agent ; `500` écriture de `labels.toml` |
| PUT | `/api/devices/{id}/visibility` | session humaine + origine `ui`, invités refusés | `{hidden:bool}`, champs inconnus refusés, 1 KiB maximum | `{hidden:bool}` | `403` non-humain ; `404` appareil inconnu ; `422` identifiant invalide ; `503` layout non configuré ; `500` sauvegarde impossible |
| PUT | `/api/bricks/{id}` | session humaine + origine `ui`, invités refusés | `{on:bool}`, champs inconnus refusés, 256 octets maximum ; `id` : 1 à 32 caractères `a-z0-9_-` | `{on:bool}` | `403` non-humain ; `422` identifiant invalide ; `503` layout non configuré ; `500` sauvegarde impossible. Écrit `bricks.off` de `home.json` et annonce `layout_changed` ; rien d'autre ne change (pilotes, assistant, MCP) |
| GET | `/api/journal` | libre | `?limit=` (défaut 100) | `[JournalEntry]`, plus récent d'abord (500 au plus en mémoire) | `400` requête invalide |
| GET | `/api/approvals` | libre ; un invité : ses pièces seulement | aucune | `[ApprovalRequest]`, plus ancien d'abord | aucune |
| POST | `/api/approvals/{id}` | **humain** + `x-moli-origin: ui` | `{approve: bool, point}` | `{ok:true}` | `403` ; `409` mauvais point ; `410` inconnue / expirée ; erreurs de commande si l'ordre approuvé échoue ; `400` id non numérique |

La gestion Airzone conserve le fichier TOML. Le registre borné `airzone-gateways.json`
lit les versions 1 et 2 et écrit la version 3 : connexions gérées, surcharges ciblées des
entrées TOML et retraits réversibles. Une modification conserve les options natives
non concernées (`poll_secs`, `dhw_units`), mais un ajout, une édition ou une réactivation impose `read_only=true`. Une entrée
TOML jamais modifiée conserve son mode d’origine. Les restrictions explicites
`enabled = false` et `read_only = true` du TOML restent prioritaires sur le registre
et sur les changements demandés dans Moli. Le champ `configuration_lock` de la
liste vaut `disabled`, `read_only` ou `null` ; il explique ce verrou dans
l’interface. Un bloc désactivé aux options incomplètes ou inconnues est ignoré.
`running` désigne la présence du
superviseur, pas la disponibilité réseau de la passerelle.

Le changement de mode ne prend aucune adresse réseau en entrée : il utilise la
connexion déjà enregistrée. `expected_read_only` doit correspondre au mode actuel,
sinon `mode_conflict` impose de relire la liste. L'autorisation de pilotage exige un propriétaire et le code Moli (`pin`) dans
la même requête : une session de navigateur seule ne suffit pas. Les tentatives
partagent le verrouillage de connexion ; le code n’est ni conservé ni journalisé.
La révocation exige seulement la session humaine et l’origine `ui`.
L’autorisation vérifie aussi l'identité connue par une lecture avant de persister le choix ; elle est refusée
pour une passerelle en pause. La révocation reste possible hors ligne ou en pause,
sans vérification réseau, et conserve l'état activé/désactivé. L’autorisation de pilotage
persiste le choix avant de remplacer le pilote. La révocation et le retrait arrêtent
l’ancien superviseur et refusent ses commandes en attente avant la réponse, même
si l’écriture échoue. Le pilote est alors relancé uniquement en lecture seule si
la connexion reste active. La réponse `stored:false` et le champ de liste
`temporary_revocation:true` signalent une révocation effective en mémoire, dont le
maintien après redémarrage n’est pas garanti. Les nouvelles autorisations et les
éditions de cette passerelle sont bloquées jusqu’à l’enregistrement explicite de
la révocation. Un retrait temporaire reste prioritaire sur une révocation simple.
Ces opérations sont journalisées comme `driver_configured` et n’envoient aucune
commande physique ; le registre illisible ou modifié n’est jamais écrasé.

Le mode autorisé est conservé après redémarrage. Les anciennes entrées v1/v2
marquées `read_only=false` restent invalides : la migration ne les transforme
jamais en autorisation. Les commandes deviennent accessibles par les chemins
habituels de Moli, avec leurs gardes et autorisations existantes. Le retour en
lecture seule bloque les commandes suivantes ; il n'arrête pas le chauffage et
n'annule pas une commande déjà exécutée.


La saisie de connexion accepte uniquement une IPv4 privée en production : les
noms DNS, les IP publiques et la boucle locale sont refusés. L’exception de boucle
locale n’existe que dans les binaires de tests unitaires pour leurs faux contrôleurs.
Toutes les routes Airzone POST/PUT partagent le budget de six requêtes par client
sur dix secondes, y compris la vérification et la modification d’une passerelle
existante ; le dépassement renvoie `429` avant tout appel réseau. La liste GET reste
hors de ce budget.

La découverte est une lecture à la demande, sans ajout automatique, écriture de
configuration, tâche périodique ni commande d’équipement. Ses indices viennent des
passerelles enregistrées, des IPv4 privées des pilotes configurés, de leurs adresses
apprises encore rattachées à la même configuration et de la table locale des voisins.
Elle explore au plus deux `/24` privés et 512 couples adresse/port ; les adresses
publiques, de boucle locale, de réseau et de broadcast sont exclues. Aucun nom DNS
ni sous-réseau fourni par le navigateur n’est accepté. Elle essaie le port 3000,
en préservant les ports et empreintes HTTPS des connexions déjà connues, sans repli
HTTP pour ces dernières. Un autre port ou une empreinte inconnue nécessite la
saisie manuelle. Les installations déjà présentes, actives ou retirées, sont
identifiées par MAC sans être réenregistrées ; l’identité est revérifiée au moment
de l’ajout explicite.

Une seule recherche à la fois et au plus une toutes les 30 secondes, partagées par
tous les clients de l’instance. La préconnexion TCP dispose de 250 ms, avec au plus
16 connexions concurrentes ; les validations natives sont limitées à quatre en
parallèle et 32 au total, sous une échéance globale de 18 secondes. La validation
réutilise exclusivement les lectures natives bornées d’identité et d’inventaire.
Abandonner la future ou arrêter Moli annule les connexions et validations restantes.
`scanned` compte les cibles traitées, pas les passerelles trouvées. `incomplete`
signale une borne atteinte, l’expiration ou un réseau insuffisamment identifié.
Une recherche vide ne prouve donc pas l’absence de matériel : Docker, les VLAN et
un premier démarrage sans indice peuvent masquer le LAN réel. Le parcours manuel
reste disponible. Le scan ne modifie aucune identité ni aucun état d’appareil.

Le registre accepte au plus 32 connexions gérées et surcharges au total, retraits
compris, et 64 Kio. Les entrées TOML retirées restent représentées par une surcharge
`enabled=false` : cette trace empêche leur redémarrage au prochain lancement.
Au démarrage, une entrée mal formée, en doublon ou dont le pilote TOML a été
supprimé est signalée dans les journaux puis ignorée. Les entrées valides et les
autres pilotes de la maison continuent de fonctionner. Une surcharge invalide
identifiable laisse son pilote Airzone en pause ; une surcharge sans instance
identifiable met tous les pilotes Airzone en pause. Si le registre entier est
illisible, dépasse les bornes ou utilise une version inconnue, tous les pilotes
Airzone restent en pause, car les retraits précédents ne sont plus vérifiables.
Le fichier original reste intact, y compris les données ignorées. Tant qu'une
anomalie existe, les ajouts, modifications et retraits gérés échouent avec
`persistence_failed`, avant toute vérification réseau ou activation. Sauvegarder
le fichier puis le corriger, ou restaurer une sauvegarde cohérente, et redémarrer
Moli pour retrouver ces opérations. La commande de restauration reste utilisable.

La première opération persistée migre le registre vers la version 2. Pour revenir
à un ancien binaire qui ne lit que la version 1, restaurer la sauvegarde cohérente
du registre et de la configuration prise avant cette migration. Changer seulement
le numéro de version ou effacer les traces de retrait ne constitue pas un retour
arrière et pourrait relancer une passerelle retirée.

Les identifiants d’instances TOML existants sont conservés à l’identique, y compris
les majuscules, points, espaces ou caractères Unicode autorisés par la configuration.
Les routes utilisent leur encodage URL ; le corps doit porter exactement le même
identifiant. Seuls les identifiants littéraux `.` et `..` ne peuvent pas être modifiés
depuis le navigateur, qui normalise ces segments de chemin : ils restent listés et
l’interface explique le refus sans les renommer ni envoyer de requête vers une
autre instance. Les nouveaux identifiants suivent la syntaxe `[a-z][a-z0-9_-]{0,31}`.

Un changement d’adresse conserve l’instance et exige la même MAC. Un remplacement
matériel passe par le retrait explicite de l’ancienne passerelle puis l’ajout sous
une nouvelle instance ; aucun historique, nom ou automatisme n’est transplanté.
Retirer n’efface ni les historiques ni les étiquettes : les fiches connues restent
hors ligne durant la session et leur cache est dormant après redémarrage, jusqu’à
réactivation. Le superviseur est annulé, ses commandes vidées, puis sa tâche attendue
avant désinscription ou redémarrage. Les opérations persistées continuent même si
le client HTTP se déconnecte ; rejouer exactement une opération réussie ne crée
ni second superviseur ni seconde entrée de journal.

**Session humaine**

| Méthode | Chemin | Accès | Entrée | Réponse | Erreurs |
|---|---|---|---|---|---|
| GET | `/api/session` | libre | cookie éventuel | `{human, pin_configured, locked}` (`locked` = cette IP est bloquée) | aucune |
| POST | `/api/session` | libre | `{pin}` | `{human:true}` + `Set-Cookie: moli_session=…` | `401` code incorrect ; `429` trop d'essais depuis cet appareil ; `503` aucun PIN configuré |
| DELETE | `/api/session` | libre | cookie | `{human:false}` + cookie effacé (`Max-Age=0`) | aucune |

**Historique et énergie**

| Méthode | Chemin | Accès | Entrée | Réponse | Erreurs |
|---|---|---|---|---|---|
| GET | `/api/history` | libre ; un invité : les points de ses pièces | `?point=` (obligatoire), `hours` (défaut 24, borné 1 min → 20 ans : les points gardés à vie se lisent heure par heure au-delà des semaines de changements), `points` (défaut 300, borné 10 → 2 000) | `Series` (§ 2.3) | `404` history is disabled ; `400` requête ; `403` invité, hors de ses pièces ; `500` |
| GET | `/api/energy` | libre | aucune | `Summary` : puissance instantanée, aujourd'hui, hier, mois, projection, mois dernier, par compteur | `404` no [energy] meters configured ; `500` |
| PUT | `/api/energy/price` | personne (code) ou propriétaire | `{price}` : le prix d'un kWh de la maison, dans la devise (`0.2319`) | `{price, before?, prices:[{since, price}]}` ; compte à partir de maintenant, journalisé (`setting`) | `403` sans code ; `404` sans `[energy]` ; `422` prix invalide (≤ 0, ou > 5 : un prix en centimes) |
| PUT | `/api/energy/prices` | personne (code) ou propriétaire | `{prices:[{since, price}]}` : toute la liste des prix de la maison, chacun à partir de `since` (ms UTC) ; vide = plus de prix | `{prices, repriced}` (liste triée, nombre d'heures recalculées) ; les heures déjà comptées à partir du premier changement prennent les nouveaux prix (compteurs sans `price` ni `price_point`, maison sans `[energy.tariff]`), journalisé (`setting` `energy.prices`) | `403` sans code ; `404` sans `[energy]` ; `422` prix invalide, deux prix au même instant, plus de 200 prix |
| GET | `/api/energy/series` | libre | `?step=hour\|day\|month` (obligatoire), `count` (défaut 24 / 30 / 12 ; borné 1 → 8 784 / 3 660 / 600) | `Report` `{step, from, to, currency, timezone, meters, buckets:[{start, meters:{<id>:{kwh, cost?}}}]}` | `400` pas invalide ; `404` ; `500` |
| GET | `/api/weather/forecast` | libre | aucune | Prévisions Open-Meteo (gardées 15 min) : `{timezone, utc_offset_seconds, hourly:{time, temperature_2m, weather_code, precipitation_probability, precipitation, cloud_cover, wind_speed_10m, is_day}, daily:{time, weather_code, temperature_2m_max/min, precipitation_sum, precipitation_probability_max, wind_speed_10m_max, sunrise, sunset}}` : 25 heures, 7 jours | `404` maison sans position ; `502` |
| GET | `/api/weather/map` | libre | aucune | Carte météo, 400 × 300 km autour de la maison (centre arrondi au dixième de degré) : `{area:{south, west, north, east}, house:[x, y] (0..1), km:[400, 300], weather:{grid:[12, 9], hours, utc_offset_seconds, u, v, cloud, rain}, land:{z, x0, y0, x1, y1}\|null}`. Vent (km/h, est/nord), nuages (%), pluie (mm) en tableaux plats `[heure × points + point]` sur 24 h (Open-Meteo, une requête, gardée 1 h) ; `land` = tuiles d'altitude à lire (null tant qu'elles ne sont pas là) | `404` maison sans position ; `502` |
| GET | `/api/weather/planes` | le foyer | aucune | `{planes:[{id,call,reg,type,x,y,track,altitude,speed,climb}]}` : positions 0..1 dans la carte, mètres, km/h, m/s ; [adsb.lol](https://www.adsb.lol/docs/open-data/api), ODbL 1.0, cache commun de 3 min même en cas d'erreur (quota sans clé) | `404` maison sans position ; `502` |
| GET | `/api/weather/planes/{call}/route` | le foyer | aucune | compagnie et aéroports `{airline,from,to}`, ou `null` ; [adsbdb](https://www.adsbdb.com/), cache mémoire borné, aucune base embarquée | `400` indicatif invalide ; `502` |
| GET | `/api/weather/land/{z}/{x}/{y}.png` | libre | aucune | Une tuile d'altitude (Terrain Tiles, Terrarium : altitude = R·256 + G + B/256 − 32768), seulement celles de la maison, demandées une fois et gardées dans `data/weather-land/` | `404` |

**Assistant (Moli)**

| Méthode | Chemin | Accès | Entrée | Réponse | Erreurs |
|---|---|---|---|---|---|
| GET | `/api/assistant` | libre | aucune | `{ready, model, listen}` ; non configuré : `{ready:false, listen:false, configured:false}` | aucune |
| POST | `/api/assistant` | libre ; Moli agit en origine `assistant` | `Turn` : `{messages:[{role:"user"\|"assistant", content}], surface?: "bubble"\|"page", id?}`, dernier message = utilisateur ; `id` (1 à 64 lettres, chiffres, `-`, `_`, unique parmi les tours en cours) permet d'arrêter le tour | `Reply` : `{reply, cards:[…], actions:[{point, device, value, status:"done"\|"held"\|"unsure"\|"failed", request?, reason?, error?}], model, usage:{prompt_tokens, completion_tokens, steps}, interrupted?}` ; `interrupted:true` : tour arrêté avant de répondre, `reply` vide, les ordres déjà donnés restent dans `actions` | `400` ; `429` occupé (2 tours simultanés, 60 tours / 10 min tous clients confondus) ; `502` fournisseur du modèle ; `503` non configuré / pas de clé |
| POST | `/api/assistant/stop` | libre | `{id}` : l'`id` donné au tour | `{stopped}` : un tour de cet `id` tournait et s'arrête. Seule l'attente du modèle est coupée : un outil, un ordre ou un brouillon commencé va au bout, et le coût des étapes faites reste compté | `503` |
| POST | `/api/assistant/proposals/{id}` | **humain** | `{approve: bool}` | `{ok, said}` : la proposition du modèle maison est appliquée (ou annulée) | `403` pas une personne ; `409` refusée par la garde ; `410` inconnue, déjà décidée ou expirée (10 min) ; `500` écriture impossible (la proposition reste) ; `503` sans assistant |
| POST | `/api/assistant/turns/{id}/undo` | **humain**, celui qui a posé le tour | aucune | `{ok, said}` : les ordres du tour remis à leur valeur d'avant (ce qui a changé depuis est laissé) | `403` ; `410` tour inconnu, expiré ou d'un autre ; `503` |
| GET | `/api/assistant/turns/{id}/choices` | celui qui a posé le tour | aucune | ce que le tour aurait pu vouloir dire : pièces, appareils, actions | `410` ; `503` |
| POST | `/api/assistant/turns/{id}/correct` | **humain**, celui qui a posé le tour | `{choice}` ou `{choices:[…]}`, `remember?` | la bonne réponse exécutée sous la garde ; une règle si `remember` | `403` ; `410` ; `422` choix non proposé ; `503` |
| GET | `/api/assistant/rules` | **humain** | aucune | les règles apprises (avec qui les a apprises) | `403` ; `503` |
| PUT · DELETE | `/api/assistant/rules/{id}` | **humain** | `{enabled}` (PUT) | `{ok}` | `403` ; `410` ; `503` |
| GET | `/api/assistant/exchanges?hours=` | libre (pas les invités) | aucune | `{exchanges:[…], recording_until}` : ce qui a été dit à Moli (720 h au plus). Ce qui est commun (satellites, portes, échanges plus anciens) pour tout le foyer, et **seulement ses propres questions** posées depuis le tableau de bord ; qui a demandé n'y figure jamais | `503` |
| POST | `/api/assistant/listen` | libre | corps = audio brut, `content-type: audio/*`, ≥ 200 octets | `{text, engine, unclear}` (transcription ; `unclear` : entendu, mais pas des mots de la maison, `text` vide) | `400` pas de l'audio / trop court ; `429` ; `502` ; `503` voix désactivée |
| PUT | `/api/assistant/recording` | **humain** | `{days}` (7 au plus, 0 = arrêt) | `{recording_until}` : ce qu'entendent les boîtiers est gardé jusque-là | `403` ; `503` |
| GET | `/api/assistant/recordings/{name}` | **humain** | aucune | le WAV d'un boîtier (gardé 7 jours) | `403` ; `404` |

Limites de `Turn` : 14 derniers messages renvoyés au modèle, 2 000 caractères chacun,
6 allers-retours modèle par tour, 8 cartes au plus (types `device`, `room`, `energy`,
`weather`, `remote`, `cameras`, `history`). Détails : [moli.md](moli.md).

**Automatismes** (règles complètes : [automatismes.md](automatismes.md))

| Méthode | Chemin | Accès | Entrée | Réponse | Erreurs |
|---|---|---|---|---|---|
| GET | `/api/automations` | libre | aucune | `{automations:[Vue], abilities:{telegram, writer}}`, plus récemment modifié d'abord | `503` |
| POST | `/api/automations` | libre ; sans session = brouillon d'auteur `agent` | `Automation` : `name`, `graph`, `mode?` ; `id` facultatif (donné par Moli depuis le nom) | `Vue` (jamais validé, jamais allumé) | `422` nom vide, > 60 nœuds, > 120 liens, > 400 automatismes, JSON invalide ; `500` écriture ; `503` |
| GET | `/api/automations/{id}` | libre | aucune | `Vue` + `runs` (20 dernières exécutions) | `404` |
| PUT | `/api/automations/{id}` | libre ; sans session, ne peut pas allumer | `Automation` (`id` du corps ignoré) | `Vue` ; un changement de logique fait perdre la validation | `404` ; `422` ; `500` |
| DELETE | `/api/automations/{id}` | **humain** | aucune | `{ok:true}` | `403` ; `404` |
| POST | `/api/automations/{id}/approve` | **humain** | `{fingerprint}` = empreinte de la version affichée | `Vue` (validée et allumée) | `403` ; `404` ; **`409`** empreinte différente (relire) ; `422` problèmes à corriger |
| POST | `/api/automations/{id}/enabled` | éteindre : libre ; allumer : **humain** | `{on, fingerprint?}` (empreinte obligatoire pour `on:true`, qui équivaut à `approve`) | `Vue` | `403` ; `404` ; `409` ; `422` |
| POST | `/api/automations/{id}/restore` | **humain** | aucune | `Vue` revenue à la dernière version validée | `403` ; `404` ; `422` pas de version validée |
| GET | `/api/changes?limit=&session=` | foyer | aucune | `{changes:[Change + undone_by], sessions:[{id, origin, actor, from, to, changes, open, point}], points:[RestorePoint]}` (§ 1.7) | |
| POST | `/api/changes/{id}/undo` | foyer ; le changement d'une personne : **humain** | aucune | `{ok, undone:[id]}` | `403` ; `404` ; `409` déjà défait ou modifié depuis ; `422` refusé par la garde |
| POST | `/api/changes/sessions/{session}/undo` | foyer ; même règle | aucune | `{ok, undone:[ids], skipped:[{target, error}]}` | `403` ; `404` |
| POST | `/api/changes/points/{id}/restore` | **humain** | aucune | `{ok, undone:[ids], skipped:[{target, error}]}` | `403` ; `404` |
| POST | `/api/automations/{id}/run` | **humain**, ou le tableau de bord de la maison sans code (`household`, même règle qu'une commande : une routine validée se lance sans code si aucune de ses actions n'atteint une pièce protégée ou une machine) | `{fingerprint}` | `Run` démarrée (`status:"running"`, `steps:[]`) ; suivi par `/api/automations/live` | `403` ; `404` ; `409` ; `422` non validée / problèmes / pas de déclencheur |
| POST | `/api/automations/{id}/test` | libre | aucune | `Run` à blanc, terminée (`dry:true`) : conditions lues pour de vrai, aucune action, aucune attente | `404` ; `422` pas de déclencheur |
| POST | `/api/automations/check` | libre | `{graph}` | `Check` : `{summary (phrase française), problems:[{node?, level:"error"\|"warning", message}], protected:[pièces protégées touchées]}` | `422` ; `503` |
| POST | `/api/automations/draft` | libre | `{request, current?: Automation}` (`request` coupée à 2 000 caractères ; `current` borné comme à l'enregistrement) | `{name, mode, graph, check, note}` ; **rien n'est enregistré** | `400` (dont `current` > 60 nœuds ou > 120 liens) ; `429` ; `502` ; `503` Moli non configuré |
| POST | `/api/automations/import` | **humain** (vérifié avant le corps) | `{automations:[{alias, description?, mode?, yaml, entities?, ha_id?}]}` (150 au plus) | **`202 {started:<n>}`** : traduction en tâche de fond, chaque traduction par le sas de Moli, brouillons d'auteur `import` dont la note cite l'automatisation HA (`ha_id`) à désactiver ; déjà importés (par nom enregistré ou SHA-256 du YAML) ignorés | `403` sans session ; `400` > 150, ou existants + à traduire > 400 ; `429` import déjà en cours ; `503` |
| GET | `/api/automations/runs` | libre | `?automation=<id>&limit=` (défaut 50, max 500) | `[Run]`, plus récente d'abord | `503` |
| GET | `/api/automations/live` | libre | aucune | flux SSE (§ 3.2) | `503` (dont trop de flux ouverts, § 3.1) |

**Le Cellier : tickets de caisse et achats** (`crates/moli-api/src/pantry.rs`)

Les enseignes comparées sont celles que la maison liste dans `[[pantry.chains]]` (`id`, `name`, `kind` = `drive` \| `online`, `site` ; voir `moli.example.toml`) : Moli n'en livre aucune, et une fiche, un prix ou un réglage d'une enseigne absente de la liste est refusé. Sans `[pantry]`, toutes ces routes répondent `404` `the pantry is not set up ([pantry])`. Un invité y est
refusé (`403`), et en maison démo les écritures le sont aussi. Les autres routes `/api/cellier*` (liste,
produits, fiches, réglages, paniers) sont décrites dans l'en-tête de `pantry.rs`. Les montants sont en
centimes, les dates en ms. Un ticket est un `Receipt` : `{id, status:"draft"\|"validated", photos (encore
gardées), sent_at, sent_by, validated_at, validated_by, reader, draft, read, gap_cents, duplicate_of,
drive_twin, version}`,
où `draft` = `{provider, store, at?, total_cents?, lines:[{label, name, qty, unit?, price_cents,
discount_cents, line_cents, vat?, aisle?, keep, reason, product?, new_product?}], unreadable,
items_done}`, `read` la lecture du modèle réduite aux champs du schéma (rien d'autre n'est gardé : ni
paiement ni numéro de carte), `gap_cents` le total imprimé moins la somme des lignes, `duplicate_of` un
ticket déjà validé de même enseigne, même minute et même total, `drive_twin` (`{basket, at,
total_cents}`, brouillon seulement, simple avertissement) un panier drive confirmé de la même enseigne,
le même jour de la maison et à 2 % du total près, que le ticket compterait une seconde fois, et
`version` un compteur qui avance à chaque enregistrement. À la lecture, une ligne dont le libellé a déjà
été rapproché d'un produit par une personne (validation, ou correction d'un achat de ticket) reçoit ce
produit, quoi qu'ait proposé le modèle.

| Méthode | Chemin | Accès | Entrée | Réponse | Erreurs |
|---|---|---|---|---|---|
| GET | `/api/cellier/reader` | le foyer | aucune | `{provider, model, allowed, reason\|null, host, at_home}` : qui lit les tickets, s'il en a le droit (niveau 1 seulement, clé présente sauf point d'accès local), et où partent les photos (`host`, `at_home` vrai pour une adresse privée ou un nom local) ; sans assistant : `{allowed:false, reason:"no assistant"}` | `404` |
| POST | `/api/cellier/receipts` | **humain** | `{photos:[…]}` : 1 à 4 JPEG en base64, d'un seul ticket ; 12 Mo de corps au plus | `201` `Receipt` en **brouillon** (rien n'est encore un achat) | `400` nombre de photos, base64 invalide, pas du JPEG ; `403` pas une personne ; `404` ; `413` corps trop gros (texte brut) ; `422` `unreadable` : les photos ne sont pas un ticket lisible, rien n'est créé ; `429` Moli occupé ; `502` fournisseur en échec, ou lecture inutilisable (`the reading of the receipt is not usable`) ; `503` pas d'assistant, ou lecteur refusé (`reason` de `/reader`) |
| GET | `/api/cellier/receipts?status=` | le foyer | `status` : `draft` ou `validated` (absent = tous) | `[Receipt]` sans la lecture brute (`read: null`) | `400` `unknown receipt status` ; `404` |
| GET | `/api/cellier/receipts/{id}` | le foyer | aucune | `Receipt` | `404` |
| PUT | `/api/cellier/receipts/{id}` | le foyer | le `draft` corrigé (même forme que `Receipt.draft`), avec `version?` : celle du ticket chargé | `Receipt` | `400` ticket déjà validé (`… cannot be edited`), ligne avec `product` **et** `new_product` ; `404` ; `409` enregistré ailleurs depuis cette `version` (`conflict: receipt N was changed elsewhere …`) ; `422` corps de mauvaise forme |
| DELETE | `/api/cellier/receipts/{id}` | le foyer | aucune | `204` : le brouillon et ses photos sont supprimés | `400` ticket validé (`… cannot be abandoned`) ; `404` |
| POST | `/api/cellier/receipts/{id}/validate` | **humain** (vérifié avant la lecture du corps) | `{force?, version?}` (corps JSON obligatoire, `{}` suffit) | `Receipt` validé : ses lignes gardées (`keep`) deviennent des achats `ticket` `confirmed`, les produits `new_product` sont créés, les articles de `items_done` sont soldés ; un ticket déjà validé est rendu tel quel | `400` ligne refusée (`line N: …` : sans produit, `product` et `new_product` ensemble, nouveau produit sans nom, montant ou quantité refusés), ou ticket déjà enregistré (`this receipt looks already recorded: <id>`, contourné par `force:true` ; cette garde ne joue que si le ticket a une date et un `total_cents`) ; `403` pas une personne ; `404` ticket ou produit inconnu ; `409` enregistré ailleurs depuis `version` |
| GET | `/api/cellier/receipts/{id}/photos/{n}` | le foyer | `n` de 1 à 4 | la photo, `image/jpeg`, `cache-control: private, max-age=86400` | `404` `no such photo` (numéro hors de 1 à 4, ou photo déjà effacée : Moli efface les photos d'un ticket 90 jours après sa validation, au démarrage puis chaque jour ; un brouillon jamais validé garde les siennes jusqu'à ce que quelqu'un le supprime, ce qui les efface aussitôt) |
| GET | `/api/cellier/purchases?from=&to=` | le foyer | `from`, `to` en ms (défaut : les 12 derniers mois, jusqu'à demain) | `{purchases:[Purchase], receipts:[Receipt]}` : les achats, oldest first, avec les tickets dont ils viennent et les brouillons à vérifier, tous sans lecture brute | `400` paramètre inconnu ou non numérique (texte brut) ; `404` |
| PUT | `/api/cellier/purchases/{id}` | le foyer | `{qty, price_cents, line_cents?, product}` (`line_cents` absent : recalculé, remise déduite) | le `Purchase` corrigé | `400` valeurs refusées ; `404` achat ou produit inconnu |
| DELETE | `/api/cellier/purchases/{id}` | le foyer | aucune | `204` | `404` |

Un agent n'a pas ces routes : il lit les achats avec l'outil MCP `pantry_purchases` et enregistre un
ticket qu'il a lu lui-même avec `pantry_record_purchases` et son argument `receipt` (§ 4.2). Aucune
photo n'est envoyée à Moli par MCP.

**Mascotte de l'assistant**

| Méthode | Chemin | Accès | Entrée | Réponse | Erreurs |
|---|---|---|---|---|---|
| GET | `/api/assistant/mascot` | le foyer | aucune | `{outfit, accent}` (défaut `classic`, `amber`) | `403` invité ; `503` assistant indisponible |
| PUT | `/api/assistant/mascot` | le foyer | `{outfit?, accent?}` ; tenue `classic\|christmas`, accent `amber\|blue\|mint\|rose` | les préférences enregistrées | `403` invité ; `422` valeur ou champ inconnu ; `503` assistant indisponible |
| POST | `/api/assistant/mascot/action` | le foyer | `{action}` ; geste `flip\|wave\|dance` | `204` après émission | `403` invité ; `422` valeur ou champ inconnu ; `429` demande trop rapprochée ; `503` assistant indisponible |

**Flux et MCP**

| Méthode | Chemin | Accès | Entrée | Réponse | Erreurs |
|---|---|---|---|---|---|
| GET | `/api/events` | libre ; un invité : ses pièces seulement | aucune | flux SSE : `snapshot` puis `event` (§ 3.1) | `503` trop de flux ouverts |
| POST (GET, DELETE selon le client) | `/mcp` | libre ; origine `mcp` | JSON-RPC 2.0 | voir § 4 | `403` hôte |

`503` sur les routes d'automatismes = `automations are not running` ; en pratique
`moli-os serve` démarre toujours le moteur.

### 2.1 bis Le plan vivant (`crates/moli-api/src/plan.rs`)

| Méthode | Route | Accès | Détail |
|---|---|---|---|
| GET | `/api/plan` | libre | `{ skin?, floors: [...] }`. Étage **image** : `{ id, name, image, devices: [{ id, x, y }] }`, coordonnées 0–1 sur l'image. Étage **dessiné** : `{ id, name, size: [l, h], elevation?, offset?: [x, y], height?, roof?: { ridge: "x"|"y", rise }, walls: [{ x, y, w, h, r?, height? }], rooms: [{ id, name, kind, room?, poly: [[x, y]…] }], openings: [{ kind, x, y, w, h }], items: [{ kind, x, y, w, h, r?, height?, label? }], devices: [{ id, x, y }] }`, tout en **cm** (`room` = la pièce Moli, pour le halo des lumières et « poser par pièce » ; `height` d'étage = ses murs en 3D, 250 par défaut ; `height` d'un mur ou d'un élément = sa hauteur (muret, garde-corps) ; `r` = rotation en degrés autour du centre, un mur peut être de biais ; `roof` = toit à deux pans au-dessus des murs de l'étage, faîtage le long de x ou y, `rise` cm au-dessus des égouts : regarder cet étage en 3D montre la maison de dehors ; un élément a son dos (tête de lit, dossier, écran) sur son bord haut) |
| PUT | `/api/plan` | **session humaine** | même forme ; 8 étages, 400 appareils, 400 murs/ouvertures/éléments, 100 pièces (3 à 64 points) par étage au plus ; tout dans l'étage (100 cm de marge), 100 m de côté au plus ; types connus (`skin` : plan, blueprint, nuit, aquarelle, reel ; `kind` de pièce, d'ouverture, d'élément : listes de `plan.rs`) ; couleurs `#rrggbb` seulement (`facade` et `trim` d'un étage, `color` et `accent` d'un mur, d'une ouverture ou d'un élément) ; `finish` d'une pièce : `floor` (tile, wood, wood_dark, concrete, stone, carpet, grass, deck, gravel), `tint`, `paint`, `raise` (cm), `accents` (16 au plus : `edge` = côté du contour, `color`, `from`/`to` en cm, `pattern` leaves ou stripes) ; ids `[a-z0-9-]`, noms ≤ 60 ; image connue ; écriture atomique (nom temporaire unique) de `data/plan.json` |
| POST | `/api/mobile/register` | **une personne** : une session avec le code, ou quelqu'un que Moli connaît (Cloudflare Access, mot de passe), ou la machine elle-même ; jamais un invité. Sinon `403` (« entrer le code d'abord ») | appairage d'un téléphone (`{ name, platform: ios|android, model, push_token? }`) → `{ id, token, home }` ; le jeton n'est montré qu'ici, Moli n'en garde que le SHA-256 (`data/phones.json`) ; 20 téléphones au plus. La maison reçoit un avis à chaque appairage (le nom du téléphone, son id, et qui l'a appairé : la personne, l'e-mail Access ou l'adresse) |
| POST | `/api/phones/{id}/report` | **jeton du téléphone** (`Authorization: Bearer`) ; seule route joignable sans réseau de la maison ni Access (`Via::Phone`, application Access « bypass » sur `/api/phones`) | `{ battery?, charging?, latitude?, longitude?, accuracy?, wifi?, app?, reason?, push_token? }` bornés → `{ home }` (la maison, apprise sur son Wi-Fi) ; 401 = jeton refusé, l'appli se réappaire ; 403 = sa personne n'est plus de la maison (retirée, séjour d'invité terminé), qui ne lui envoie plus de notification non plus. Retirer une personne oublie ses téléphones |
| GET, POST | `/api/torque/{token}` | **jeton du véhicule** dans l'adresse (Torque ne sait pas envoyer d'en-tête) ; joignable sans réseau de la maison ni Access (`Via::Vehicle`, application Access « bypass » sur `/api/torque`) | envoi web de Torque Pro (requête ou corps de formulaire, 32 Kio au plus) → `OK!` (aussi quand l'envoi est illisible : il est jeté, journalisé) ; 404 = jeton inconnu |
| GET | `/api/vehicles` | foyer | `{ vehicles: [{ id, name, odometer, calibration, maintenance: [{ id, name, every_km, every_months, km_left, days_left, due }], records, dtc }] }` |
| GET | `/api/car/{token}/dashboard` | **jeton du véhicule** (même règle d'accès que `/api/torque`, application Access « bypass » sur `/api/car`) | l'écran de la voiture : `{ car: { <point>: valeur }, shared: { <id>: valeur }, actions: [{ id, name }], at }` ; de la maison, seulement les points listés dans `share` |
| POST | `/api/car/{token}/action/{id}` | **jeton du véhicule** | lance une commande listée dans `action` (point et valeur fixés par la config), comme le tableau de bord sans code (`Origin::Household`) : 202 si la garde attend une personne (pièce protégée) |
| GET | `/api/phones/{id}/app`, `/api/phones/{id}/app.apk` | **jeton du téléphone** (`Via::Phone`, comme `report`) | la mise à jour de l'appli Android que la maison garde (`data/app/android.json` et `data/app/moli.apk`, déposés par `mobile/publish-android.sh`) : `{ version_code, version_name, size, sha256 }` puis le fichier ; 404 sans version déposée. L'appli propose la mise à jour (téléphone) ou l'installe quand l'écran dort (tablette murale dont Moli est propriétaire) |
| GET | `/api/mobile/handoff?challenge=…&back=moli://handoff` | **une personne que Cloudflare Access vient de connecter** (jamais un invité) | fin de la connexion Google faite dans un onglet du navigateur de l'appli (Google refuse les vues web) : le jeton Access est gardé 2 min sous un code à usage unique, l'onglet revient à l'appli (`back` : un schéma d'appli, jamais une adresse web) |
| POST | `/api/phones/handoff` | **public** : le code et le secret dont le `challenge` est le SHA-256 (PKCE, RFC 7636) sont la preuve | `{ code, verifier }` → `{ token, expires }` (une fois, dans les 2 min) ; l'appli le pose comme cookie `CF_Authorization` de sa vue web |
| DELETE | `/api/phones/{id}` | **session humaine** | oublie un téléphone (perdu, vendu) : son jeton cesse de marcher |
| POST | `/api/plan/images` | **session humaine** | corps = l'image (PNG, JPEG, WebP, SVG ; 8 Mo au plus) ; réponse `{ image: "<16 hex>.<ext>" }` (nom tiré du contenu) |
| GET | `/api/plan/images/{name}` | libre | l'image, `immutable`, avec une CSP `sandbox` (un SVG ouvert seul ne peut rien exécuter) |

Notifier un téléphone : `POST /api/command` sur `telephones:<id>/push` (texte : une ligne de titre, puis le message), ou le canal « telephone » d'un automatisme. Envoi par le service push d'Expo (jeton de l'appli), qui relaie vers Apple ou Google.

### 2.2 Formes JSON principales

**`DeviceView`** (`GET /api/devices/{id}`, éléments de `Snapshot.devices`) : l'appareil
« aplati » plus son état.

| Champ | Type | Sens |
|---|---|---|
| `id` | texte | `device_id`, stable, jamais dérivé d'un nom |
| `instance` | texte | instance de pilote propriétaire |
| `native_name` | texte | nom dans le système source (peut changer) |
| `manufacturer`, `model`, `description`, `native_room` | texte, facultatifs | |
| `members` | `[device_id]`, facultatif | pour un groupe : appareils atteints (la garde vérifie leurs pièces) |
| `points` | `[PointSpec]` | |
| `label` | `{name?, room?}` | étiquettes de l'utilisateur (priment sur le natif) |
| `online` | booléen ou `null` | `null` = disponibilité inconnue |
| `state` | `{<clé>: {value, ts}}` | dernière valeur par point |
| `camera` | `true`, présent seulement pour une caméra | image via `/snapshot` |
| `live` | `true`, présent seulement pour une vidéo en direct | WebRTC via `/live` (le navigateur lit la vidéo) |

**`PointSpec`** : `{key, label, kind, access:{read, write}, unit?, semantic}`.

- `kind` : `{"type":"binary"}`, `{"type":"numeric","min"?,"max"?,"step"?}`,
  `{"type":"enum","values":[…]}`, `{"type":"text"}`.
- `unit` : symbole (`W`, `kWh`, `Wh`, `VA`, `V`, `mV`, `A`, `°C`, `%`, `lx`, `hPa`, `dB`,
  `ppm`, `s`, `min`, `h`, `km/h`, `mm`, `mm/h`, `°`, ou tout autre texte).
- `semantic` : `on_off`, `brightness`, `color_temp`, `color`, `power`, `apparent_power`,
  `energy`, `voltage`, `current`, `temperature`, `humidity`, `pressure`, `illuminance`,
  `battery`, `battery_low`, `signal_strength`, `contact`, `position`, `occupancy`, `water_leak`,
  `soil_moisture` (humidité du sol, %), `soil_dry` (binaire, `true` = la plante a soif ; jamais
  une alerte de sécurité), `smoke`, `tamper`, `config`, `alert` (binaire, `true` = quelque chose
  ne va pas), `press` (en lecture seule : un appui de bouton, un événement et non un état ; la
  valeur est le genre d'appui tel que la marque le donne, `single`, `double`, `short_release`… ;
  jamais déduit d'un nom), la météo avec une seule unité chacun : `wind_speed` et `wind_gust` (km/h),
  `wind_direction` (°, d'où vient le vent, 0 = nord), `rain_rate` (mm/h), `rain_today` (mm,
  remis à zéro chaque jour par la source), `uv_index` (sans unité), et `other`.
- `value` : scalaire JSON (`true`, `42`, `21.5`, `"auto"`, `null`). Binaire → booléen,
  numérique → nombre, énumération → texte exact.

**`DriverView`** : `{instance, kind, integration, status}` (`integration` : voir § 2.3) avec `status` = `{"state":"starting"}`,
`{"state":"running"}`, `{"state":"backoff","error","retry_in_ms"}`,
`{"state":"waiting","reason"}` (attend un geste humain, ex. bouton d'appairage),
`{"state":"stopped"}`.

**`guard`** (`GuardStatus`) : `{protected_rooms:[…], unmatched_protected_rooms?:[…],
protect_unassigned, quiet_hours?:{from, to, timezone, rooms, active}}`.

**`stats`** : `{uptime_ms, devices, points, drivers, drivers_running, rss_bytes}`
(`rss_bytes` : Linux seulement, sinon `null`).

**`ApprovalRequest`** : `{id, ts, expires, point, value, origin, actor?, reason,
device_name, native_name, rooms}`.

**`Series`** (`/api/history`) : `{point, from, to, total (changements dans la fenêtre),
before:[ts, valeur]|null, first:[ts, valeur]|null, last:[ts, valeur]|null,
raw:[[ts, valeur]…], buckets:[{ts, avg, min, max, count}], truncated}`. `raw` si les
changements tiennent dans `points`, sinon `buckets` pour un point numérique (ou les
changements les plus récents et `truncated:true` pour un point non numérique).

**`Summary`** (`/api/energy`) : `{currency, timezone, since?, period?, price_now?, period_point?,
meters:[{id, name, role:"grid"|"total"|"circuit"|…, point, power?, power_w?, power_ts?, history?, price?}],
live?:{point, max, warn, unit?, value?, ts?}, today, yesterday, month, last_month, month_projection?, gas_projection?,
last_days?:[{energy:"electricity"|"gas", day, amount, usual?, usual_days}], monthly_fee?, budget_point?,
house_price?, house_prices?:[{since, price}]}` (`price_now` : le prix de la période tarifaire, sinon celui de la maison) ; chaque période =
`{from, to, total:{kwh, cost?}, meters:{<id>:{kwh, cost?}}, unmeasured?}`.

**Vue d'automatisme** (réponses de `/api/automations*`) :

| Champ | Sens |
|---|---|
| `automation` | l'objet `Automation` : `{id, name, enabled, mode:"restart"\|"single"\|"queued", graph:{nodes, edges}, author:"human"\|"assistant"\|"agent"\|"import", approved?, approved_version?, note?, created, updated}` |
| `summary`, `problems`, `protected` | verdict du vérificateur (`Check`) |
| `approved` | la version actuelle est celle qu'un humain a validée |
| `live` | `enabled` **et** `approved` : tournera au prochain déclenchement |
| `fingerprint` | SHA-256 (hex complet) du mode, des nœuds (id + étape) et des liens ; ni le nom ni la position sur le canevas n'en font partie |
| `can_restore` | une version validée existe et diffère de l'actuelle |
| `last_run` | `{id, status, started, why, dry}` ou `null` |

Nœuds du graphe (`type` + paramètres, `x`/`y` pour le canevas) : déclencheurs `when_state`
(`point`, `to?`, `from?`, `for_s`), `when_threshold` (`point`, `above?`, `below?`,
`for_s`), `at_time` (`at` « HH:MM », `days` 1 = lundi … 7), `at_sun` (`event`
`rise|set`, `offset_min`, `days`), `every` (`minutes`), `on_start`, `manual` ; logique
`if` (`rules`, `all`, ports `yes`/`no`) ; actions `set` (`point`, `value`), `toggle`
(`point`), `wait` (`seconds`), `wait_for` (`rule`, `timeout_s`, ports `ok`/`timeout`),
`notify` (`title?`, `message`, `channels` `maison|voix|telephone|telegram`, `open_app?`,
`image?` : id d'une caméra), `write` (`prompt`). Règles :
`{kind:"state", point, op:"eq|ne|gt|ge|lt|le", value}`, `{kind:"time", after?, before?,
days}`, `{kind:"sun", is:"day|night"}`. Liens : `{from, port (défaut "out"), to}`.

**`Run`** : `{id, automation, name, trigger, why, started, ended?,
status:"running"|"done"|"failed"|"cancelled", dry, steps:[{node, at,
status:"done"|"failed"|"simulated"|"yes"|"no"|"timeout"|"waiting", detail?}]}`.

### 2.3 `/api/system`

Description du système tel qu'il tourne (rien n'est écrit à la main) :

- `timezone` : le fuseau de la maison tel que Moli l'a retenu au démarrage (`[server] timezone`,
  sinon celui des sections qui en écrivent encore un, sinon celui du système, sinon `UTC`) ;
- `drivers` : `[{instance, kind, integration, status, devices, points, offline, cameras}]` ;
  `integration` = le paquet du catalogue qu'il exécute (`integrations/<id>/`) : le `kind`
  d'un pilote natif, l'id du profil intégré, `profile` pour un profil fichier ;
- `bricks` : `guard` (pièces protégées, heures calmes, demandes en attente), `history`
  (taille de `history.db`), `energy` (compteurs, kWh du jour, taille de `energy.db`),
  `automations` (`live`, `drafts`, `total`, `runs_24h`), `assistant` (statut de Moli),
  `cameras` ; chacune `{id, name, active, facts}` ;
- `surfaces` : liste fixe (`maison`, `atelier`, `mcp`, `rest`) ;
- `perf` : 20 dernières lignes de `data/perf.jsonl` ; `coverage` : couverture lue dans
  `bench.json` ou `null`.

### 2.4 Exemples `curl`

L'en-tête `Host` est celui de l'URL : utiliser un nom présent dans `allowed_hosts` (ou
`localhost` sur la machine).

**1. Lire toute la maison**

```sh
curl -s http://localhost:8790/api/devices | jq '.devices[] | {id, name: (.label.name // .native_name), online}'
```

**2. Donner un ordre (script, origine `api`)**

```sh
curl -s -X POST http://localhost:8790/api/command \
  -H 'content-type: application/json' \
  -d '{"point": "z2m:0x00124b0000000001/state", "value": true, "actor": "script-arrosage"}'
# 200 {"ok":true}
# 202 {"ok":false,"pending":1759500000123,"reason":"pièce protégée (Chambre des enfants)"}
```

**3. Approuver un ordre retenu (humain, depuis la machine qui a ouvert la session)**

```sh
read -rs PIN                                   # saisi sans écho, hors historique
printf '{"pin":"%s"}' "$PIN" | curl -s -c /tmp/moli.cookies \
  -H 'content-type: application/json' --data @- http://localhost:8790/api/session
unset PIN
curl -s -b /tmp/moli.cookies -X POST http://localhost:8790/api/approvals/1759500000123 \
  -H 'x-moli-origin: ui' -H 'content-type: application/json' \
  -d '{"approve": true, "point": "z2m:0x00124b0000000001/state"}'
curl -s -b /tmp/moli.cookies -X DELETE http://localhost:8790/api/session; rm /tmp/moli.cookies
```

**4. Historique d'un point sur 48 h**

```sh
curl -s 'http://localhost:8790/api/history?point=z2m:0x00124b0000000002/temperature&hours=48&points=200' \
  | jq '{total, last, n: (.raw | length), buckets: (.buckets | length)}'
```

**5. Suivre la maison en direct**

```sh
curl -sN http://localhost:8790/api/events
# event: snapshot
# data: {"devices":[…],"drivers":[…],"approvals":[],"guard":{…}}
# event: event
# data: {"type":"state","point":"z2m:0x00124b0000000001/state","value":true,"ts":1759500001234}
```

---

## 3. SSE

### 3.1 `GET /api/events`

`crates/moli-api/src/sse.rs`. Abonnement au bus **avant** la photo : rien ne tombe entre
les deux.

| Nom d'événement SSE | `data` | Quand |
|---|---|---|
| `snapshot` | `Snapshot` complet (comme `GET /api/devices`) | à la connexion ; de nouveau si l'abonné a pris trop de retard (bus de 1 024 événements) : il reçoit une photo fraîche au lieu des événements perdus |
| `event` | un `Event` (ci-dessous) | à chaque changement |
| `error` | aucun | la photo n'a pas pu être sérialisée (ne devrait pas arriver) |

Commentaires keep-alive périodiques (valeur par défaut d'axum). Le flux se ferme à l'arrêt
du serveur. Depuis un navigateur : `new EventSource('/api/events')` avec
`addEventListener('snapshot' | 'event', …)`.

Un **invité** ne suit que ses pièces : la photo ne garde que les appareils dont toutes les
pièces sont les siennes (jamais un téléphone, une personne ni une présence) et les demandes
qui les concernent ; les événements de ces appareils seulement, jamais `journal` ni
`notice`. Un appareil qui entre dans ses pièces ou en sort lui vaut une photo fraîche.

Flux comptés (celui-ci et `/api/automations/live` ensemble) : 8 ouverts au plus par
appelant (`Caller::key`), 64 en tout ; au-delà, `503` avec un message. Un flux qui se ferme
rend sa place.

`Event` est étiqueté par `type` (snake_case) :

| `type` | Champs | Sens |
|---|---|---|
| `device_upserted` | `device` : l'appareil (`id`, `instance`, `native_name`, `manufacturer?`, `model?`, `description?`, `native_room?`, `members?`, `points`) | appareil publié ou redéfini par son pilote |
| `device_removed` | `device` : device_id | appareil retiré |
| `state` | `point`, `value`, `ts`, `pulse?` | nouvelle valeur (seulement si elle change, sauf points « impulsion » type bouton, diffusés à chaque occurrence, alors avec `pulse: true`) ; aussi à la restauration du cache |
| `seen` | `point`, `ts` | la même valeur, relue (#230) : seule l'heure du relevé avance. Au plus une fois toutes les 5 minutes par point ; rien n'est écrit dans l'historique et aucun automatisme ne part. Le tableau de bord met à jour l'âge affiché ; un client qui ne le connaît pas l'ignore |
| `pulsed` | `point`, `ts`, `origin`, `actor?` | une impulsion est partie (#430) : un relais sans état à lui (portail, porte de garage : point `cycle` de sens `control`) a reçu l'ordre et son pilote l'a confirmé. Une à chaque impulsion, jamais pour un ordre retenu, refusé ou échoué. `origin` : qui l'a donnée (`ui`, `automation`…). Une ligne `cycle` dans l'historique ; les automatismes `when_state` sur le point partent |
| `availability` | `device`, `online` (booléen) | joignable / injoignable |
| `driver_status` | `instance`, `status` (`DriverStatus`, § 2.2) | état d'un pilote |
| `driver_registered` | `instance`, `kind`, `integration` | pilote enregistré ; les surfaces connaissent son type avant les premiers relevés |
| `label_changed` | `device`, `label` `{name?, room?}` | étiquette modifiée (label complet après fusion) |
| `layout_changed` | aucun | disposition modifiée : recharger `/api/home` ; aussi à recharger après une reconnexion/snapshot |
| `journal` | `entry` : `JournalEntry` (§ 1.6) | toute écriture journalisée |
| `approval_requested` | `request` : `ApprovalRequest` (`id`, `ts`, `expires`, `point`, `value`, `origin`, `actor?`, `reason`, `device_name`, `native_name`, `rooms`) | un ordre attend un humain |
| `approval_resolved` | `id`, `decision` : `approved` \| `denied` \| `expired` | décision ou expiration |
| `notice` | `notice` : `{title?, message, from?, ts}` (`from` = nom de l'automatisme) | message pour la maison (nœud `notify`, canal `maison`) |
| `pantry_changed` | aucun | le Cellier a changé (liste, produit, prix, panier) : le relire ; jamais envoyé à un invité |
| `mascot_appearance` | `outfit`, `accent` | apparence de la mascotte, émise après chaque `snapshot` du foyer et après chaque enregistrement |
| `mascot_action` | `id` opaque, `action`, `ts` en millisecondes Unix | geste en direct, sans rejeu à la reconnexion. Ne jamais jouer deux fois un même id, ni un événement de plus de cinq secondes. |

Les événements de mascotte sont réservés au foyer. Le geste tient dans les quatre champs
ci-dessus (type inclus) et ne figure jamais dans le snapshot.

Exemple :

```json
{"type":"approval_requested","request":{"id":1759500000123,"ts":1759500000122,"expires":1759500600122,"point":"hue:12/on","value":true,"origin":"mcp","actor":"claude-code","reason":"pièce protégée (Chambre des enfants)","device_name":"Veilleuse","native_name":"Hue go 1","rooms":["Chambre des enfants"]}}
```

### 3.2 `GET /api/automations/live`

`crates/moli-api/src/automations.rs` (`live`). Aucune photo initiale : relire
`GET /api/automations` à la connexion. Nom d'événement SSE : `live`. `data` étiqueté
par `type` :

| `type` | Champs | Sens |
|---|---|---|
| `run_started` | `run` : `Run` | une exécution démarre (réelle ou à blanc) |
| `step` | `run` (id), `automation` (id), `step` : `{node, at, status, detail?}` | une étape (l'éditeur allume le nœud) |
| `run_ended` | `run` : `Run` complet | fin (`done`, `failed`, `cancelled`) |
| `changed` | `automation` (id) | automatisme enregistré, validé, allumé/éteint, restauré ou supprimé : relire |

Canal de 256 messages ; un abonné en retard **perd silencieusement** les messages manqués
(pas de resynchronisation, contrairement à `/api/events`).

---

## 4. MCP

### 4.1 Point d'entrée

`http://<hôte>:8790/mcp`, transport « streamable HTTP » (`rmcp` 3.9,
`crates/moli-api/src/mcp.rs`). Deux routes, un même serveur :

- **`/mcp`** : tous les outils (moins ceux que la maison coupe, voir plus bas).
- **`/mcp/readonly`** : les outils de portée `lire` seulement (« Portées des outils »,
  plus bas), dont `list_changes`. Tous les autres
  (`send_command`, `apply_ambiance`, `set_label`, `rename_room`, `undo_change`, `undo_session`,
  `save_card`, `delete_card`, `propose_calendar_event`, `save_automation_draft`, `approve_automation`, `decide_request`, les écritures du Cellier)
  n'y sont **ni listés ni appelables** : le serveur répond
  `tool not found` (erreur JSON-RPC), quoi que fasse le client. Pour un agent branché pour
  regarder. Mêmes gardes que `/mcp` (foyer, pas de distant, limiteur `mcp`).
- **Outils coupés par la maison** : `[mcp] disabled_tools = ["camera_snapshot"]` dans
  `moli.toml`, réglable par des humains seulement (comme `[guard]`). Un outil coupé
  disparaît des **deux** routes : absent de `tools/list`, `tool not found` à l'appel. Un
  nom inconnu empêche Moli de démarrer (une faute de frappe ne coupe rien en silence).

Le service :

- `StreamableHttpService` avec `LocalSessionManager` (sessions en mémoire),
  `json_response(true)` : les réponses arrivent en `application/json` plutôt qu'en flux ;
  `with_legacy_session_mode(false)` (sens exact à vérifier dans rmcp). Les tests
  (`crates/moli-api/tests/http.rs`) appellent `tools/list` et `tools/call` en POST isolés,
  sans `initialize` préalable ni en-tête de session : ça fonctionne.
- Le client envoie `content-type: application/json` et
  `accept: application/json, text/event-stream`.
- Garde `Host` comme partout, aucune authentification, sauf la clé d'administration
  facultative de l'agent du propriétaire (§ 4.5). Toute écriture a l'origine `mcp` et passe
  par la garde (§ 1.4).
- Nom du serveur : `moli-os`. Instructions envoyées au client, telles quelles :

> Moli OS controls a real home. Point ids look like `<device_id>/<key>`. Call
> list_devices first; only points marked writable accept send_command. Every write is
> journaled with your actor name. Prefer harmless points when testing and restore the
> previous value.

Résultats : un succès est **un bloc texte contenant du JSON compact** ; un échec métier
est un résultat `isError: true` avec un message texte (pas une erreur JSON-RPC). Seule
exception : `camera_snapshot` renvoie un bloc image (base64 + type MIME).

Brancher un client : `claude mcp add --transport http moli http://<hôte>:8790/mcp`
(Claude Code), ou l'équivalent « serveur MCP HTTP » de tout autre agent. **Par défaut, un agent
qui n'a qu'à regarder se branche sur `…/mcp/readonly`** (`claude mcp add --transport http moli
http://<hôte>:8790/mcp/readonly`) : les écritures n'y sont ni listées ni appelables, refusées par
le serveur et pas seulement par la bonne volonté du client. `/mcp` seulement pour un agent qui
doit agir.

**Annotations** (MCP `ToolAnnotations`, dans `tools/list`) : `readOnlyHint: true` sur les
outils de portée `lire` (dont `list_changes`), et sur eux seuls (un test le vérifie) ;
`readOnlyHint: false, destructiveHint: false` sur `set_label`, `rename_room`, `apply_ambiance`,
`save_card`, `delete_card`, `propose_calendar_event`, `save_automation_draft`, `undo_change` et
`undo_session` (un nom se remet, une lumière se rallume, une carte se réécrit et sa suppression attend une personne, comme
un événement proposé, un brouillon n'agit pas, défaire remet ce qui était) ; `readOnlyHint: false,
destructiveHint: true, openWorldHint: true` sur `send_command` (il agit sur le monde
physique). Elles aident le client à décider quand demander confirmation ; **elles ne
gardent rien** : la garde est côté serveur (route, outils coupés, § 1.4 et 1.5).

### 4.2 Les 41 outils

| Outil | Paramètres | Renvoie | Notes |
|---|---|---|---|
| `system_status` | aucun | `{stats, drivers, guard, pending_approvals, comparison_with_home_assistant:{coverage, ha_memory_bytes, moli_memory_bytes, measured_at}\|null}` | dit d'avance à l'agent où et quand il lui faudra un humain |
| `list_devices` | `room?` (insensible à la casse et aux accents ; pièce de l'étiquette, sinon native), `search?` (sous-chaîne de l'id, du nom natif, du nom d'étiquette ou du modèle) | `{count, devices:[{id, name, room, model, description, online, points:[{key, value, unit?, writable?}]}]}` | `writable: true` seulement sur les points inscriptibles |
| `get_device` | `device_id` (`device` accepté) | `DeviceView` complet (spécifications, bornes, valeurs permises, état) | `unknown device` |
| `camera_snapshot` | `device_id` (`device` accepté) | bloc image (base64, type MIME de la caméra) | `unknown device` ; **refusé** pour une pièce protégée : `protected room « … »: images are for humans in the dashboard only` ; délai 20 s |
| `send_command` | `point`, `value` (booléen, nombre ou texte d'énumération ; objet/tableau → texte JSON), `actor?` (nom de l'agent, journalisé) | `{ok:true, point}` ; retenu : `{ok:false, status:"awaiting_human_approval", request:<id>, reason, message:"Not executed. A human must approve this request from the Moli OS dashboard (it expires in 10 minutes). Do not retry; tell the user."}` | l'ordre retenu n'est **pas** une erreur : l'agent doit relayer, pas réessayer. Erreurs : `unknown point`, `point is read-only`, `invalid value: …`, `driver …` |
| `set_label` | `device_id` (`device` accepté), `name?`, `room?` (`""` efface), `actor?`, `reason?` | `{ok:true, device, label}` | changer la pièce d'un appareil gardé est refusé (`seul un humain peut changer la pièce de cet appareil (…)`) ; gardé dans l'historique (§ 1.7) |
| `list_rooms` | aucun | `{rooms:[{name, protected, some_devices_protected, quiet_hours, devices:[{id, name, protected}]}], unassigned:[{id, name, protected}], unassigned_protected}` | pièce de l'étiquette, sinon native, comme `list_devices` ; noms comparés sans casse ni accents ; `protected` d'une pièce : la garde retient tout ordre d'agent dans cette pièce ; `protected` d'un appareil : ses ordres d'agent attendent une personne quoi que dise la pièce affichée (une autre pièce à lui, un membre de groupe, un appareil protégé) ; `quiet_hours` : heures calmes propres à la pièce |
| `rename_room` | `from`, `to`, `actor?` | `{room, moved:[id], refused:[{device, reason}]}` ; rien de déplacé : erreur (`nothing moved…`) | chaque appareil de la pièce reçoit la nouvelle pièce comme par `set_label` : un appareil d'une pièce protégée, d'une pièce à heures calmes propres ou sans pièce (avec `protect_unassigned`) n'est **pas** déplacé (`refused`) ; `to` vide refusé ; pièce sans appareil : `no device in room …` ; refusé en maison démo ; chaque déplacement gardé dans l'historique (§ 1.7) |
| `list_cards` | aucun | `{home, core:[{name, on_accueil}], cards:[…, on_accueil, delete_asked?], warnings, limits:{cards, rows, items_per_row, text}, icons}` | les cartes de l'Accueil (#343) : `home` est la liste de `home.json` (`null` : tout est affiché) ; `cards` les cartes de la maison telles que le tableau de bord les dessine (un élément que la maison n'a plus : `missing`), sur le connecteur distant, un élément qui nomme un appareil de présence ou un point privé est retiré sans être nommé (comme pour un invité) ; `warnings` comme `check-config` |
| `save_card` | `card` (`{id, title?, icon?, rows:[[{device}\|{point, state?}\|{camera}, name?, icon?]]}`), `actor?`, `reason?` | `{ok:true, id, added, on_accueil:false, taken_off_the_accueil?}` | écrit une carte de `home.json` › `cards` par `layout_edit` (un seul écrivain), avec seulement les champs que lit le tableau de bord : un `id` connu la remplace à sa place, une demande de suppression en cours tombe ; **ce qu'écrit un agent n'est jamais sur l'Accueil** : une carte remplacée alors qu'elle y était en sort (`taken_off_the_accueil`), et un ancien `custom:<id>` resté dans `home` sans sa carte est retiré à l'ajout ; sur le connecteur distant, un appareil de présence ou un point privé est refusé comme absent ; refusée avec toutes les raisons si elle sort des règles de `cards` (12 cartes, 6 lignes de 4, textes de 40 caractères, icônes connues), si un appareil, un point ou une caméra manque, si un `state` n'est pas un binaire lisible ou si elle n'a aucun élément ; sans liste `home`, l'Accueil tel qu'il était est écrit d'abord, et une personne ajoute ou remet la carte (« Ajouter à l'accueil » sous la carte que montre Moli) ; refusée en maison démo ; au journal (`home.cards.<id>`) |
| `delete_card` | `id`, `actor?`, `reason?` | `{ok:true, id, deleted:false, already_asked_by?}` | ne supprime rien : la carte porte `delete_asked` (le nom de l'agent), la maison est prévenue une seule fois (une demande déjà là ne change rien), `reason` coupé à 200 caractères, la demande au journal (`home.cards.<id>.delete_asked`), et une personne la supprime (`DELETE /api/home/custom/{id}`) ou la garde (`POST /api/home/custom/{id}/keep`) depuis la carte ; `save_card` sur la même carte retire la demande ; carte inconnue : erreur |
| `list_calendar_events` | `from?` (`AAAA-MM-JJ`, aujourd'hui par défaut), `days?` (31 par défaut, 62 au plus) | `{today, from, to, holidays:[{day, name}], school_holidays:[{name, first, last}], events:[{calendar, name, all_day, start, end, location?, id?, people?, quiet?, note?}], more, quiet_days:[jour], proposals:[{event, by, reason?, at}], problems?}` | les événements du carnet de la famille (`calendar` : `famille`) et des calendriers déclarés, 300 au plus ; `end` est le dernier jour **compris** d'un événement en journées ; `holidays` et `quiet_days` : `null` sans pilote `calendar` ; **sur le connecteur distant, seulement les jours fériés et les vacances scolaires** : les événements, les jours calmes et les propositions disent quand la maison est vide |
| `propose_calendar_event` | `name`, `day`, `last?`, `start?`, `end?`, `location?`, `note?`, `people?`, `quiet?`, `actor?`, `reason?` | `{ok:true, id, in_calendar:false, event, next}` ou `{…, already_proposed:true}`, ou `{ok:true, id, in_calendar:true, next}` ; connecteur distant : `{ok:true, next}` | **n'ajoute rien au calendrier** (#375) : la proposition est gardée à part (`famille.json` › `proposals`), ne compte ni dans un calendrier ni dans les jours calmes, la maison est prévenue une fois, et une personne l'ajoute (`POST /api/famille/propositions/{id}/ajouter`) ou la refuse (`DELETE /api/famille/propositions/{id}`) depuis la page Calendrier ou Famille ; refusée avec la raison plutôt que coupée (nom de 80 caractères, lieu et note de 160, 20 personnes, heures seulement sur un seul jour, à venir et dans les deux ans), `reason` coupé à 200 caractères ; un événement déjà au carnet n'est pas proposé une seconde fois, et **le connecteur distant ne dit pas** s'il y est ni si un autre agent l'a proposé (même réponse) ; 20 en attente au plus, celles dont la date est passée (au fuseau de la maison) retirées ; au journal (`famille.propositions.<id>`) sans le nom, le jour ni la raison, qu'un agent distant y lirait |
| `list_ambiances` | aucun | `{ambiances:[{id, name, icon, colors, white, brightness, effect?}]}` | les ambiances intégrées, nom dans la langue de la maison |
| `apply_ambiance` | `lights?` (ids, un groupe vaut ses membres) **ou** `room?` ; `ambiance?` **ou** `color?` (`#rrggbb`) **ou** `white?` (1500 à 10000 K) ; `actor?` | le rapport `{done, held:[{device, point, approval, reason}], failed, skipped}` ; avec des lampes retenues, `status:"awaiting_human_approval"` et un `message` | comme `POST /api/ambiance` : 1 à 32 lumières (une pièce : ses lampes seulement ; aucune : `no light in that room`), chaque ordre passe par la garde (origine `mcp`), une prise ou une télé est `skipped` ; `lights` et `room` ensemble refusés |
| `list_people` | aucun | `{people:[{name, role}]}` | ni identifiant, ni e-mail, ni adresse d'appareil, ni zone, ni mot de passe : rien de l'endroit où sont les gens ni de leur façon d'entrer ; `name` est `null` tant qu'un propriétaire de `[server.access]` porte le nom tiré de son e-mail ; un invité dont le séjour est fini n'y est plus |
| `list_catalogue` | aucun | `{profiles:[{id, name, manufacturer, model, recognize, host, https, secret, requests:[{id, path}], points:[{key, writable}]}]}` | les profils déclaratifs livrés dans le binaire (`integrations/<id>/profile.toml`) ; `secret` est le **nom** du secret, jamais sa valeur ; les pilotes en Rust (Zigbee, Hue, Sonos…) n'y sont pas ; un profil qui reconnaît des appareils s'ajoute par une personne au tableau de bord, les autres se règlent dans `moli.toml` |
| `check_profile` | `profile` : le texte d'un `profile.toml` (64 Kio au plus) | `{ok:true, id, name, …ce qu'il déclare}` ou `{ok:false, error}` | contrôle comme `moli-os profile check`, sans requête réseau ni fixtures ; rien n'est enregistré ni chargé (un profil fichier ne tourne qu'après `moli-os profile trust` par une personne) ; au-delà de 64 Kio, `{ok:false, error}` ; portée `lire` : un calcul pur, rien de la maison n'est lu |
| `list_changes` | `limit?` (défaut 30), `session?` | comme `GET /api/changes` | lecture |
| `undo_change` | `id`, `actor?`, `reason?` | `{ok:true, undone:[id]}` | refusé si déjà défait, modifié depuis, ou fait par une personne ; même garde qu'un changement |
| `undo_session` | `session`, `actor?`, `reason?` | `{ok:true, undone, skipped}` | ce que quelqu'un d'autre a modifié depuis est laissé et listé |
| `get_journal` | `limit?` (défaut 20) | `[JournalEntry]`, plus récent d'abord | |
| `history` | `point`, `hours?` (défaut 24, borné 1 min → 20 ans) | `{point, from, to, changes, value_before_window, stats:{min, max, avg}\|null, first, last, series (≤ 60 points, brut ou seaux), truncated}` | moyenne pondérée (seaux pesés par leur nombre d'échantillons, valeur d'avant la fenêtre incluse) ; `history is disabled on this instance` |
| `energy` | `step?` (`hour`/`day`/`month`), `count?` (défaut 24 / 30 / 12) | sans `step` : `Summary` ; avec : `Report` | jours et mois en heure locale ; `no energy meters are configured on this instance` |
| `history_sql` | `sql` : **une** requête SQLite en lecture seule | `{columns, rows, truncated}` | voir 4.3 |
| `list_automations` | aucun | `{automations:[{id, name, summary, enabled, approved, live, author}]}` | `live` = allumé **et** validé par une personne |
| `get_automation` | `id` | `{fingerprint, automation, check, runs (5 dernières, étape par étape)}` | `unknown automation` |
| `save_automation_draft` | `automation` : objet comme `get_automation` le renvoie (`name`, `mode`, `graph` ; `id` pour retravailler un existant ; `id` et `enabled` complétés par défaut), `actor?`, `reason?` | `{id, fingerprint, status:"draft: a person must approve it in the dashboard", check}` ; avec une clé d'administration, `status` dit d'appeler `approve_automation` | toujours un **brouillon** d'auteur `agent`, clé d'administration ou non ; modifier la logique d'un automatisme validé lui fait perdre sa validation ; ne peut pas allumer |
| `approve_automation` | `id`, `fingerprint` (obligatoire : la version vérifiée, de `get_automation`) | `{ok:true, id, fingerprint, live}` | **clé d'administration seulement** (§ 4.5), sinon `Refused: this needs a person in the Moli OS dashboard, or an admin key …` ; refusé si l'un de ses ordres demande le code à chaque fois (`… an admin key never typed it …`) ou va vers une serrure, une porte de garage ou un portail, sauf `[mcp.admin] openings = true` ; empreinte périmée : `this automation changed since you looked at it` ; journal au nom `<clé> (admin)`, notice à la maison ; refusé en maison démo |
| `decide_request` | `id` (le `request` de `send_command`), `approve` (booléen) | `{ok:true, request, approved}` | **clé d'administration seulement** ; accepter un ordre qui demande le code à chaque fois, ou qui ouvre une serrure, un garage ou un portail (sauf `[mcp.admin] openings = true`), est refusé (le refuser reste possible) ; ordre accepté qui échoue : notice à la maison ; `unknown or already decided request`, `request expired` ; journal au nom `<clé> (admin)`, notice à la maison |
| `test_automation` | `id` | `Run` à blanc (chemin suivi, étape par étape) | conditions lues pour de vrai, rien n'agit, rien n'attend |
| `pantry_overview` | aucun | `{items, products, offers, providers:[{info, settings}], threshold, basket\|null}` (fiche : `status` pending\|confirmed ; article : `basket`, le panier choisi qui l'achète, ou `null`) | tout le Cellier d'un coup ; brique absente : `Le Cellier n'est pas activé sur cette instance` |
| `pantry_add_item` | `text`, `product?`, `qty?` (défaut 1), `actor?`, `on_behalf_of?` | l'article | canal `agent`, auteur `"{actor} (de la part de {on_behalf_of})"` ou `actor` seul (`agent` par défaut) ; redemander un besoin ouvert en augmente la quantité ; refusé en maison démo |
| `pantry_remove_item` | `id`, `actor?`, `on_behalf_of?` | `{ok, id}` | refusé en maison démo |
| `pantry_save_product` | `product` (`id`, `name`, `detail?`, `flexibility?`, `fixed_provider?`, `aisle?`), `offers?` (`provider`, `reference`, `label?`, `ean?`, `unit_qty?`, `unit?`) | `{ok, product, offers}` (les fiches du produit, avec leur `id`) | une fiche créée par un agent reste `pending` jusqu'à la confirmation d'un humain ; un agent ne peut jamais confirmer ; modifier le libellé, l'EAN, le conditionnement ou l'unité d'une fiche confirmée la remet à `pending` (mêmes données : statut conservé) ; pas d'`actor` (aucun auteur n'est gardé) |
| `pantry_record_prices` | `readings:[{offer, store, price_cents, unit_price_cents?, promo?, available}]`, `actor?`, `on_behalf_of?` | `{ok, recorded}` | `read_at` = maintenant, `read_by` = qui agit ; le prix se relève dans le magasin réglé de l'enseigne ; liste vide : rien n'est écrit ; tout ou rien |
| `pantry_propose_basket` | `deviations?:[{product, kind, text, gain_cents}]`, `actor?`, `on_behalf_of?` | le panier (`options.recommended`, `singles`, `split`, `nowhere`…) | seuls les relevés de moins de 12 h comptent ; rien n'est acheté |
| `pantry_choose_option` | `basket`, `option` (id d'un magasin ou `split`), `accepted?` (index d'écarts), `actor?`, `on_behalf_of?` | le panier choisi | confirme les fiches de l'option choisie |
| `pantry_set_basket_status` | `basket`, `status` (`filled`, `ordered` ou `dropped`), `actor?`, `on_behalf_of?` | le panier | `done` n'existe pas ici : un panier n'est jamais payé par un agent |
| `pantry_purchases` | `from?`, `to?` (ms ; défaut les 30 derniers jours) | `{purchases:[Purchase], receipts:[Receipt]}` : les achats, du plus ancien au plus récent, avec les tickets dont ils viennent et les brouillons qui attendent qu'un humain les vérifie ; sans la lecture brute du modèle | lecture seule ; `line_cents` = ce que la ligne a vraiment coûté, remise déduite ; brique absente : `Le Cellier n'est pas activé sur cette instance` |
| `pantry_record_purchases` | `basket?`, `lines:[Purchase]`, `confirm?` (défaut faux), `receipt?` (`{provider, store, at, total_cents?}`) | `{ok, recorded}`, `{ok, confirmed}` ou, avec `receipt`, `{ok, recorded, receipt:<id>}` | `confirm: true` (au retrait) remplace toutes les lignes `drive` du panier (provisoires ou déjà confirmées) par `lines`, gardées en source `drive` et statut `confirmed` quoi qu'elles disent : le même appel répété ne compte qu'une fois ; sans `basket` : `basket is required to confirm purchases` ; `receipt` (un ticket de caisse que l'agent a lu lui-même : aucune photo n'est envoyée à Moli) l'enregistre **validé** avec ses `lines` (toutes de source `ticket`, sinon `line N: a receipt only holds lines of source ticket`), sans lignes `a receipt needs at least one line`, sans enseigne `a receipt needs a provider` ; un ticket de même enseigne, même minute et même total qu'un ticket enregistré est refusé (`this receipt looks already recorded: <id>`), donc un nouvel essai ne compte pas deux fois, à condition que `total_cents` soit donné (sans total, la garde ne joue pas) ; `receipt` avec `confirm` est refusé (`receipt cannot be used with confirm`) ; hors `receipt`, le `receipt` et l'`id` des lignes sont ignorés (une ligne ne se rattache pas d'elle-même à un ticket) ; `actor` et `on_behalf_of` ne sont gardés que sur un ticket |

Sans clé d'administration (§ 4.5), aucun outil MCP n'approuve un ordre ni ne valide ou
n'allume un automatisme. Il n'existe volontairement **aucun** outil MCP, clé ou pas, pour
lancer pour de vrai, restaurer ou supprimer un automatisme, ni pour confirmer une fiche du
Cellier, ni pour valider un brouillon de ticket, ni pour payer un panier : c'est réservé à l'humain du dashboard. Pour le Cellier,
cette limite est celle du MCP, pas du serveur : confirmer une fiche
(`POST /api/cellier/offers/{id}/confirm`) passe par l'API REST, qui est la surface du tableau de
bord et répond à tout appelant du foyer sur le réseau de la maison (ni aux invités, ni en maison
démo) ; aucune garde ne distingue un humain d'un programme qui l'appellerait. Choisir une option
(`pantry_choose_option`, ou la route REST `…/choose`) confirme les fiches qu'elle utilise. Le
skill `cellier` interdit à l'agent l'API REST du Cellier.

### Portées des outils

Chaque outil a une portée, dans la table `SCOPES` de `mcp.rs` (un outil sans portée fait
échouer un test) : `lire` (rien ne change), `piloter` (ordres et gestes du quotidien, sous la
garde), `configurer` (noms, pièces, brouillons), et « maison seulement » pour
`approve_automation` et `decide_request`. Aujourd'hui elles décident de ce que garde
`/mcp/readonly` ; elles serviront aux accords du connecteur distant
([conception](../superpowers/specs/2026-12-11-connecteur-distant-design.md), étape C2).

| Portée | Outils |
|---|---|
| `lire` | `system_status`, `list_devices`, `get_device`, `camera_snapshot`, `get_journal`, `history`, `energy`, `list_automations`, `get_automation`, `test_automation`, `history_sql`, `list_rooms`, `list_ambiances`, `list_people`, `list_cards`, `list_calendar_events`, `list_catalogue`, `check_profile`, `pantry_overview`, `pantry_purchases` |
| `piloter` | `send_command`, `apply_ambiance`, `pantry_add_item`, `pantry_remove_item`, `pantry_record_prices`, `pantry_propose_basket`, `pantry_choose_option`, `pantry_set_basket_status`, `pantry_record_purchases` |
| `configurer` | `set_label`, `rename_room`, `save_card`, `delete_card`, `propose_calendar_event`, `save_automation_draft`, `pantry_save_product` |
| maison seulement | `approve_automation`, `decide_request` |

### 4.3 Règles de `history_sql`

Vue interrogeable : `history(point TEXT, ts INTEGER /* ms */, kind TEXT /* b i f t z */,
num REAL /* booléen 0/1, entier, flottant */, txt TEXT)`.

- Connexion SQLite dédiée, ouverte en **lecture seule** + `PRAGMA query_only`.
- Une seule instruction ; elle doit être en lecture seule (`stmt.readonly()`), sinon
  `only a single read-only statement is accepted`.
- Un « authorizer » refuse `ATTACH`, `DETACH`, `PRAGMA`, transactions et savepoints.
- Budget : 2 s par requête (`query took longer than 2s`), 200 lignes, environ 1 Mo de
  réponse (`truncated: true` au-delà), 64 Kio maximum pour toute chaîne ou blob construit.
- Les blobs sont rendus `"<N bytes>"`.

Exemple de la description de l'outil : `SELECT COUNT(*) FROM history WHERE point LIKE
'%/contact' AND num = 0 AND ts > strftime('%s','now','-7 days') * 1000`.

### 4.4 Exemple `curl`

```sh
curl -s http://localhost:8790/mcp \
  -H 'content-type: application/json' -H 'accept: application/json, text/event-stream' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"send_command","arguments":{"point":"z2m:0x00124b0000000001/state","value":true,"actor":"mon-agent"}}}'
```

### 4.5 Clé d'administration (l'agent du propriétaire)

Par défaut, tout agent MCP est soumis à la validation humaine : ses automatismes restent des
brouillons, ses ordres retenus attendent une personne. Le propriétaire peut donner à **son**
agent d'administration (celui qui maintient la maison, par exemple `claude-code`) une clé qui
lui permet de valider lui-même ; les autres agents (l'assistant de la maison, un script…)
restent soumis à la validation. Code : `crates/moli-api/src/admin_key.rs`, `caller.rs`,
`mcp.rs`.

- **Désactivée par défaut** : aucune clé n'existe tant qu'on n'en crée pas une.
- **Créer**, sur la machine qui fait tourner Moli : `moli-os admin-key new claude-code`. La
  clé (`moli_admin_` + 64 chiffres hexadécimaux, 256 bits aléatoires) s'affiche **une seule
  fois** ; le coffre `data/secrets.enc` n'en garde que l'empreinte SHA-256, sous
  `core/admin_key/<nom>`. Nom : 1 à 40 caractères `a-z 0-9 - _`. Perdue : la révoquer et en
  créer une autre.
- **Lister** : `moli-os admin-key list` (les noms, jamais une clé). **Révoquer** :
  `moli-os admin-key revoke claude-code`.
- Le serveur relit les empreintes dans le fichier du coffre à chaque appel qui présente une
  clé : créer ou révoquer une clé pendant que Moli tourne prend effet **tout de suite**, sans
  redémarrer.
- **Utiliser** : le client MCP envoie l'en-tête `Authorization: Bearer <clé>` sur `/mcp`.
  Avec Claude Code :
  `claude mcp add --transport http moli http://<hôte>:8790/mcp --header "Authorization: Bearer <clé>"`.
  La clé est un secret : dans la configuration du client, jamais dans un dépôt.
- **Reconnaissance** : une clé connue donne au `Caller` le nom de la clé
  (`admin_agent`). Une clé inconnue ou révoquée : `401` ; cinq mauvaises clés en dix secondes
  depuis le même appelant : `429` sans même vérifier. Sans en-tête : rien ne change.
  **Attention** : tout en-tête `Authorization: Bearer …` sur `/mcp` est pris pour une clé
  d'administration ; un client ou une passerelle MCP qui en envoyait déjà un autre (un jeton à
  lui) reçoit désormais `401` : le retirer de sa configuration.
- **Ce que la clé ouvre** : `approve_automation` (valider et allumer la version vérifiée :
  `fingerprint` obligatoire, renvoyé par `get_automation` et `save_automation_draft` ;
  sauf `openings`, jamais un automatisme qui agit sur un ouvrant),
  `decide_request` (accepter ou refuser un ordre retenu par la garde : pièce protégée, heures
  calmes, machine…). Chaque décision est journalisée au nom `<clé> (admin)`, origine `mcp`, et
  la maison reçoit une notice, pour qu'une personne la voie (aussi quand l'ordre accepté
  échoue).
- **Ouvertures** : par défaut, la clé n'accepte **ni ordre retenu ni automatisme qui ouvre** :
  un ordre retenu qui ouvre une serrure, une porte de garage ou un portail est refusé (elle peut
  le refuser, lui) ; un automatisme dont un ordre (`set`, quelle que soit sa valeur, `from`
  compris, ou `toggle`) va vers une serrure, une porte de garage ou un portail ne se valide pas
  par la clé (un automatisme validé passe la garde : il ouvrirait ce que la clé ne peut pas
  ouvrir). Une personne les valide. Le propriétaire l'autorise explicitement dans `moli.toml` :

  ```toml
  [mcp.admin]
  openings = true   # défaut false
  ```
- **Ce qu'elle n'ouvre pas** : elle n'ouvre aucune porte d'accès : `/mcp` reste réservé au foyer
  (le réseau de la maison, cette machine ; colonne `distant` = `non` dans `routes.txt`), un appel
  venu d'Internet est refusé avant même que la clé soit lue ;
  elle ne vaut pas le **code de la maison**, que l'agent n'a jamais tapé : un automatisme dont un
  ordre demande le code à chaque fois (désarmer l'alarme, `[[guard.code_each_time]]`) et un
  ordre retenu qui demande le code restent à une personne, dans le tableau de bord. Une valeur
  lue ailleurs (`{"from": …}`) vers un point qui demande le code compte comme le demandant
  (et le vérificateur la refuse, comme pour une serrure ou un portail). Elle ne
  lance pas un automatisme pour de vrai, ne restaure ni ne supprime rien, ne fait pas passer la
  garde aux ordres de l'agent (ils sont retenus comme avant ; il peut ensuite les décider), ne
  change ni le nom ni la note d'un automatisme validé.
- **Maison de démo** : jamais d'administrateur (`moli-os admin-key` y refuse, et l'en-tête est
  ignoré).

---

### 4.6 Connecteur distant (`/connector/mcp`)

Un assistant atteint le MCP depuis Internet avec un jeton OAuth d'un accord qu'une personne a
donné dans le tableau de bord (`[mcp.remote]`, coupé par défaut). Mêmes outils, filtrés par la
portée de l'accord, jamais `approve_automation` ni `decide_request`, `camera_snapshot` et
`history_sql` seulement si le fichier les ouvre. Routes, parcours, jetons :
[connecteur.md](connecteur.md).

## 5. CLI `moli-os`

Définition : `crates/moli-os/src/main.rs` (clap ; les sous-commandes s'écrivent en
kebab-case).

```
moli-os [-c|--config <fichier>] [COMMANDE]
```

| Option / variable | Rôle |
|---|---|
| `-c`, `--config` (env `MOLI_CONFIG`, défaut `moli.toml`) | fichier de configuration, global à toutes les sous-commandes |
| `--version`, `--help` | standard clap |
| `MOLI_MASTER_KEY_FILE` (préféré : fichier tmpfs) ou `MOLI_MASTER_KEY` | clé maître du coffre `data/secrets.enc` (64 chiffres hexadécimaux) |
| `MOLI_UI_PIN_FILE` ou `MOLI_UI_PIN` | PIN du dashboard (≥ 4 caractères) |
| `RUST_LOG` | filtre de logs (défaut `info,rumqttc=warn,rmcp=warn`) |

La configuration est chargée et validée pour toutes les commandes **sauf** `profile` :
`moli.toml` doit exister et être valide même pour `secrets` ou `energy import`.

| Commande | Arguments | Effet |
|---|---|---|
| *(aucune)* ou `serve` | aucun | lance le hub, les pilotes, l'historique, l'énergie, les automatismes, Moli et toutes les surfaces |
| `check-config` | aucun | valide la configuration et chaque pilote ; affiche le fuseau retenu et d'où il vient (`time zone: …`), les avertissements qui l'accompagnent, puis `configuration OK (N driver(s))`. Échoue si deux fuseaux se contredisent, en les nommant |
| `secrets set <instance> <name>` | instance de pilote (ou `assistant`, `automations`), nom du secret | lit la valeur sur **l'entrée standard**, refuse un terminal interactif et une valeur vide, chiffre dans `data/secrets.enc`, n'affiche que la longueur |
| `secrets forget <instance> <name>` | idem | supprime le secret, affiche `forgotten` ou `not found` ; redémarrer ensuite |
| `admin-key new <nom>` | nom de la clé (`a-z 0-9 - _`, 1 à 40) | crée une clé d'administration MCP (§ 4.5), l'affiche **une fois** sur la sortie standard, n'en garde que l'empreinte dans le coffre ; refusé si le nom existe ou en maison démo ; effet immédiat, sans redémarrer |
| `admin-key list` | aucun | les noms des clés d'administration, jamais une clé |
| `admin-key revoke <nom>` | nom de la clé | révoque la clé, affiche `revoked` ou `not found` ; effet immédiat |
| `profile check <profile>` | fichier de profil ou id intégré | valide un profil déclaratif et affiche variables, requêtes et points (la porte que tout profil écrit par un agent doit passer) ; sans configuration |
| `profile list` | aucun | liste les profils intégrés ; sans configuration |
| `energy import` | aucun | importe un historique horaire depuis l'entrée standard (lignes JSON `{"meter", "hour" (ms, début d'heure UTC), "kwh"}`) ; seules les heures antérieures à l'enregistrement de Moli sont prises ; rejouable, possible pendant que `serve` tourne ; exige `[energy]` |
| `tuya import` | `--instance <id>` (défaut `tuya`), `--devices-file <chemin>` (défaut : le `devices_file` du pilote, sinon `tuya.json` du dossier de données), `--cloud`, `--summary` | lit l'export JSON de `tools/home-assistant/tuya-export.py` sur l'entrée standard (refuse un terminal), ou avec `--cloud` le cloud Tuya lui-même, avec les clés du projet cloud du pilote (son fichier `cloud_keys`, sinon celles données dans le tableau de bord) et sa `cloud_region` : clés locales dans le coffre chiffré, le reste dans le fichier d'appareils ; `--summary` liste seulement, sans clé ni écriture ; redémarrer ensuite |

**Les secrets passent toujours par un tube, jamais par la ligne de commande ni le
clavier** (sinon ils restent à l'écran, dans l'historique du shell ou la liste des
processus). Secrets nommés connus : `assistant/api_key` (clé du modèle de Moli),
`automations/telegram_webhook` (canal Telegram), `core/ui_sessions` (interne, ne pas
toucher). Les identifiants de pilote `core`, `assistant` et `automations` sont réservés.

Exemples :

```sh
# Clé de l'assistant : saisie sans écho, puis passée par un tube
read -rs V; printf %s "$V" | moli-os secrets set assistant api_key; unset V

# Oublier la clé d'application d'un pont Hue remplacé (secrets du pilote Hue :
# app_key, client_key, cert_sha256), puis redémarrer
moli-os secrets forget hue app_key

# Valider la configuration d'une autre instance
moli-os -c /data/moli.toml check-config

# Vérifier un profil (fichier ou id intégré) avant de l'utiliser
moli-os profile check integrations/daikin-brp069/profile.toml
moli-os profile list

# Vérifier tout le catalogue (manifestes, profils, fixtures rejouées)
moli-os catalogue check integrations

# Importer l'historique d'énergie de Home Assistant
# (usage du script : ha-energy-export.py <meter id>=<statistic id> ...)
python3 tools/home-assistant/ha-energy-export.py <compteur>=<statistique HA> > rows.jsonl
moli-os energy import < rows.jsonl

# Importer les appareils Tuya (clés locales comprises, jamais affichées) :
# l'export tourne dans le conteneur Home Assistant, l'import dans celui de moli-os
docker exec -i homeassistant python3 - < tools/home-assistant/tuya-export.py \
  | docker exec -i moli-os /moli-os tuya import
```

Le mode d'emploi exact de chaque script est dans son en-tête : `ha-energy-export.py` lit
la base de Home Assistant en lecture seule, `tuya-export.py` passe par le compte Tuya déjà
lié à Home Assistant.

---

## 6. Codes d'erreur

| Code | Sens dans Moli OS | Où |
|---|---|---|
| `200` | succès | partout |
| `202` | accepté mais **pas exécuté** : ordre retenu par la garde (`pending`), ou import d'automatismes lancé en tâche de fond | `/api/command`, `/api/automations/import` |
| `400` | requête mal formée : JSON syntaxiquement invalide, paramètre de requête manquant ou invalide (`point`, `step`…), id d'approbation non numérique, demande refusée par Moli (dernier message non utilisateur, audio absent ou trop court, demande vide, plus de 150 imports), plage d'énergie invalide | rejets axum, `/api/assistant*`, `/api/automations/draft` et `/import`, `/api/energy/series` |
| `401` | PIN incorrect | `POST /api/session` |
| `403` | refusé : hôte non autorisé (garde `Host`, texte brut) ; point en lecture seule ; décision d'approbation sans origine `ui` ; changement de pièce gardé ; image d'une pièce protégée sans session ; action d'automatisme réservée à une personne | partout |
| `404` | inconnu : appareil, point, caméra, automatisme ; brique non activée (historique désactivé, pas de `[energy]`, pas de `bench.json`) ; chemin `/api/...` inexistant | |
| `405` | méthode non prise en charge sur un chemin existant (axum) | |
| `409` | conflit : **empreinte d'automatisme différente** de la version actuelle (quelqu'un l'a modifiée depuis : relire), ou point d'une décision d'approbation différent de celui de la demande | `/api/automations/{id}/approve`, `/enabled`, `/run`, `/api/approvals/{id}` |
| `410` | demande d'approbation inconnue, déjà décidée ou expirée | `/api/approvals/{id}` |
| `413` | corps au-delà de la limite par défaut d'axum (2 Mo) (à vérifier) | `/api/assistant/listen` surtout |
| `415` | `content-type: application/json` manquant sur une route JSON | rejet axum |
| `422` | contenu invalide : valeur hors spécification d'un point (type, bornes, énumération), JSON bien formé mais de mauvaise forme (champ manquant…), automatisme invalide (nom vide, trop de nœuds ou de liens, problèmes à corriger, pas de version validée, pas de déclencheur) | `/api/command`, `/api/automations*`, rejets axum |
| `429` | trop de requêtes : PIN bloqué pour cette IP, Moli occupé (2 tours simultanés, 60 tours / 10 min), import déjà en cours | `/api/session`, `/api/assistant*`, `/api/automations/draft` et `/import` |
| `500` | erreur interne : écriture des étiquettes ou des automatismes, base d'historique ou d'énergie, `home.json` illisible | |
| `502` | amont en échec : erreur rapportée par le pilote, caméra sans image (échec ou 20 s), fournisseur du modèle de Moli | `/api/command`, `/api/approvals/{id}`, `/snapshot`, `/api/assistant*` |
| `503` | indisponible : pilote absent ou arrêté, file de commandes du pilote pleine (64), Moli non configuré (pas de `[assistant]`, pas de clé, voix désactivée), automatismes arrêtés, aucun PIN configuré | |
| `504` | le pilote n'a pas répondu dans les 5 s | `/api/command`, `/api/approvals/{id}` |

Côté MCP, ces cas ne sont pas des codes HTTP : l'appel répond `200` et l'outil renvoie un
résultat `isError: true` avec le message (ordre retenu = succès avec
`awaiting_human_approval`).

---

## 7. Points relevés en écrivant cette référence

Corrigés le 3 octobre (même jour) :
- le commentaire de module de `automations.rs` disait qu'enregistrer validait (faux) ;
- `POST /api/automations/{id}/run` sur un automatisme validé mais **éteint** répondait
  « running » sans rien lancer : refusé désormais (`422`, « switch it on first ») ;
- avec `protect_unassigned = true`, l'image d'une caméra **sans pièce** était servie aux
  agents : `Hub::protected_room` la protège maintenant comme la garde le fait pour les
  commandes ;
- les ids `check`, `draft`, `import`, `runs`, `live` sont réservés (un automatisme nommé
  « Live » reçoit `live-2`) ;
- `POST /api/automations` n'exige plus de champ `id` ;
- l'aide de `moli-os secrets set` ne demande plus d'arrêter Moli (il faut seulement
  redémarrer **après**) ;
- `AGENTS.md` renvoie à cette doc pour la liste des outils MCP.

Restent ouverts (non urgents) :
- `/api/automations/live` perd silencieusement les messages en retard (pas de
  resynchronisation) ;
- `GET /api/assistant` : `configured` n'apparaît que lorsqu'il vaut `false` ;
- l'origine `cli` repose sur l'IP de boucle locale et les sessions sont liées à l'IP :
  derrière un proxy inverse local, tous les clients deviendraient `127.0.0.1` (`cli`
  revendicable par tous, blocage PIN partagé). Sans effet sur la garde (`cli` n'y est pas
  de confiance) et sans objet avec le déploiement actuel en `--network host` ;
- lectures et coûts ouverts sans session, par conception (réseau local + garde `Host`) :
  état, journal, historique, énergie, images des pièces non protégées, et les routes qui
  consomment le modèle de Moli (`/api/assistant`, `/draft`, `/import`), bornées par les
  limites de débit. À revoir avant toute exposition hors du réseau local ;
- le commentaire de `crates/moli-api/src/lib.rs` ne liste ni `/api/system`, ni
  `/api/home`, `/api/bench`, `/api/history`, `/api/devices/{id}/snapshot` ; la plupart des
  handlers de `rest.rs` et `automations.rs` n'ont pas de commentaire de documentation.
