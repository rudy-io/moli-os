# Voiture Tesla (API officielle)

Moli lit la voiture de la maison par l'API officielle de Tesla (celle que l'appli
officielle utilise) : niveau de batterie, autonomie, recharge en cours, puissance de
charge, prises branchées, portes verrouillées, mode vigie, températures. La voiture se
lit, mais ne s'ordonne pas encore : les voitures récentes refusent toute commande non
signée (Vehicle Command Protocol) ; les commandes signées — démarrer et stopper la
charge, verrouiller et déverrouiller, mode vigie on/off — arriveront dans une version
prochaine.

Ce pilote n'est affilié à Tesla en rien. Chacun crée sa propre application avec son
compte développeur Tesla — la relation avec Tesla reste entre la personne et Tesla, et
le projet ne fournit ni clé ni client partagé. L'usage de l'API Fleet peut avoir un
coût selon les conditions de Tesla : à vérifier avant de créer l'application.

## Ce que Moli ne prend pas

- Ni le numéro de série (VIN) de la voiture, ni sa position, ni l'historique des
  trajets : rien de tout cela n'est lu ni gardé. Les permissions demandées ne
  contiennent pas `vehicle_location` — Tesla ne renvoie donc pas la position.
- Pas de commandes pour l'instant : la voiture se lit seule. Quand les commandes
  signées arriveront, elles porteront sur la recharge, le verrou et la vigie — jamais
  sur la marche du véhicule (pas de démarrage à distance).
- La connexion du compte est un geste du propriétaire, depuis le tableau de bord :
  l'adresse de la page de connexion est servie par la route réservée au
  propriétaire (session + code de la maison), et la valeur collée ne passe jamais
  par le journal ni la file d'approbation (commande masquée). Les points internes
  (`sign_in_url`, `sign_in`, `sign_out`) sont déclarés non lisibles et
  non inscriptibles : l'écriture est effectivement refusée par le hub, mais la
  lecture n'y est pas encore appliquée, si bien que la valeur de `sign_in_url`
  reste visible dans l'API des appareils — or c'est une adresse de page de
  connexion (un lien à ouvrir), pas un secret. La protection réelle porte sur
  l'écriture (refusée), le journal (valeur nulle) et le `state` qui lie le code
  collé à la page ouverte.
- Le jeton de rafraîchissement ne vit qu'au coffre chiffré : jamais dans un fichier,
  un point ou le journal.
- Le pilote ne réveille jamais la voiture lui-même : il lit quand elle répond, aux
  périodes ci-dessus, et respecte les temps de pause demandés par Tesla (429,
  bornés entre 60 s et 6 h).

## Connexion

