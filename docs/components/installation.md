# Installer Moli chez soi

Moli tourne dans un conteneur Docker, sur n'importe quelle machine Linux allumée en permanence (mini-PC,
NAS, serveur). Home Assistant n'est pas nécessaire. Pour l'instant l'image se construit sur place (x86-64 ;
ARM à venir).

## 1. Démarrer

```sh
git clone https://github.com/rudy-io/moli-os && cd moli-os
mkdir -p data && sudo chown 1000:1000 data    # le conteneur tourne en 1000:1000
docker compose up -d --build
docker compose logs moli-os                   # chercher « code d'installation »
```

Au premier démarrage, Moli part de rien :

- il écrit une configuration de départ, `data/moli.toml`, sans aucun appareil ;
- il crée sa **clé maître**, `data/master.key`, qui chiffre le coffre des secrets (`data/secrets.enc`) ;
- il écrit dans ses journaux un **code d'installation** (`ABCD-EFGH`), valable une heure, nouveau à
  chaque démarrage tant que la maison n'a pas de code. Terminer l'installation sans attendre : un outil
  qui affiche les journaux (Portainer, Dozzle…) les montre à d'autres.

## 2. Choisir le code de la maison

Ouvrir `http://<adresse de la machine>:8790` depuis un téléphone ou un ordinateur du réseau. L'écran
« Bienvenue » demande le code d'installation, puis le code de la maison (6 à 8 chiffres, deux fois ; 4
suffisent quand un propriétaire est reconnu par Cloudflare Access). C'est
tout : la session est ouverte, le code d'installation ne sert plus à rien.

Pourquoi ce détour : seul quelqu'un qui accède à la machine lit ses journaux. Le code de la maison sert
ensuite à valider ce qui engage la maison (un automatisme écrit par un agent, une commande dans une pièce
protégée, aux heures calmes).

## 3. Mettre la clé maître à l'abri

`data/master.key` est indispensable pour relire le coffre. Les sauvegardes (`moli-os backup`) ne la
contiennent **jamais** : en garder une copie ailleurs (gestionnaire de mots de passe, clé USB rangée).
Pour aller plus loin, la fournir par l'environnement plutôt que sur le disque (`MOLI_MASTER_KEY_FILE`
vers un fichier en mémoire, depuis un gestionnaire de secrets) : voir [exploitation.md](exploitation.md).

## 4. Ajouter ses appareils

Pour une passerelle **Airzone compatible avec l’API locale**, ouvrir **Système → Ajouter une passerelle** : lancer la recherche, choisir la passerelle, puis confirmer son ajout en lecture seule. La saisie manuelle reste disponible si le réseau masque la passerelle. Moli conserve l’installation et démarre le pilote immédiatement. Aucun fichier à modifier ni redémarrage à effectuer ; le code Moli est requis. HTTPS demande une empreinte de certificat déjà vérifiée. L’appairage physique des thermostats reste du ressort du système Airzone.

Pour les autres intégrations, une à la fois dans `data/moli.toml` : un bloc `[[driver]]` par pont ou appareil, puis
`docker compose restart moli-os`.

- Ce qui existe : `integrations/` (un dossier par intégration, avec son `onboarding.md`) et
  [pilotes.md](pilotes.md). L'exemple commenté complet : `moli.example.toml`.
- Les secrets (mot de passe, jeton) ne vont jamais dans `moli.toml` : ils passent par un tube, jamais au
  clavier ni à l'écran :
  `read -rs V; printf %s "$V" | docker compose exec -T moli-os /moli-os secrets set <instance> <nom>`.
- Avec un agent (Claude Code, Codex…) : ouvrir ce dépôt avec lui, il lit `AGENTS.md`.
- Depuis Home Assistant : les outils de `tools/home-assistant/` reprennent les pièces, les automatismes
  (en brouillons à valider), l'historique d'énergie et les clés Tuya.

## 5. Y accéder hors de chez soi (facultatif)

Ne jamais ouvrir le port 8790 sur Internet. Les règles sont dans
[SECURITY-MODEL.md](../SECURITY-MODEL.md). Trois façons sûres :

