# Modèle de sécurité

Le texte de référence de la sécurité de Moli : ce qu'on protège, contre qui, et les règles qui ne
doivent jamais être violées, chacune avec sa preuve. `SECURITY.md` (signaler une faille, ce que Moli
croit) et la doc des composants renvoient ici plutôt que de répéter ces règles. Toute PR qui touche
au modèle d'accès met ce document à jour : un invariant ou une menace en plus, ou une preuve.

Décidé dans #136. La suite se fait par petites PR, chacune validée au vu du code (§ 6).

## 1. Ce qu'on protège, du plus grave au moins grave

1. **Sécurité physique** : serrures, portail, chauffage, machines, pièces où l'on dort.
2. **Vie privée** : caméras, présence (qui est où), historique, enregistrements.
3. **Intégrité du contrôle** : automatismes, approbations, agents. Personne ne fait agir la maison à
   la place d'une personne de la maison. Seule exception, choisie par le propriétaire : son agent
   d'administration, avec une clé créée sur la machine (`moli-os admin-key new`, `components/api.md`
   § 4.5), valide automatismes et ordres retenus, journalisé et annoncé à la maison, jamais ce qui
   demande le code de la maison.
4. **Secrets** : coffre, clé maître, clés d'API des fournisseurs.
5. **Disponibilité** : la maison marche sans Internet et sans accès distant.

## 2. Qui menace

| Attaquant | Exemple |
|---|---|
| **Erreur d'installation** (la plus probable) | proxy ou VPN mal déclaré, sous-réseau trop large |
| Robot d'Internet | scans, essais de mots de passe en masse |
| Téléphone perdu ou volé | session encore ouverte |
| Ancien membre ou invité | séjour fini, accès gardé |
| Appareil compromis du réseau | prise, caméra, télé |
| Agent manipulé | injection de prompt, MCP appelé de l'extérieur |
| Page web ouverte par quelqu'un de la maison | DNS rebinding, formulaire ou script qui écrit vers Moli depuis un autre site |
| Fournisseur d'identité ou de tunnel compromis | impact total, probabilité faible |

La menace la plus probable est la mauvaise configuration : la conception la rend **difficile,
visible et refusée**, plutôt que de compter sur la doc.

## 3. Frontières de confiance

Internet → entrée déclarée (réseau de la maison, VPN, tunnel, proxy) → **Moli, qui revérifie
lui-même** → garde → pilotes → appareils.

Chaque frontière vérifie sans se fier à la précédente. Moli ne tient jamais l'identité d'un en-tête
qu'un intermédiaire lui passe en clair.

## 4. Invariants

« Prouvé » : un test le casse s'il est violé. « À venir » : l'étape du § 6 qui apportera la preuve.

