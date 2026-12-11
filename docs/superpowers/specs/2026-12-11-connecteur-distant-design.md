# Connecteur MCP distant : conception

Statut : proposition, à valider point par point au vu du code (comme les étapes de #136).
Date : 11 décembre 2026. Aucun code dans ce document.

Objet : qu'un assistant en ligne (Claude, ChatGPT, ou tout client MCP qui suit la spécification)
se branche, avec l'accord d'une personne de la maison, sur **une** instance de Moli, la lise, la
pilote, puis la configure, sans ouvrir de port chez elle et sans affaiblir le
[modèle de sécurité](../../SECURITY-MODEL.md).

## 0. Les décisions en bref

1. **Accès** : pour une offre hébergée, un **relais à adresse unique** ; la box ouvre une
   connexion sortante vers lui, aucun port n'est ouvert, aucun nom de domaine n'est à créer par
   maison. Pour l'auto-hébergement, **le même code** de la box sert une adresse propre à la
   maison derrière une entrée déclarée (tunnel, proxy). Dans les deux cas, **la box reste
   l'autorité** : c'est elle qui crée, limite, suspend et révoque les accords.
2. **Authentification** : OAuth 2.1 tel que l'exigent les connecteurs de Claude et de ChatGPT
   (code d'autorisation + PKCE S256, métadonnées RFC 9728 et RFC 8414, `resource` RFC 8707,
   `iss` RFC 9207, CIMD et DCR). L'accord se donne **sur le tableau de bord de la maison**, par une
   personne qui tape le code affiché par la page d'autorisation, puis le code de la maison. Trois
   portées emboîtées : `lire` ⊂ `piloter` ⊂ `configurer`. Jeton d'accès d'une heure, accord de
   90 jours par défaut, révocation immédiate par la box, y compris par le bouton « couper l'accès
   distant » de l'étape 3 de #136.
3. **Configurer** : des outils de plus pour les pièces, les personnes, les réglages, les
   ambiances et les profils déclaratifs. Ce qui touche à l'identité, aux secrets, au fichier de
   configuration, aux machines et aux validations reste hors d'atteinte, ou devient une
   **proposition** qu'une personne valide. La garde s'applique toujours, sans exception propre
   au connecteur.
4. **Hors connecteur** : changer le code Rust (pilotes natifs, garde, binaire) reste une PR sur
   le dépôt public. Le connecteur s'arrête au déclaratif.
5. **Découpage** : six étapes C1 à C6, accrochées aux étapes 3, 4 et 5 de #136. Tout ce qui est
   générique va dans `moli-os` ; le relais commercial éventuel est un service **privé, hors de ce
   dépôt**, qui ne fait que respecter le contrat public décrit ici.

## 1. Ce qui existe

- Serveur MCP intégré au binaire : `crates/moli-api/src/mcp.rs`, `rmcp` en HTTP streamable, sur
  `/mcp` (tous les outils) et `/mcp/readonly` (les écritures coupées). 26 outils sur `main`
  (dont 10 du Cellier, absents sans `[pantry]`) : `system_status`, `list_devices`, `get_device`,
  `camera_snapshot`, `send_command`, `set_label`, `get_journal`, `history`, `energy`,
  `list_automations`, `get_automation`, `save_automation_draft`, `approve_automation`,
  `decide_request`, `test_automation`, `history_sql`, et les `pantry_*`.
- Les deux routes sont `foyer` et distant `non` dans `crates/moli-api/tests/routes.txt` (I4,
  prouvé). La maison coupe un outil pour tous (`[mcp] disabled_tools`).
- Qui appelle est établi une fois par requête (`crates/moli-api/src/caller.rs`, `Via`) : réseau
  de la maison, cette machine, Access, personne connectée, téléphone, véhicule, visiteur d'une
  démo, inconnu. Les jetons de téléphone et de véhicule donnent **une** route chacun.
- Clé d'administration (`moli-os admin-key new`, créée sur la machine) : seule exception à
  « personne ne fait agir la maison à la place d'une personne » ; présentée en
  `Authorization: Bearer` sur `/mcp` et `/mcp/` seulement (`admin_bearer`).
- `SECURITY-MODEL.md` § 5 point 4 : MCP coupé à distance par défaut ; s'il est ouvert, un jeton
  dédié, limité et qui expire, et la garde s'applique toujours. Étapes 1 et 2 de #136 faites ;
  3 (sessions par appareil, révocation, bouton « couper l'accès distant »), 4 (identité signée
  générique JWKS, entrée `tunnel`, authentification récente), 5 (journal d'authentification,
  batterie d'attaque) et 6 (passkeys, TOTP) à venir.

## 2. Ce qu'exigent Claude et ChatGPT (vérifié le 11 décembre 2026)

Sources lues ce jour : pour Claude, `claude.com/docs/connectors/building` et sa page
`authentication`, l'article d'aide « Getting started with custom connectors using remote MCP » ;
pour ChatGPT, `developers.openai.com/apps-sdk/build/auth`, `.../concepts/mcp-server`, la page
« developer mode » ; la spécification MCP (`modelcontextprotocol.io`, version `latest` =
2026-07-28). À revérifier avant l'étape C3 : ces pages bougent.

| Exigence | Claude | ChatGPT |
|---|---|---|
| Flux | OAuth 2.1, code d'autorisation, PKCE `S256` à chaque demande | idem ; `S256` absent des métadonnées = serveur refusé |
| Enregistrement du client | CIMD (choisi si le serveur annonce `client_id_metadata_document_supported` et `none`), sinon DCR ; client fixe saisi à la main possible | CIMD préféré, DCR possible, client fixe possible ; pas de grant machine à machine |
| Adresse de retour | `https://claude.ai/api/mcp/auth_callback` ; Claude Code : boucle locale à port variable | celle qu'affiche la page de gestion : `https://chatgpt.com/connector_platform_oauth_redirect` si le serveur suit RFC 9207, sinon `https://chatgpt.com/connector/oauth/{callback_id}` |
| Découverte | `401` + `WWW-Authenticate: Bearer resource_metadata=…` ; `resource` des métadonnées **égal à l'URL saisie** ; seul le premier `authorization_servers` est lu | métadonnées RFC 9728 (ou `WWW-Authenticate`), RFC 8414 ou OIDC |
| `resource` (RFC 8707) | exigé des clients par la spécification MCP | ajouté aux demandes d'autorisation et de jeton |
| Émetteur (RFC 9207) | exigé des clients par la spécification 2026-07-28 | `authorization_response_iss_parameter_supported` + `iss` vérifié |
| Jetons | rafraîchis sur `401` et jusqu'à 5 min avant l'expiration ; jetons de rafraîchissement tournants pour un client public ; `invalid_grant` pour un jeton mort | serveur vérifie émetteur, audience, expiration, portées à chaque requête |
| Portées | `scope` du `WWW-Authenticate`, sinon `scopes_supported` ; `offline_access` ajouté s'il est annoncé | `scopes_supported` sert à expliquer les droits |
| Écritures | non précisé sur les pages lues | confirmation par défaut ; `readOnlyHint` respecté, un outil sans lui est une écriture |
| Transport | HTTP streamable (SSE ancien, en fin de vie) | HTTP streamable (SSE encore accepté en mode développeur) |
| Joignabilité | depuis le cloud d'Anthropic, Internet public, **port 443 seulement** | depuis les serveurs d'OpenAI (adresses publiées) ; certificat client mTLS d'OpenAI disponible |

Non trouvé sur ces pages, à vérifier avant de le promettre : quelles offres de Claude et de
ChatGPT permettent d'ajouter un connecteur non publié qui écrit ; l'effet de `destructiveHint`.

Conséquence directe : **la box seule, sur le réseau de la maison, ne peut pas être un
connecteur**. Il faut une adresse HTTPS publique sur le port 443.

## 3. Décision 1 : l'accès

### Les deux options

**A. Une adresse par box** : chaque maison a son nom public (`https://<maison>.exemple/…`) par un
tunnel (Cloudflare Tunnel, Pangolin, WireGuard vers un VPS) ou un proxy, déclaré dans
`[server.remote]` (l'entrée `tunnel` vient avec l'étape 4).

**B. Un relais à adresse unique** : une seule URL de connecteur pour toutes les maisons ; chaque
box ouvre une connexion **sortante** et permanente vers le relais ; le relais route chaque
requête vers la bonne box d'après le jeton.

| | A. adresse par box | B. relais unique |
|---|---|---|
| Ports ouverts chez le client | aucun avec un tunnel | aucun |
| À créer par maison | un nom, un tunnel, son jeton, une règle d'accès | rien (un enrôlement de la box) |
| Ce qui est exposé à Internet | le nom de la maison ; sans précaution, toute l'API derrière lui | seulement les routes OAuth et MCP du relais ; rien de la box n'a de nom public |
| Annuaire de connecteurs (Claude, ChatGPT) | impossible : une URL par maison | possible plus tard : une seule URL |
| Pour le client | copier une URL propre à sa maison | « ajouter le connecteur Moli », puis taper un code dans sa maison |
| Dépendance | le fournisseur du tunnel | l'exploitant du relais |
| Relais ou tunnel compromis | voit et rejoue les jetons qui passent | idem ; ne peut pas créer d'accord (§ 4.2) |
| Auto-hébergement sans tiers | oui | seulement en hébergeant son propre relais |

Dans les deux cas TLS se termine chez un intermédiaire (le tunnel ou le relais) : la menace
« fournisseur de tunnel compromis » du § 2 du modèle de sécurité est la même. Ce qui les
distingue, c'est le travail par maison, la surface exposée et la possibilité d'une URL unique.

### Recommandation

**B pour une offre hébergée, A conservé pour l'auto-hébergement, avec le même code dans la box.**

- Pour un client, B supprime tout ce qui casse dans A : pas de nom à créer, pas de tunnel à
  provisionner ni à faire tourner, pas d'API de la maison sur un nom public (I9), une seule URL
  qui pourra un jour être listée dans les annuaires.
- La box ne fait jamais confiance au relais pour décider : elle tient la liste des accords, elle
  seule en crée (avec une personne), elle refuse tout ce qui n'y correspond pas, et elle coupe la
  liaison quand on appuie sur le bouton. Un relais n'est qu'un transport qui sait aussi parler
  OAuth aux assistants.
- A reste utile et gratuit pour qui héberge Moli lui-même : la box joue alors aussi le rôle de
  serveur d'autorisation (§ 4.4). C'est la première étape livrée (C3), car elle se teste de bout
  en bout sans relais et pose tout le code commun.

### Liaison box ↔ relais (contrat public, C5)

Générique et documentée dans `moli-os` (`docs/components/relais.md` à l'étape C5), pour que
n'importe qui puisse écrire ou héberger un relais compatible.

- **Déclarée** : `[server.relay] url = "https://…"` dans `moli.toml`. Rien de déclaré = aucune
  liaison (I6). Elle s'ajoute aux entrées de `[server.remote]`, elle ne les remplace pas.
- **Sortante** : la box ouvre une connexion TLS sur le port 443 (WebSocket ou HTTP/2), la garde
  ouverte, la rouvre avec un délai croissant. Le relais n'atteint jamais le réseau de la maison.
- **Enrôlement** : une fois, par un propriétaire avec le code de la maison (tableau de bord) ou
  sur la machine (`moli-os relay enroll <code>`). La box crée une paire de clés Ed25519, garde la
  privée au coffre, donne la publique au relais. Chaque ouverture de liaison se prouve par
  signature d'un défi. La box épingle la clé publique du relais (signature de ses jetons,
  § 4.3).
- **Ce qui passe** : des requêtes MCP adressées à **un accord** (son identifiant), des demandes
  d'accord en attente (§ 4.2), des avis de révocation. Rien d'autre : pas de tableau de bord, pas
  d'API, pas de flux vidéo. Une requête arrivée par la liaison est d'un `Via` nouveau,
  `Connector { grant }`, qui n'atteint que la route MCP du connecteur (comme `Phone` et `Vehicle`
  n'atteignent que leur route).
- **Bornes** : taille des messages, requêtes simultanées et débit par accord ; tout ce qui vient
  de la liaison est hostile (règle 10 de `ARCHITECTURE.md`).
- **Indépendance locale** (I7) : la maison marche pareil sans relais ; une liaison coupée ne fait
  que rendre le connecteur injoignable.

## 4. Décision 2 : l'authentification

### 4.1 Qui fait quoi

| Rôle OAuth | Mode relais (B) | Mode direct (A) |
|---|---|---|
| Client | l'assistant (Claude, ChatGPT…) | idem |
| Serveur d'autorisation | le relais | la box |
| Serveur de ressource | le relais (URL publique) + la box (décision) | la box |
| Autorité des accords | **la box** | **la box** |

Le relais parle OAuth aux assistants parce qu'il faut un serveur d'autorisation joignable avant de
savoir de quelle maison il s'agit. Mais il ne peut émettre un jeton que pour un accord que la box
a signé.

### 4.2 Donner l'accord : un code tapé dans la maison

Le parcours, identique dans les deux modes :

1. La personne ajoute le connecteur dans son assistant (URL du relais, ou de sa maison en mode
   direct). L'assistant reçoit un `401`, lit les métadonnées, s'enregistre (CIMD ou DCR), puis
   ouvre la page d'autorisation avec PKCE `S256`, `resource`, `scope`, `state`.
2. La page d'autorisation **ne demande aucun mot de passe**. Elle affiche un code court
   (8 caractères d'un alphabet sans ambiguïté, valable 10 minutes, à usage unique) et dit :
   « Ouvrez Moli chez vous, Réglages › Connecteurs › Ajouter, et tapez ce code. »
3. Sur le tableau de bord, une personne connectée tape le code. La box le transmet au relais par
   la liaison (mode B), qui lui renvoie la demande en attente : nom du client et **hôte de son
   adresse de retour, tel quel** (`claude.ai`, `chatgpt.com`), portées demandées.
4. Écran d'accord : la personne voit ce qui est demandé, peut **baisser** la portée et choisit la
   durée (30, 90 ou 365 jours ; 90 par défaut ; plafond `[mcp.remote] max_days`). Elle valide
   avec **le code de la maison** (authentification récente, § 5 point 5). La portée `configurer`
   exige un propriétaire.
5. La box enregistre l'accord (identifiant, client, portée, personne, date, expiration) et le
   signe ; le relais vérifie la signature, termine le flux (code d'autorisation de 60 s à usage
   unique, redirection avec `iss`), puis émet les jetons. Les propriétaires sont avertis (comme
   pour un nouveau téléphone, I8) ; le journal le note.

Pourquoi ce parcours plutôt qu'un identifiant de maison et un bouton « Accepter » :

- le relais ne voit jamais le mot de passe ni le code de la maison (rien de secret ne transite
  par lui pour accorder) ;
- l'URL est unique sans compte chez le relais : c'est le code tapé **dans la maison** qui dit de
  quelle maison il s'agit ;
- un inconnu qui lance le flux ne fait rien apparaître chez personne : aucune demande n'est
  poussée vers un tableau de bord, il faudrait convaincre quelqu'un de taper son code
  (hameçonnage du type « device flow », rendu coûteux et pas silencieux). Le relais limite les
  essais de code par box et par minute.

Limite assumée : on ajoute un connecteur depuis un tableau de bord ouvert, donc depuis la maison
ou par un accès distant déjà en place. C'est rare (une fois par assistant), et c'est voulu.

### 4.3 Jetons et vérifications

- **Jeton d'accès** : 1 heure. En mode B, un JWT signé par le relais (clé épinglée à
  l'enrôlement), `iss` = relais, `aud` = URL du connecteur, avec l'instance et l'identifiant
  d'accord. La box le revérifie avec le vérificateur JWKS de l'étape 4 de #136 (I3 : preuve
  cryptographique vérifiée par Moli, jamais un en-tête en clair). En mode A, un jeton opaque
  aléatoire dont la box garde l'empreinte SHA-256 (comme les clés d'administration).
- **Portée effective** = celle que la box a enregistrée pour l'accord, jamais celle que le jeton
  prétend. Un relais ne peut pas élargir un accord.
- **Jeton de rafraîchissement** : tournant et à usage unique (exigé par Claude pour un client
  public), expire après 30 jours sans usage et au plus tard avec l'accord ; un jeton déjà utilisé
  qui revient révoque toute la famille de jetons (rejeu).
- **Chaque requête** : signature, `iss`, `aud`, expiration, accord existant, non suspendu, non
  révoqué, non expiré ; sinon `401` avec `WWW-Authenticate` (et `scope` quand c'est la portée qui
  manque, pour que l'assistant redemande).
- Pas de jeton dans une URL (contrairement à Torque), pas de transmission du jeton à une autre
  API : la box ne fait que le vérifier.
- **Adresses de retour fermées par défaut** (I1) : `claude.ai` (`/api/mcp/auth_callback`),
  `chatgpt.com` (les deux formes ci-dessus), la boucle locale pour Claude Code. La maison en
  ajoute d'autres dans le fichier (`[mcp.remote] redirect_hosts`). Un document CIMD n'est
  récupéré qu'en HTTPS, vers une adresse publique (jamais le réseau de la maison : pas de SSRF),
  avec taille et délai bornés.

Métadonnées publiées (relais, ou box en mode direct) :

- `/.well-known/oauth-protected-resource` (et la variante suffixée du chemin) : `resource` = l'URL
  exacte du connecteur, un seul `authorization_servers`, `scopes_supported`.
- `/.well-known/oauth-authorization-server` : `issuer`, `authorization_endpoint`,
  `token_endpoint`, `registration_endpoint`, `client_id_metadata_document_supported: true`,
  `token_endpoint_auth_methods_supported` avec `none`, `code_challenge_methods_supported: ["S256"]`,
  `authorization_response_iss_parameter_supported: true`, `scopes_supported` :
  `lire piloter configurer offline_access`.

### 4.4 Mode direct (A)

La box publie elle-même les métadonnées, les routes `/oauth/register`, `/oauth/authorize`,
`/oauth/token` et la route MCP du connecteur, derrière une entrée déclarée (`tunnel` ou `proxy`)
et une URL publique déclarée (`[mcp.remote] url`). Même parcours d'accord (§ 4.2), même liste
d'accords, mêmes portées. Si Cloudflare Access protège le nom de la maison, ces chemins doivent
passer sans Access (les serveurs d'Anthropic et d'OpenAI n'ont pas de cookie Access) : c'est
pourquoi le connecteur s'authentifie lui-même et que ses routes sont à part.

Nouvelles lignes de `routes.txt` (C3) :

```
GET    /.well-known/oauth-protected-resource   public  oui
GET    /.well-known/oauth-authorization-server public  oui
POST   /oauth/register                         public  oui   # bornée, client retenu seulement s'il est accordé
GET    /oauth/authorize                        public  oui   # n'affiche qu'un code
POST   /oauth/token                            public  oui
POST   /connector/mcp                          jeton   oui   # jeton OAuth d'un accord ; rien d'autre
GET    /api/connectors                         foyer   oui
POST   /api/connectors/claim                   humain  oui   # code de la page + code de la maison
DELETE /api/connectors/{id}                    foyer   oui   # la personne de l'accord ou un propriétaire
```

La route du connecteur est **hors du préfixe `/mcp`** : `admin_bearer` n'y lit jamais une clé
d'administration, et `/mcp`, `/mcp/readonly` restent `foyer non` sans changement.

### 4.5 Portées

Emboîtées, pour qu'une personne comprenne en un coup d'œil : « Lire », « Lire et piloter »,
« Lire, piloter et configurer ».

| Portée | Ce qu'elle ouvre |
|---|---|
| `lire` | l'état, l'historique, l'énergie, le journal, les automatismes, le Cellier ; rien n'est modifié |
| `piloter` | + donner des ordres (sous la garde), appliquer une ambiance, lancer un automatisme validé, les gestes du Cellier |
| `configurer` | + nommer et ranger, brouillons d'automatismes, réglages permis, propositions (personnes, profils, appareils) |

Le tableau outil par outil est au § 5 ; un test vérifiera qu'aucun outil n'existe sans portée.

### 4.6 Expiration, révocation, bouton « couper l'accès distant »

- Chaque accord expire (90 jours par défaut) ; il se prolonge depuis le tableau de bord, avec le
  code de la maison.
- **Révoquer un accord** (Réglages › Connecteurs) : immédiat dans la box, qui refuse dès la
  requête suivante ; la box prévient le relais, qui répond `invalid_grant` au prochain
  rafraîchissement. La révocation ne dépend pas du relais.
- **Couper l'accès distant** (étape 3 de #136, I7) : coupe aussi la liaison au relais et suspend
  tous les accords ; la route du connecteur refuse tout. Couper se fait d'où l'on veut ; rallumer
  demande une personne avec le code, depuis la maison. Les accords suspendus reprennent s'ils
  n'ont pas expiré ; « Tout révoquer » est un geste distinct, pour le cas d'une fuite.
- Une personne qui quitte la maison (retirée de `people`) emporte ses accords.

## 5. Décision 3 : les outils

### 5.1 La garde, toujours

- Un ordre venu du connecteur est un ordre d'agent : `Origin::Mcp`, avec pour acteur le client et
  la personne de l'accord (`Claude, connecteur de <personne>`), et l'accord comme demandeur d'un
  ordre retenu. Aucune origine nouvelle, donc **aucun chemin nouveau dans la garde** : pièces
  protégées, appareils et valeurs protégés, heures calmes, `dashboard = "pin"`,
  `code_each_time`, `agents_may` s'appliquent tels quels.
- Un ordre retenu revient comme aujourd'hui (`awaiting_human_approval`) : une personne le valide
  sur le tableau de bord. Le connecteur ne valide jamais rien : `approve_automation` et
  `decide_request` n'existent pas pour lui, et une clé d'administration n'y est jamais acceptée.
- Débits par accord (bornes à fixer à l'étape C2, par exemple 120 appels et 30 écritures par
  minute), journal de chaque écriture avec la surface « connecteur ».

### 5.2 Les outils d'aujourd'hui

| Outil | Portée | Remarque |
|---|---|---|
| `system_status`, `list_devices`, `get_device`, `history`, `energy`, `get_journal` | `lire` | |
| `list_automations`, `get_automation`, `test_automation` | `lire` | l'essai ne fait rien agir |
| `pantry_overview`, `pantry_purchases` | `lire` | |
| `history_sql` | coupé à distance par défaut | lit tout l'historique sans le filtre des pièces ; ouvert par la maison dans le fichier |
| `camera_snapshot` | coupé à distance par défaut | l'image part chez le fournisseur de l'assistant ; `[mcp.remote] cameras = true` (fichier) l'ouvre en `lire`, pièces protégées toujours refusées |
| `send_command` | `piloter` | sous la garde |
| `pantry_add_item`, `pantry_remove_item`, `pantry_record_prices`, `pantry_propose_basket`, `pantry_choose_option`, `pantry_set_basket_status`, `pantry_record_purchases` | `piloter` | un panier n'est jamais payé par un agent (inchangé) |
| `set_label`, `save_automation_draft`, `pantry_save_product` | `configurer` | voir la règle des pièces protégées ci-dessous |
| `approve_automation`, `decide_request` | jamais | réservés à une personne ou à une clé créée sur la machine |

Chaque outil reçoit `readOnlyHint` (vrai pour `lire`) et `destructiveHint` : ChatGPT confirme
alors les écritures et laisse passer les lectures.

### 5.3 Les outils à ajouter pour « configurer »

Règle générale : **ce qui se défait s'applique tout de suite, au journal ; ce qui touche à
l'identité, à la sécurité ou au réseau devient une proposition** qu'une personne valide sur le
tableau de bord (comme un brouillon d'automatisme, comme une fiche du Cellier `pending`).

**Pièces**

- `list_rooms` (`lire`) : les pièces, leurs appareils, et lesquelles sont protégées.
- `set_label` (existant) et `rename_room` (`configurer`) : nommer, ranger, renommer.
- Règle déjà tenue par la garde, à garder prouvée pour le connecteur : **un agent ne fait jamais
  sortir un appareil d'une pièce protégée** (ni d'une pièce sous heures calmes propres, ni de
  « sans pièce » avec `protect_unassigned`) ; il ne renomme pas non plus un appareil déjà nommé
  (`label_verdict` et `room_change_needs_human` dans `moli-runtime`). `rename_room` passe par
  la même étiquette, appareil par appareil, donc par la même règle. Entrer dans une pièce
  protégée reste permis (cela protège davantage).
- Le plan dessiné (`PUT /api/plan`, `humain`) reste au tableau de bord.

**Personnes**

- `list_people` (`lire`) : prénoms et rôles, sans aucune position (ni zones, ni présence).
- `propose_person` (`configurer`) : ajouter un invité ou changer un nom ou les pièces d'un invité,
  en proposition qu'un propriétaire valide avec le code.
- Jamais : mot de passe, invitation, passage propriétaire, suppression, zones de présence.

**Réglages**

- `get_settings` (`lire`) et `set_setting` (`configurer`) sur une **liste fermée** tenue dans le
  code : réglages de l'assistant sans secret, langue de la maison, appareils montrés au tableau de
  bord. Le détail champ par champ se fixe à l'étape C1, au vu des routes actuelles
  (`/api/assistant/settings`, `/api/bricks/{id}`, `/api/devices/{id}/visibility`).
- Les prix de l'énergie, qui demandent déjà le code d'une personne, deviennent une proposition.
- Les réglages de la maison exprimés en points (une consigne de température lue par un
  automatisme) passent par `send_command`, donc par `piloter` et la garde.

**Ambiances**

- `list_ambiances` (`lire`) et `apply_ambiance` (`piloter`) : les ambiances intégrées
  (`moli-ambiance`), envoyées par le hub, donc retenues dans une pièce protégée.
- Les scènes (`[[scene]]`) vivent dans `moli.toml`, que le connecteur ne touche pas. Les rendre
  configurables à distance voudrait d'abord les déplacer dans les données, avec brouillon et
  validation comme les automatismes : hors de cette conception.

**Profils déclaratifs d'appareils**

- `list_catalogue` (`lire`) : les profils déclaratifs livrés et les modèles qu'ils reconnaissent
  (les pilotes en Rust n'y sont pas).
- `check_profile` (`lire`, revu à l'étape C1 : un calcul pur, rien de la maison n'est lu) :
  valide un `profile.toml` comme `moli-os profile check`, sans aucune requête réseau ; les
  fixtures viendront avec `propose_profile`.
- `propose_profile` (`configurer`) : dépose un paquet dans un dossier de propositions. **Rien
  n'est chargé** tant qu'un humain ne l'a pas approuvé (`moli-os profile trust` aujourd'hui, une
  page du tableau de bord avec le code plus tard), comme le veut la règle 9 de
  `ARCHITECTURE.md`. Les règles des profils ne changent pas : un secret ne voyage qu'en HTTPS
  vers l'hôte déclaré.
- `propose_device` (`configurer`) : demander l'ajout d'un appareil du réseau par son adresse avec
  un profil ; une personne le valide (la route actuelle `/api/integrations/devices` est
  `humain non`). Si le profil demande une clé, la personne la tape elle-même.

### 5.4 Interdit à distance, quelle que soit la portée

- **Secrets** : coffre, clé maître, clés d'API, clé de l'assistant, codes d'appairage, réseau
  Thread. Un modèle ne voit jamais un secret (règle 6 de `ARCHITECTURE.md`).
- **Le fichier** `moli.toml`, dont `[guard]`, `[server.*]`, `[mcp.*]` : écrit par une personne,
  jamais par un agent.
- **Machines** (`/api/machines/*`), installation et activation des intégrations (Airzone, Matter,
  TaHoma cloud, Tuya cloud), mises à jour, sauvegardes et restaurations.
- **Validations** : automatismes, ordres retenus, propositions. (Le Cellier garde sa règle : une
  fiche ne se confirme que par le choix d'une option que le foyer a fait.)
- **Identité** : code de la maison, sessions, téléphones, clés d'administration, accords de
  connecteur (un connecteur ne peut ni en créer ni en élargir un).
- **Vie privée** : enregistrements et revue des caméras, zones de présence, journal
  d'authentification.

## 6. Décision 4 : ce qui ne passe pas par le connecteur

Le connecteur configure et étend **par du déclaratif** : étiquettes, réglages, automatismes
(brouillons), profils (propositions), appareils (propositions). Il ne change pas le programme.

Changer le code Rust (un pilote natif, la garde, le hub, le tableau de bord) reste une PR sur le
dépôt public, relue et publiée dans une version, que la box reçoit par sa mise à jour habituelle.
Ce n'est pas une question de prudence seulement : un binaire qu'un agent pourrait réécrire à
distance n'aurait plus de garde. Ce que l'assistant d'un client peut faire de mieux, c'est
préparer une issue avec une reproduction ; un outil `lire` pourra plus tard produire un état
anonymisé (versions, intégrations, erreurs des pilotes, sans nom ni adresse ni secret) à y
joindre.

## 7. Menaces ajoutées et preuves

| Menace | Réponse | Preuve attendue |
|---|---|---|
| Jeton volé ou rejoué | 1 h, `aud` vérifiée, famille révoquée au rejeu d'un rafraîchissement | batterie d'attaque (C4) |
| Relais compromis | ne crée ni n'élargit d'accord (signés par la box) ; peut se servir des accords existants dans leur portée, comme un tunnel compromis (limite assumée) ; bouton qui coupe la liaison ; journal | test : accord inconnu ou portée élargie refusés |
| Hameçonnage de l'accord | code tapé dans la maison par une personne connectée à son nom, code de la maison ; l'hôte de retour ne prouve rien (il se recopie) : la carte montre l'âge et l'origine de la demande et met en garde, toute la maison est prévenue de chaque accord. Risque résiduel assumé (RFC 8628 § 5.4) en mode direct, fermé plus tard par une confirmation dans le navigateur même qui a ouvert la page | test : demande expirée, code faux, essais limités (C4) |
| Injection de prompt dans l'assistant | portée, garde, retenue pour une personne, débits | tests existants de la garde + portée par outil |
| Client malveillant (DCR, CIMD) | adresses de retour fermées par défaut, CIMD vers Internet public seulement | test : adresse privée refusée, hôte non listé refusé |
| Sortie d'une pièce protégée par une étiquette | refus déjà tenu par la garde pour tout agent | test de `rename_room` (C1) |
| Accord oublié | expiration, liste visible, départ d'une personne | test d'expiration et de retrait |

Mises à jour du modèle de sécurité, avec les PR concernées : I4 (portée par outil, route du
connecteur `jeton oui`, `/mcp` inchangé), I7 (le bouton coupe la liaison et suspend les
accords), I8 (accord créé, utilisé la première fois, révoqué), I10 (accords qui expirent et se
révoquent). § 5 point 4 renverra ici.

## 8. Découpage, compatible avec le plan de #136

Chaque étape est une petite PR validée au vu du code, comme celles de MaTa31. Rien ne casse sans
changement de configuration : sans `[mcp.remote]` ni `[server.relay]`, la maison se comporte
comme avant.

| Étape | Contenu | Dépend de | Où |
|---|---|---|---|
| C1 | Portées sur le MCP local : table outil → portée (un outil sans portée fait échouer un test), `readOnlyHint` et `destructiveHint` partout, `/mcp/readonly` = `lire`. Outils `list_rooms`, `rename_room`, `list_people`, `list_ambiances`, `apply_ambiance`, `list_catalogue`, `check_profile`, `get_settings`, `set_setting`, propositions (personnes, profils, appareils). Utile dès maintenant à la maison. | rien | `moli-os` |
| C2 | Accords de connecteur : stockage (empreintes seulement), page Réglages › Connecteurs, saisie du code, écran d'accord avec code de la maison, expiration, révocation, avis aux propriétaires ; le bouton « couper l'accès distant » les suspend. | étape 3 de #136 (sessions par appareil, bouton) | `moli-os` |
| C3 | Mode direct : serveur d'autorisation dans la box (métadonnées, DCR, CIMD, PKCE `S256`, `resource`, `iss`, rafraîchissement tournant), route `/connector/mcp`, lignes de `routes.txt`. Essai réel avec Claude et ChatGPT derrière un tunnel déclaré. | étape 4 de #136 (entrée `tunnel`, vérificateur JWKS, authentification récente) | `moli-os` |
| C4 | Événements du connecteur au journal d'authentification ; batterie d'attaque : jeton expiré, rejoué, mauvaise `aud`, accord révoqué, PKCE absent, adresse de retour non listée, portée élargie, CIMD vers une adresse privée. | étape 5 de #136 | `moli-os` |
| C5 | Liaison sortante : `[server.relay]`, enrôlement, défi signé, transport des requêtes MCP et des demandes d'accord, révocation poussée ; contrat écrit dans `docs/components/relais.md` ; un faux relais dans les tests. | C2, C3 | `moli-os` |
| C6 | Le relais lui-même, s'il devient un service commercial : serveur d'autorisation face aux assistants, URL unique, routage, exploitation, inscription éventuelle aux annuaires. | C5 | **privé, hors de ce dépôt** |

Passkeys et TOTP (étape 6 de #136) ne changent rien ici : ils renforcent la connexion de la
personne qui accorde.

## 9. Questions ouvertes

1. `agents_may` doit-il pouvoir exclure le distant (une valeur permise à la voix dans la maison,
   pas depuis un assistant en ligne) ? Proposition : une clé `remote = false` par entrée.
2. `history_sql` : le garder coupé à distance, ou le restreindre aux points que `lire` montre
   déjà ?
3. Faut-il une portée à part pour les caméras plutôt qu'un réglage du fichier ?
4. Le relais vérifie-t-il le certificat client mTLS d'OpenAI en plus d'OAuth ?
5. Quelles offres de Claude et de ChatGPT permettent un connecteur non publié qui écrit (non
   trouvé dans la documentation lue le 11 décembre 2026) ?