- **Un VPN** (WireGuard, Tailscale…) : en **routeur de sous-réseau**, le téléphone joint Moli à son
  adresse sur le réseau de la maison. Mieux : déclarer le sous-réseau du VPN dans `[server.remote] vpn`
  ; ses appareils sont alors le foyer **venu de l'extérieur**, et ce qui reste à la maison (agents,
  machines, installation, clés, code) leur est refusé. Une adresse Tailscale directe (`100.x`) non
  déclarée est traitée comme l'extérieur. **Le routeur de sous-réseau ne doit pas traduire les adresses**
  (Tailscale : `--snat-subnet-routes=false` ; WireGuard : sans masquerade) : sinon Moli voit l'adresse
  du routeur sur le réseau de la maison et la déclaration `vpn` n'a aucun effet.
- **Cloudflare Tunnel + Access** : Moli vérifie lui-même l'identité signée par Access ; section
  `[server.access]` de `moli.toml` (`team`, `aud`, et `owners` pour les e-mails qui peuvent choisir le code
  sans connaître l'actuel). Voir [api.md](api.md).

- **Un proxy inverse déclaré** (Nginx, Caddy, Traefik…, sur cette machine ou une autre du réseau) :
  son adresse dans `[server.remote] proxies`, le nom public dans `allowed_hosts`. Ce qu'il relaie est un
  inconnu jusqu'à la connexion par mot de passe, reconnu par l'adresse que le proxy ajoute en dernier à
  `X-Forwarded-For` ; ce qui reste à la maison est refusé. **Tout ce qui arrive de l'adresse d'un proxy
  déclaré vient de l'extérieur, quels que soient ses en-têtes** (`CF-Ray`, `Forwarded`, `X-Real-IP`
  n'y changent rien) ; on n'ouvre donc pas le tableau de bord depuis la machine du proxy. **Le proxy doit
  ajouter `X-Forwarded-For`**, sinon ses clients n'ont plus qu'une clé commune (`proxy:<adresse>`) et un
  seul peut verrouiller les autres, et un client qui envoie lui-même cet en-tête choisit sa clé (préfixée `via-proxy:`, jamais celle d'un appareil du réseau) : Nginx
  `proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;` (**un bloc `location` qui définit son propre `proxy_set_header`, comme la recette SSE `proxy_set_header Connection '';` de `/api/events`, n'hérite plus de ceux du `server` : y répéter la ligne, sinon avec un proxy local Internet devient la ligne de commande sur ces routes**), Caddy `reverse_proxy` l'ajoute seul,
  Traefik aussi (sans `forwardedHeaders.insecure`). **Proxy sur cette machine (`127.0.0.1`) : sans ce
  réglage, une requête sans aucun en-tête de relais passe pour la ligne de commande** (le foyer).
  `cloudflared` (`[server.access]`) et un proxy déclaré ne peuvent pas être tous deux sur `127.0.0.1` :
  refusé au démarrage, mettre le proxy sur une autre adresse. Un sous-réseau `vpn` s'écrit avec son
  adresse de réseau (`10.6.0.0/24`, pas `10.6.0.7/24`). Une adresse `listen` publique est signalée au
  démarrage et par `moli-os check-config`, pas refusée. Bloquer les abus devant Moli (CrowdSec,
  fail2ban).

- **À venir : Pangolin** (accès par un VPS qu'on possède, sans passer par un tiers) ; voir la piste
  dans [SECURITY-MODEL.md](../SECURITY-MODEL.md). Pas encore disponible.

Un proxy non déclaré ne fait passer personne pour la maison : toute requête qui dit avoir été relayée
(`X-Forwarded-For`, `Forwarded`, `X-Real-IP`) d'une adresse non déclarée est traitée comme venue de
l'extérieur ; seules la page de connexion et la connexion par mot de passe y répondent.

## Changer ou retrouver le code

- **Changer** : page Système → « Code du tableau de bord » (le code actuel, puis le nouveau deux fois).
- **Oublié** : arrêter Moli, effacer le code et ses sessions, redémarrer ; un nouveau code d'installation
  apparaît dans les journaux.

  ```sh
  docker compose stop moli-os
  docker compose run --rm moli-os secrets forget core ui_pin
  docker compose run --rm moli-os secrets forget core ui_sessions
  docker compose start moli-os && docker compose logs moli-os
  ```