| # | Invariant | Preuve |
|---|---|---|
| I1 | **Refus par défaut** : un chemin d'accès ou une route non déclarés sont refusés. | Prouvé pour les routes : `crates/moli-api/tests/routes.txt` et `routes.rs`. Entrées : `[server.remote]` ne retient que ce qui y est déclaré, tout autre relais est un inconnu, et rien de ce qu'un proxy déclaré transmet (`CF-Ray`, `Forwarded`, `X-Real-IP`) ne ramène un client à la maison (`a_declared_proxy_relays_strangers_known_by_the_hop_it_added`, `nothing_a_proxy_forwards_brings_the_client_home`, `nothing_a_vpn_device_sends_takes_it_out_of_the_remote_column` : `remote` ne dépend que de l'adresse). |
| I2 | **La position réseau ne prouve l'identité** que sur le réseau de la maison et les VPN déclarés. | Tests de `caller.rs` : `a_proxy_elsewhere_on_the_home_network_does_not_make_the_internet_the_household`, `a_declared_vpn_is_the_household_from_outside`. |
| I3 | **L'identité est une preuve cryptographique** vérifiée par Moli (mot de passe, assertion signée, plus tard passkey), jamais un en-tête en clair. | Assertion Cloudflare Access : tests de `access.rs`. Générique : étape 4. |
| I4 | **Moindre privilège** : les droits à distance sont un sous-ensemble des droits à la maison ; MCP reste à la maison sauf choix contraire ; un agent qui n'a qu'à lire se branche sur `/mcp/readonly` (les outils d’écriture n’y existent pas), et la maison coupe un outil pour tous (`[mcp] disabled_tools`). | Colonne `distant` de `routes.txt` (`/mcp` et `/mcp/readonly` `non`, vérifié) ; outils absents et refusés vérifiés par `tests/http.rs` (`mcp_readonly_route_refuses_every_write`, `mcp_tool_switched_off_by_the_house_is_gone`) ; chaque outil a une portée (`lire`, `piloter`, `configurer`, maison seulement : `SCOPES` de `mcp.rs`, `every_tool_has_its_scope_and_says_whether_it_reads_only`), `/mcp/readonly` garde la portée `lire` ; appliquée route par route derrière un proxy déclaré par `routes.rs` ; `agents_machines_and_secrets_stay_at_home` (`remote.rs`). Pour `[server.access]` : à choisir, étape 4. Connecteur distant (`[mcp.remote]`, [connecteur.md](components/connecteur.md)) : route à part `/connector/mcp` (`jeton oui`), un jeton OAuth d'un accord vivant et rien d'autre, outils de la portée de l'accord, jamais ceux d'une personne ni, sauf choix du fichier, caméras et historique brut (`tests/connector.rs`). |
| I5 | **Échec fermé** : config invalide, fournisseur d'identité injoignable, fichier illisible = refus, jamais ouverture ; un fichier illisible n'est jamais écrasé. | `a_file_that_is_not_valid_is_never_overwritten` (règles de l'assistant), tests de `people.rs`, `a_trim_keeps_the_lines_it_could_not_read_aside` (historique des automatismes) ; entrées : étape 2. |
| I6 | **Sûr par défaut** : l'accès distant est coupé tant qu'aucune entrée n'est déclarée ; les combinaisons dangereuses sont refusées au démarrage. | Rien de déclaré : comportement d'avant. `[server.remote]` refusé au démarrage et par `moli-os check-config` s'il ouvrirait Internet (sous-réseau public, proxy public, proxy dans un VPN) : `what_would_open_the_house_to_the_internet_is_refused`, `a_remote_that_would_open_the_internet_is_refused` (sous-réseau avec bits d'hôte), `a_subnet_holds_its_addresses_only` (y compris `::ffff:…`), `the_tunnel_and_a_proxy_cannot_share_127_0_0_1` (tunnel et proxy sur `127.0.0.1`). |
| I7 | **Indépendance locale** : rien de la maison ne dépend de l'accès distant ni d'un compteur ; un bouton coupe tout le distant. | Connecteur distant : « Couper l'accès distant » suspend tous les accords, rallumer demande une personne avec le code depuis la maison (`a_grant_is_revoked_and_the_remote_access_switched_off_from_the_dashboard`). Le reste : étape 3. |
| I8 | **Traçabilité** : chaque événement distant est journalisé avec la vraie IP, sans secret ; les propriétaires sont avertis d'un nouvel appareil. | Avis d'appairage d'un téléphone (existant) ; journal d'authentification : étape 5. |
| I9 | **Surface minimale** : Moli n'écoute jamais Internet directement ; garde `Host` sur toutes les routes (un nom que la maison n'a pas déclaré est refusé : le DNS rebinding passe par un nom, jamais par une IP) ; une écriture qu'un navigateur envoie depuis un autre site (`Origin`, `Sec-Fetch-Site`) est refusée. Le réseau de la maison fait confiance au tableau de bord, pas à toute page que ses navigateurs ouvrent (`crates/moli-api/src/guard.rs`, [api.md § 1.2](components/api.md)). | Garde `Host` : `foreign_host_is_rejected_everywhere` et tests de `guard.rs` ; écoute sur une adresse publique signalée au démarrage et par `check-config` (point 4 de la revue de #213). |
| I10 | **Révocable et limité dans le temps** : chaque session et chaque appareil, seul ou tous ensemble. | Sessions PIN de 30 jours (existant) ; accords de connecteur : 30, 90 ou 365 jours, retirés un par un ou tous, jeton d'accès d'une heure, rafraîchissement tournant dont le rejeu révoque l'accord (`a_grant_typed_at_home_opens_the_tools_of_its_scope_and_no_more`) ; par appareil : étape 3. |

### Véhicules : jeton dédié, droits explicites, budgets séparés

