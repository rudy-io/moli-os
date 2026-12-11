# Connecteur distant : un assistant pilote la maison depuis Internet

Le connecteur laisse un assistant (Claude, ChatGPT, ou tout client MCP qui parle OAuth 2.1)
atteindre le MCP de la maison depuis Internet, avec un accord qu'une personne donne dans le
tableau de bord. Conception et raisons :
[`docs/superpowers/specs/2026-12-11-connecteur-distant-design.md`](../superpowers/specs/2026-12-11-connecteur-distant-design.md).

Ce document décrit le **mode direct** : la box est son propre serveur d'autorisation, derrière le
tunnel ou le proxy que la maison a déjà. Le mode relais (une adresse unique pour toutes les
maisons, liaison sortante de la box) viendra ensuite ; il garde la box comme autorité des accords.

## Mise en route

1. Une entrée depuis Internet existe déjà (tunnel Cloudflare, proxy inverse) et donne un nom à la
   maison, par exemple `maison.example`. Si Cloudflare Access protège ce nom, laissez passer sans
   Access les chemins `/.well-known/oauth-*`, `/oauth/*` et `/connector/mcp` : les serveurs
   d'Anthropic et d'OpenAI n'ont pas de cookie Access. Le connecteur s'authentifie lui-même.
2. Dans `moli.toml` :

   ```toml
   [mcp.remote]
   url = "https://maison.example/connector/mcp"
   # max_days = 365            # accord le plus long qu'une personne peut donner
   # redirect_hosts = []       # autres hôtes de retour (claude.ai et chatgpt.com le sont toujours)
   # cameras = false           # camera_snapshot par le connecteur (l'image part chez le fournisseur)
   # history_sql = false       # history_sql par le connecteur (tout l'historique, positions comprises, sans aucun filtre)
   ```

   L'hôte de `url` est ajouté aux hôtes permis. `moli-os check-config` refuse une adresse qui
   n'est pas `https://<hôte>/connector/mcp`.
3. Dans l'assistant, ajoutez un connecteur MCP personnalisé avec cette adresse. Sa page
   d'autorisation n'affiche qu'un **code de 8 caractères**, valable 10 minutes.
4. Dans Moli, page Système, carte **Connecteurs**, connecté à votre nom : tapez ce code. Moli
   montre le nom du client, l'hôte où il sera renvoyé (`claude.ai`, `chatgpt.com`), ce qu'il
   demande, depuis quand la page est ouverte et d'où (même endroit que vous, ou l'adresse et le
   pays). Choisissez la portée (on peut baisser, jamais monter) et la durée (30, 90 ou 365
   jours), puis confirmez avec le **code de la maison**. La portée `configurer` est réservée à un
   propriétaire. Toute la maison est prévenue de l'accord.
5. La page de l'assistant se met à jour seule et le renvoie chez lui : c'est branché.

## Portées