Le compte se connecte une fois, depuis le tableau de bord (Système, pilote tesla),
par le propriétaire seul (session + code de la maison) : le pilote affiche
l'adresse de la page de connexion de Tesla ; on s'y connecte avec son compte
Tesla, et la page finit sur l'URI de redirection enregistrée sur l'application
(l'option `redirect_uri` du pilote) avec le `code=` dans l'adresse — souvent une
page d'erreur dans le navigateur, c'est normal : c'est l'adresse qui compte. On
copie cette dernière adresse et on la colle dans le formulaire Tesla du
tableau de bord. L'adresse porte aussi un paramètre `state` qui la lie à la
page affichée : un code d'une page plus ancienne ou d'un autre navigateur est
refusé. Tout se passe chez Tesla, Moli ne voit jamais le mot de passe, et le
code collé ne passe jamais par le journal ni la file d'approbation. Le
formulaire du tableau de bord arrive avec la tuile Tesla (PR #168) ; les routes
REST (`GET /api/integrations/tesla/{instance}`, `POST …/sign-in`,
`POST …/sign-out`, owner + code de la maison requis) existent dès ce pilote et
font la même chose.

En échange, Tesla donne un jeton de rafraîchissement qui vit au coffre chiffré
(`refresh_token`) : il est à usage unique et tourne à chaque échange — Moli en garde
toujours le dernier, jamais dans un fichier. Il expire au bout de trois mois : reconnecter
le compte depuis le tableau de bord (la même opération).

Le client public partagé de l'appli Tesla a été retiré par Tesla (2026) : une
application personnelle est **obligatoire**. Crée-la sur
[developer.tesla.com](https://developer.tesla.com) (permissions `openid`,
`offline_access`, `user_data`, `vehicle_device_data`), enregistre-y une
URI de redirection (par ex. `https://example.com/moli-tesla` — la page n'a pas besoin
d'exister), puis dépose ses identifiants au coffre : `moli-os secrets set tesla
client_id …` puis `tesla client_secret …` (valeur par un tube, jamais au clavier).
Les deux sont nécessaires : à chaque connexion, Moli enregistre l'application dans
la région du serveur (`POST /api/1/partner_accounts` avec un jeton
`client_credentials`, idempotent) — sans cet enregistrement, tous les appels
véhicule renvoient 412 « must be registered in the current region ».
L'enregistrement exige aussi que le domaine de l'application héberge publiquement
une clé publique EC P-256 (PEM) à
`https://domaine/.well-known/appspecific/com.tesla.3p.public-key.pem` ; sans cette
clé accessible, Tesla refuse l'activation (424).
Sans `client_id`, le pilote se gare et invite à les déposer depuis le tableau de bord.

## Déconnexion

Le propriétaire déconnecte le compte à tout moment, depuis le même endroit que
la connexion (action « Déconnexion », code de la maison requis). Moli efface
alors le jeton de rafraîchissement du coffre chiffré, et le pilote revient à
l'état d'attente : le statut du compte repasse à « à connecter » et une page de
connexion fraîche s'affiche. C'est une action normale, pas une erreur : la
reprise est une nouvelle connexion, sans attente supplémentaire.

## Configuration

```toml
[[driver]]
id = "tesla"
kind = "tesla"

[driver.options]
api_host = "fleet-api.prd.eu.vn.cloud.tesla.com" # l'API, défaut Europe ; Amérique du Nord / Asie : fleet-api.prd.na.vn.cloud.tesla.com, Chine : api.tesla.cn
auth_host = "auth.tesla.com"                     # la connexion et le point de jeton (défaut) ; Chine : auth.tesla.cn
redirect_uri = "https://example.com/moli-tesla"  # OBLIGATOIRE : l'URI de redirection enregistrée sur l'application
partner_domain = "example.com"                   # domaine public des origines autorisées, hébergeant la clé publique Tesla (défaut : l'hôte de redirect_uri)
poll_charging_s = 300                            # lecture complète pendant la recharge
poll_idle_s = 600                                # éveillée et au repos
poll_asleep_s = 3600                             # endormie
```

Les hôtes sont une **liste fermée** : tout `api_host` ou `auth_host` qui n'est pas
une adresse officielle de Tesla est refusé au chargement de la configuration —
un `moli.toml` copié ne peut pas rediriger le secret du client et le jeton de
rafraîchissement vers un tiers.

## Ce que Moli voit

Un appareil par véhicule du compte, identifié par son numéro (`tesla:<id>`) ; un
appareil « Compte Tesla » porte l'état de la connexion. Le point `status` du
compte prend ces valeurs : `sign_in` (à connecter), `app_required` (identifiants
de l'application à déposer au coffre), `connecting`, `connected`, `billing_limit`
(plafond de facturation Tesla atteint), `token_not_kept` (le jeton tournant n'a
pas pu être conservé : reconnecter le compte) et `error`.

| Point | Sens |
|---|---|
| `soc` | niveau de batterie (0–100 %) |
| `range` | autonomie estimée (km ; l'API renvoie toujours des miles, même voiture en km) |
| `charging` | en recharge (vrai) ou non |
| `charge_power` | puissance de charge (W) |
| `plugged_in` | prise de charge branchée |
| `doors_locked` | portes verrouillées |
| `sentry` | mode vigie actif |
| `awake` | la voiture répond (faux quand elle est endormie) |
| `inside_temp`, `outside_temp` | températures (°C ; les °F sont convertis) |

Tous les points sont en lecture seule : la voiture ne reçoit aucune commande de Moli
pour l'instant (voir Limites).

Unités : l'API Tesla renvoie toujours les valeurs d'autonomie en miles, même pour
une voiture réglée en kilomètres — Moli les convertit systématiquement en km.
Les températures suivent les réglages de la voiture (les °F sont convertis en °C).

## Limites

- Sans connexion Internet, le pilote attend : les points gardent leurs dernières
  valeurs, l'état du compte l'indique, et la reprise se fait seule au retour.
- Une voiture endormie répond sans donner ses dernières valeurs : les points gardent
  leur dernière lecture, et `awake` indique que la voiture dort.
- `charge_power` est lue dans `charger_power` (le « Charging Power » de la
  télémétrie) : c'est le seul nom supposé de l'implémentation. Si votre réponse de
  l'API ne le porte pas, le point reste vide — tout le reste est lu tel quel.
- La voiture ne reçoit aucune commande de Moli pour l'instant : les voitures récentes
  exigent des commandes signées par l'appli officielle (Vehicle Command Protocol) et
  refusent toute commande REST non signée — essayé pour de vrai le 16 décembre 2026
  sur une Model Y (verrouiller, arrêter la charge, démarrer la charge : les trois
  refusées par la voiture, avec le même message). Les commandes signées arriveront
  dans une version prochaine ; tant qu'elles n'existent pas, le pilote est en lecture
  seule et une écriture essuyée est refusée net.
- L'état est relu avec les périodes ci-dessus : en recharge, chaque cycle
  (5 min) sonde `/vehicles` puis lit la voiture en entier (`vehicle_data`) ; au
  repos, une lecture complète est demandée au plus une fois toutes les 30 min,
  entre deux seulement la sonde bon marché `/vehicles` (10 min) ; endormie,
  seule la sonde `/vehicles` (1 h) est interrogée. Pour une voiture, en
  périodes par défaut : ≈ 24 requêtes/jour endormie, ≈ 144 sondes + 48 lectures
  complètes/jour éveillée au repos, jusqu'à ≈ 576/jour en recharge continue.
  Les périodes par défaut (5 min / 10 min / 1 h) tiennent dans le crédit mensuel
  de 10 dollars de la Fleet API à usage personnel pour une voiture qui dort une
  partie de la journée ; les réduire rapproche les mises à jour mais augmente la
  consommation. **Une voiture qui ne dort jamais, en revanche** — le mode vigie
  la garde éveillée en continu — ne connaît que l'état « éveillée au repos » :
  ≈ 192 requêtes/jour (144 sondes + 48 lectures complètes), **ce qui dépasse le
  crédit mensuel**. La vigie permanente épuisera donc le crédit : le pilote se
  gare alors (`EXCEEDED_LIMIT`) et reprend seul au changement de cycle ; sinon,
  allonger les périodes pour cet usage. Ces
  chiffres sont l'arithmétique des périodes par défaut : la consommation réelle
  (endormissement effectif, requêtes/jour mesurées) sera vérifiée à la reprise
  des tests en décembre 2026. Si une
  voiture s'endort en cours de lecture (408), Moli la marque endormie sans rien
  changer à la session ni aux autres voitures. Si Tesla
  demande un temps d'attente (429, `Retry-After`), Moli l'attend, borné entre
  60 s et 6 h (pendant la pause il continue d'écouter les ordres du
  propriétaire, dont la déconnexion), avant de reprendre.
- **Vérifié sur du vrai matériel** (Model Y 2025) : connexion du compte depuis le
  tableau de bord, et lectures en direct depuis le 11 décembre 2026 — suivi
  batterie/autonomie/recharge/portes/vigie/températures, rafraîchi en continu. Les
  commandes, elles, ont été essayées le 16 décembre 2026 (verrouiller, démarrer et
  arrêter la charge) et refusées par la voiture (« Tesla Vehicle Command Protocol
  required ») : d'où le pilote en lecture seule, et les commandes signées pour une
  version prochaine.
- Le cas où le compte est désactivé par sa limite de facturation (403
  `EXCEEDED_LIMIT`) a été rencontré pour de vrai : le pilote se gare et reprend
  seul quand le compte est réactivé.