Le jeton d'un véhicule (seul son SHA-256 est configuré) ouvre uniquement ses envois Torque,
son tableau de bord et les actions fixes que le propriétaire a déclarées. Il ne donne ni accès
aux autres véhicules, ni au carnet complet, ni aux routes générales de la maison. Les actions
passent par le hub avec `Origin::Household` : pièces protégées, appareils protégés et mode PIN
restent sous la garde. Retirer ou remplacer le hash, puis redémarrer, révoque le jeton.

Les quotas des véhicules authentifiés sont séparés de ceux des jetons refusés ; plusieurs
voitures sur une même connexion gardent chacune leur budget. Les envois GET et POST partagent
le même quota. Les horodatages des relevés sont contrôlés, et le dernier horodatage accepté
est conservé avec le kilométrage pour ne pas recompter un lot après un redémarrage.

Preuves : `crates/moli-api/tests/vehicles.rs` (jetons, périmètre, quotas, garde) et
`crates/moli-vehicles/src/lib.rs` (rejeux, carnet et calcul des distances).
Le jeton est dans l'URL pour Torque : le proxy ne doit pas journaliser ces URL complètes.

### TaHoma cloud : observation privée et déconnexion

Les routes du complément cloud exigent un propriétaire authentifié ; elles restent classées
`humain non` dans l'inventaire, avec une vérification propriétaire supplémentaire dans leur
extracteur. La déconnexion est accessible même après retrait de la configuration cloud. Elle
efface uniquement les données cloud de l'instance choisie, sans retirer les secrets du pilote
local. Elle n'envoie aucune commande à un équipement ou à un scénario.

Une déconnexion invalide la génération persistante avant de purger le catalogue ; une ancienne
écriture encore en cours ne doit pas pouvoir le recréer. Les observations sont chiffrées dans
un fichier séparé du coffre, et une observation identique ne réécrit pas ce fichier. La dernière
lecture conservée après redémarrage ne prouve jamais la disponibilité actuelle du compte.

Preuves : `crates/moli-api/tests/overkiz.rs` (propriétaire, refus des invités et déconnexion),
les tests du stockage privé dans `crates/moli-runtime/src/` (génération, concurrence, écriture
durable et chiffrement), `crates/moli-overkiz/src/cloud/runtime_tests.rs` (session, reprise et
indépendance locale) et `crates/moli-os/src/backup.rs` (restauration sans cache plus récent).

### Airzone : autoriser et révoquer le pilotage

Les routes d'installation Airzone exigent une personne authentifiée avant de lire le corps
de la demande ; elles sont classées `humain non` dans l'inventaire. Une session encore valide
ne suffit pas pour activer le pilotage : le serveur vérifie aussi le rôle propriétaire et le
code fourni dans cette demande, avec le même compteur d'essais que la connexion. Ce code ne
parvient ni au gestionnaire des passerelles ni au journal. Le retour en lecture seule reste
accessible à une personne authentifiée sans nouveau code.

Un `enabled = false` ou `read_only = true` explicite dans le TOML reste prioritaire sur le
registre. Si ce registre ne peut pas être enregistré, retirer une passerelle ou révoquer son
pilotage prend tout de même effet en mémoire ; l'interface indique que ce résultat n'est pas
garanti après redémarrage. Une restauration ancienne sans registre ne conserve pas les
autorisations d'un registre plus récent.

Preuves : les tests `airzone_control_requires_a_fresh_code_in_the_request_not_only_a_session`,
`airzone_control_denies_non_owners_even_with_the_code_but_allows_revocation` et
`airzone_fresh_code_attempts_share_the_session_lockout` dans `crates/moli-api/tests/http.rs` ; les
tests de modes dans `crates/moli-os/src/managed_airzone/tests/modes.rs` ;
`legacy_restore_clears_newer_airzone_registry_but_preserves_unrelated_omissions` dans
`crates/moli-os/src/backup.rs`.

### Tesla : connecter le compte voiture