| Portée | Outils |
|---|---|
| `lire` | les outils de portée `lire` de [api.md](api.md#portées-des-outils) |
| `piloter` | + ordres sous la garde, ambiances, gestes du Cellier |
| `configurer` | + noms, pièces, brouillons d'automatismes, fiches du Cellier |

Jamais par le connecteur, quelle que soit la portée : valider un automatisme ou un ordre retenu
(`approve_automation`, `decide_request`), et sauf choix de la maison dans le fichier,
`camera_snapshot` et `history_sql`. Un outil coupé par `[mcp] disabled_tools` l'est aussi ici. La
garde s'applique comme pour tout agent (origine `mcp`) : pièces protégées, heures calmes, code à
chaque fois ; un ordre retenu attend une personne dans le tableau de bord.

## Le risque qui reste : un code envoyé par quelqu'un d'autre

Le code va au navigateur qui a ouvert la page d'autorisation. Quelqu'un qui ouvre cette page
chez lui puis convainc une personne de la maison de taper son code (« c'est pour activer ton
assistant ») obtiendrait l'accord : le nom du client et l'hôte de retour se recopient. C'est le
risque connu des parcours à code (RFC 8628 § 5.4). Les parades :

- la carte dit depuis quand la page est ouverte et d'où, et rappelle de ne taper qu'un code vu
  soi-même sur son écran ;
- toute la maison reçoit un avis à chaque accord ; la première utilisation et chaque geste
  (commande, écriture) sont au journal, mais pas les lectures : un accord `lire` lit en silence,
  d'où l'avis et la carte ;
- l'accord est à la personne qui l'a donné, au plus de la portée demandée, borné dans le temps ;
  il se retire d'un geste, et couper l'accès distant les suspend tous.

Une confirmation dans le navigateur même qui a ouvert la page (sans code à recopier) fermerait ce
risque ; elle viendra avec le mode relais.

## Retirer, couper

- **Retirer** un accord (la personne qui l'a donné, ou un propriétaire) : refusé dès la requête
  suivante ; son jeton de rafraîchissement ne vaut plus rien.
- **Couper l'accès distant** : n'importe qui du foyer, d'où qu'il soit. Tous les accords sont
  suspendus, aucune autorisation nouvelle n'est possible (l'assistant est renvoyé chez lui avec
  `access_denied`), et l'assistant reçoit `503` (pas `401`) : il garde ses jetons. **Rallumer** :
  une personne, avec le code de la maison, depuis le réseau de la maison ou la machine elle-même
  (pas par le tunnel, un proxy ni un VPN) ; les accords encore valables reprennent.
- **Tout retirer** : pour une fuite.
- Un accord expire seul ; une personne retirée de la maison emporte les siens, même si quelqu'un
  est ajouté ensuite sous le même nom. Une personne rétrogradée perd ceux que son nouveau rôle ne
  permet pas, pour de bon (ils ne reviennent pas avec le rôle) : un propriétaire redevenu membre,
  ses accords `configurer` ; une personne devenue invitée, tous (un invité est borné à ses pièces,
  un accord ne l'est pas, et un invité n'en donne pas).

## Ce que fait la box (OAuth 2.1)

| Route | Rôle |
|---|---|
| `GET /.well-known/oauth-protected-resource[/connector/mcp]` | RFC 9728 : `resource` = l'adresse du connecteur, un seul serveur d'autorisation |
| `GET /.well-known/oauth-authorization-server` | RFC 8414 : PKCE `S256`, client public (`none`), `iss` dans la réponse |
| `POST /oauth/register` | enregistrement dynamique (RFC 7591), adresses de retour sur la liste fermée : `claude.ai`, `claude.com`, `chatgpt.com`, la boucle locale (`localhost`, `127.0.0.1`, `::1`), et `redirect_hosts` ; client public (`none`) même si le client demande une autre méthode ; gardé en mémoire seulement tant qu'aucun accord ne le nomme |
| `GET /oauth/authorize` | affiche le code à taper ; la page se rafraîchit puis renvoie l'assistant avec un code à usage unique (60 s), `state` et `iss` |
| `POST /oauth/token` | `authorization_code` (PKCE vérifié, `redirect_uri` et `client_id` identiques, `resource` = le connecteur) ou `refresh_token` |
| `POST /connector/mcp` | `Authorization: Bearer` d'un accord vivant ; sinon `401` avec `WWW-Authenticate: Bearer resource_metadata=…` |

- **Jeton d'accès** : opaque, 1 heure. **Jeton de rafraîchissement** : tournant, à usage unique,
  meurt après 30 jours sans usage et au plus tard avec l'accord. Le dernier échangé qui revient
  dans la minute (deux requêtes ensemble, une réponse perdue) est refusé sans plus ; un plus
  ancien, ou plus tard, révoque l'accord entier (rejeu).
- La box ne garde que l'**empreinte SHA-256** des jetons, dans ses propres secrets chiffrés, avec
  les accords et les clients enregistrés. Les autorisations en attente et les codes à usage unique
  ne vivent qu'en mémoire (bornés : 5 000 en attente, 5 par appelant).
- La portée effective est celle que la box a enregistrée pour l'accord, jamais celle que le client
  prétend. La route du connecteur est hors du préfixe `/mcp` : une clé d'administration n'y est
  jamais lue, et ni le réseau de la maison ni un cookie n'y ouvrent quoi que ce soit.
- Le journal nomme l'accord (`Claude (connecteur de Sam)`), pas ce que l'agent déclare ni ce que
  le client dit s'appeler. Le nom d'un client perd ses caractères invisibles (sens d'écriture,
  largeur nulle).
- Où sont les gens ne sort pas : les appareils des pilotes `phones`, `people` et `presence` (comme
  pour un invité) n'existent pas pour le connecteur, et les points `latitude`, `longitude`,
  `accuracy` et `wifi` de tout appareil (une voiture) non plus. `test_automation` n'est pas offert
  (un essai lit n'importe quel point pour de vrai) et `get_automation` ne rend pas les dernières
  exécutions. `history_sql`, coupé par défaut, n'a pas ce filtre.
- Budgets, par appelant et par fenêtre de 10 secondes : enregistrement et jetons 30, page
  d'autorisation 10, MCP 120, saisie de code 10 ; et 120 appels MCP par minute et par accord. Au
  plus 5 000 autorisations en attente, 5 par adresse (une adresse IPv6 compte par son /64) et 5
  par client.
- Si les accords enregistrés deviennent illisibles, la box ne les écrase pas : l'accès distant
  reste coupé (la carte le dit, et rallumer est refusé) et rien ne s'écrit tant qu'une personne
  n'a pas réparé.

## Journal et avis

Au journal (page Système) : accord donné, première utilisation, retiré, jeton rejoué, personne
partie, accès coupé, rallumé ; jamais un jeton. Un avis à toute la maison pour un accord donné et
pour un jeton rejoué.

Pas encore : les documents de métadonnées de client (CIMD, annoncés `false`) ; la prolongation
d'un accord sans le redemander ; le mode relais.