Les routes du compte Tesla (`GET /api/integrations/tesla/{instance}`,
`POST …/sign-in`, `POST …/sign-out`) sont classées `humain non` : une personne
authentifiée depuis le tableau de bord, et le serveur vérifie en plus le rôle
propriétaire. Pour coller l'adresse de fin de connexion (ou pour se déconnecter),
le code de la maison doit aussi figurer dans la demande, avec le même compteur
d'essais que la connexion. L'adresse collée porte un `state` que le pilote doit
reconnaître : un code d'une page plus ancienne ou d'un autre navigateur est
refusé. Le code ne parvient ni au journal ni à la file d'approbation (la commande
est masquée, valeur journalisée en `null`). Les points `sign_in_url` /
`sign_in` / `sign_out` sont internes : toute écriture normale est refusée, et
seule la route de setup (owner + code de la maison frais + `state`
correspondant) peut compléter ou annuler la connexion. Précision : le hub
n'applique pas encore le `read: false` de ces points, si bien que la valeur de
`sign_in_url` — l'adresse de la page de connexion, un lien à ouvrir et non un
secret — reste visible dans l'API des appareils ; la protection porte sur
l'écriture, le journal et le `state`. La déconnexion efface le jeton de
rafraîchissement du coffre chiffré, et les hôtes `api_host` / `auth_host` sont
bornés à la liste fermée des adresses officielles Tesla, refusée au chargement
(I5) : un fichier copié ne peut pas rediriger le secret du client vers un tiers.

Preuves : les tests `tesla_setup_requires_owner_and_a_fresh_code_in_the_request_not_only_a_session`
et `tesla_setup_denies_non_owners_even_with_the_code` dans `crates/moli-api/tests/http.rs` ;
`an_unknown_host_is_refused_at_load` dans `crates/moli-tesla/src/lib.rs` ;
`redacted_command_refuses_points_that_are_not_internal_credentials` dans
`crates/moli-runtime/tests/hub.rs` (la borne de la commande masquée : seul un
point texte, config, non lisible et non inscriptible est accepté).
### Matter : ajouter un appareil depuis l'interface

Les routes `/api/integrations/matter/pairings` exigent une personne : un agent est refusé, et
la demande doit venir de l'interface (origine `ui`). Comme tout `/api/integrations`, elles
restent à la maison ; elles sont classées `humain non` dans l'inventaire. Un seul ajout tourne
à la fois ; celui que plus personne ne suit est abandonné au bout de 60 s.

Le code d'appairage va en mémoire au pilote qui tourne : il n'est ni écrit au coffre, ni
journalisé, ni renvoyé. Le réseau Thread (dataset) est un secret : la page peut l'envoyer une
fois, Moli le garde chiffré au coffre (`thread_dataset`), et aucune route ne le renvoie ni ne
l'écrit dans un journal. Moli ne lit le réseau Thread qu'à l'adresse `otbr` de la configuration,
jamais à une adresse venue de la page.

L'écran qui relaie le Bluetooth (navigateur ou appli) ne voit que des octets BTP : PASE,
l'attestation, l'installation du fabric, l'envoi du réseau Thread et CASE restent dans Moli.
Dans l'appli Android, le pont Bluetooth ne répond qu'à la page de la maison, avec le même
contrôle d'hôte et de nonce que les autres messages.

Preuves : les lignes `matter/pairings` de `crates/moli-api/tests/routes.txt` ;
`the_code_never_shows_in_debug` et `reports_are_bounded_bytes` dans
`crates/moli-api/src/matter_pairing.rs` ; `one_pairing_at_a_time` et
`failures_are_worded_without_their_fields` dans `crates/moli-matter/src/live.rs`.

### Garde : le code à chaque fois, ce que les agents peuvent, les valeurs protégées

Trois règles de `[guard]`, écrites par une personne dans le fichier, jamais par un agent :

- `[[guard.code_each_time]]` (point + valeurs, toutes si aucune) : cet ordre attend le code
  tapé pour lui, même d'une personne dont la session est ouverte (désarmer l'alarme). Il reste
  en attente ; valider sans code est refusé (`CodeNeeded`) et il attend toujours. Le code
  arrive dans la demande de validation (`pin`), vérifié comme à la connexion et avec le même
  compteur d'essais, et seulement pour une personne en session (sans session, aucun code n'est
  essayé). Seul un automatisme validé passe sans : **le valider ou l'allumer demande donc le code**
  dès qu'il porte un tel ordre (un `toggle` sur le point compte), une session seule ne suffit
  pas. Les ordres que la maison envoie en son nom (`system` : scènes, luminaires, charges
  pilotées) sont retenus comme les autres, et une scène ou une charge qui en viserait un est
  refusée au démarrage. La valeur se compare par son sens, une fois validée pour le point.
- `[[guard.agents_may]]` (point + valeurs) : un agent (l'assistant, une voix, MCP, un script)
  peut donner cet ordre lui-même sur une commande ou un appareil protégé, sans qu'une personne
  le valide (armer l'alarme à la voix). Les pièces protégées et les heures calmes s'appliquent
  toujours, et une valeur non listée attend une personne comme avant. Donc sans effet avec
  `dashboard = "pin"` (tout ordre y attend le code), ni avec `protect_unassigned` pour un
  appareil sans pièce.
- `protected_points = ["<appareil>/<clé>"]` : une seule valeur d'un appareil (la prise d'une
  multiprise derrière un ordinateur ou un congélateur) attend une personne, quelle que soit la
  pièce, pour toute origine sauf une session (`ui`), la maison (`system`) et un automatisme
  validé ; le tableau de bord sans code attend aussi. Les autres valeurs de l'appareil restent
  libres. Une entrée mal formée (sans `/`) empêche le démarrage plutôt que de ne rien protéger.
  Preuve : `a_protected_point_is_held_for_everyone_but_a_person` dans
  `crates/moli-runtime/tests/hub.rs`.

Sans ces sections, rien ne change. Preuves : `some_orders_want_the_code_each_time_even_from_a_session`,
`the_house_s_own_orders_and_toggles_want_the_code_each_time_too` et
`agents_may_what_a_person_allowed_them_in_the_file` dans `crates/moli-runtime/tests/hub.rs` ;
`a_rule_reads_the_value_by_meaning_not_by_spelling` dans `crates/moli-runtime/src/guard.rs` ;
`the_code_on_a_decision_is_tried_only_in_a_session` (code faux, compteur partagé avec la
connexion, code juste sans session) et `an_automation_that_disarms_is_approved_with_the_code`
dans `crates/moli-api/tests/household.rs` ;
`a_scene_never_carries_an_order_that_wants_the_code_each_time` dans `crates/moli-os/src/config.rs`.

### Garde : les lumières à la voix (`voice_lights`), coupé par défaut

`[guard] voice_lights = true`, écrit par une personne dans le fichier (jamais par un écran, l'API
ou un agent) : une lumière qu'un **satellite vocal physique** allume ou éteint est jugée comme un
ordre de la famille à son tableau de bord sans code (`household`), et non comme celui d'un agent.
Concrètement, **seules les heures calmes ne la retiennent plus** : dire « éteins la lumière » la
nuit marche sans que personne valide la demande avec le code.

Ce que le réglage ne change pas :

- **Pièces protégées** (`protected_rooms`), **appareils protégés** (`protected_devices`, membres
  d'un groupe compris) et **appareils sans pièce** (`protect_unassigned`) : l'ordre attend une
  personne, comme pour la famille au tableau de bord.
- **`dashboard = "pin"`** : tout ordre attend le code, celui-ci aussi.
- **Images d'une caméra protégée** (sa pièce, aucune pièce avec `protect_unassigned`, ou elle-même
  dans `protected_devices`) : image, direct et passé pour une personne avec le code seulement, jamais
  pour un agent (`Hub::image_protection`, `a_protected_camera_shows_itself_to_a_person_only` dans
  `crates/moli-api/tests/http.rs`).
- **Image jointe à un message** (`notify` + `image`) : une caméra d'une pièce ou d'un appareil
  protégé est refusée à la vérification (même pour une clé d'administration) et retirée à
  l'envoi, sauf si une personne l'a écrite dans `[guard] notify_images` (fichier seulement).
- **`[[guard.code_each_time]]`** : un ordre qui veut le code à chaque fois le veut toujours.
- **Ce qu'est une lumière** : un appareil qui sait faire un niveau, une couleur ou un blanc
  (`brightness`, `color`, `color_temp`), jamais d'après son nom ; seulement son point
  marche/arrêt (`on_off`), avec `true` ou `false`. Un groupe ne compte que si aucun membre,
  à n'importe quelle profondeur, n'est une serrure ou une machine au travail (`lock`,
  `control`). Une prise, un réglage, un niveau ou une couleur restent des ordres d'agent.
- **Qui est un satellite** : établi par le serveur (le tour que le pilote du satellite ouvre
  lui-même, `satellite:<appareil>`), jamais d'après la demande : `surface` et `spoken` d'un appel
  HTTP ou MCP ne donnent aucun droit. L'assistant écrit, le micro du tableau de bord, MCP et les
  automatismes gardent la garde des agents.
- **Le journal** : ces ordres restent de l'origine `assistant`, avec l'acteur `Moli (voix)`.

Limite : quiconque parle assez fort près d'un satellite peut allumer ou éteindre une lumière
pendant les heures calmes ; c'est ce que le réglage accepte, et pourquoi il est coupé par défaut.

Preuves : `a_satellite_switches_a_light_in_quiet_hours_and_says_a_short_word`,
`without_the_setting_quiet_hours_hold_a_satellite_s_light`,
`the_satellite_cannot_be_claimed_by_a_request` et `the_setting_keeps_every_other_protection`
dans `crates/moli-assistant/src/voice_lights_tests.rs`.

Limite connue : un automatisme validé **avant** qu'une règle `code_each_time` soit écrite
continue de tourner ; après avoir ajouté la règle, le revalider (avec le code). Moli les nomme
au démarrage (avertissement au journal) : la validation retient si le code a été tapé
(`approved_with_code`, hors de l'empreinte, jamais repris de ce qui est enregistré). Un
automatisme validé avant cette version est nommé aussi tant qu'il n'est pas revalidé. Preuve :
`an_automation_approved_before_the_rule_is_named_at_start` dans `crates/moli-automation/tests/engine.rs`.

## 5. Règles de conception

Ce que les PR suivantes respectent, décidé dans #136 :

1. **Rien ne casse sans changement de config.** Le réseau de la maison et `[server.access]`
   marchent comme avant. Une entrée nouvelle (`vpn`, `proxy`, `tunnel`) s'ajoute, elle ne devient
   pas obligatoire. Ce qui restreint l'accès existant par Cloudflare Access (colonne `distant`,
   authentification récente) se choisit.
2. **Proxy** : l'IP du client n'est crue que venant d'une adresse de proxy déclarée, et seulement
   le dernier saut (la valeur ajoutée par ce proxy, pas celles que le client a pu écrire avant).
   Tout autre en-tête de relais est celui d'un inconnu. Un proxy ou un tunnel n'est jamais « le
   foyer ».
3. **La force brute ne bloque jamais la maison** : comptée par (IP réelle, compte) ; le réseau de
   la maison ne dépend d'aucun compteur.
4. **Agents** : MCP coupé à distance par défaut ; s'il est ouvert, un jeton dédié, limité et qui
   expire, et la garde s'applique toujours.
5. **Ce qui ouvre ou engage la maison** demande à distance une authentification récente, pas une
   session ancienne.
6. **Moli ne fait pas le bouncer** : CrowdSec, fail2ban ou le pare-feu bloquent devant Moli, à
   partir de son journal d'authentification (étape 5).

## 6. Étapes

1. Fait (#137) : ce document et la colonne `distant` de `routes.txt`.
2. Fait : entrées déclarées dans `[server.remote]` (`vpn`, `proxies` ; le réseau de la maison et
   `[server.access]` restent comme avant), colonne `distant` appliquée, règles au démarrage et
   dans `check-config` (I1, I2, I4, I6, I9). Une entrée `tunnel` générique vient avec l'étape 4.
3. Sessions par appareil, révocation, bouton « couper l'accès distant » (I7, I10).
4. Identité signée générique (JWKS : Cloudflare Access, Authentik, Authelia, Pomerium, Keycloak)
   et authentification récente (I3, I4).
5. Journal d'authentification, fichiers CrowdSec et fail2ban dans `tools/`, batterie d'attaque
   contre une instance jetable (I8).
6. Passkeys et TOTP.

Piste à développer (pas dans cette série) : **Pangolin**, un accès distant par un VPS que
l'utilisateur possède (tunnel WireGuard sortant de la maison, proxy et identité sur son propre
serveur), plutôt que par le réseau d'un tiers comme Cloudflare. Il se brancherait sur les mêmes
entrées déclarées (`tunnel`, étape 4) : Moli revérifie tout, la colonne `distant` et les invariants
ne changent pas.
