# Agent Moli pour une petite machine Linux

Pour un Raspberry Pi derrière un écran mural, ou toute petite machine Linux de la maison. Un
script `sh` qui n'a besoin que de `curl` et des fichiers de `/proc` : rien à installer.

- **relevés toutes les 5 s** vers Moli (`POST /api/machines/<id>/report`, jeton porteur) :
  processeur (charge, vitesse, température), mémoire, disque, réseau, les programmes les plus
  gourmands ; sur un Raspberry Pi, **l'alimentation** (`vcgencmd get_throttled` : sous-tension
  en ce moment ou depuis le démarrage, ralentissement). La page Infra montre tout ça dans la
  carte de la machine ;
- **ordres reçus en réponse** (rien n'écoute sur la machine) : `restart` seulement. Un écran
  mural ne s'éteint pas d'ici, car rien ne le rallumerait. Un ordre n'est jamais exécuté deux
  fois, même après le redémarrage (`/var/lib/moli-agent/done`).

## Installer (ou mettre à jour)

Depuis la racine du dépôt, sur la machine :

```sh
sh agent/linux/install.sh http://<serveur-moli>:8790 <id-de-la-machine>
```

La première fois, le jeton est fabriqué sur la machine (`/etc/moli-agent.token`, lisible par
root seulement), jamais affiché ; le script n'affiche que son SHA-256. On le met dans
`moli.toml` :

```toml
[[driver.options.machines]]
id = "<id-de-la-machine>"
name = "Écran mural"
host = "<adresse>"
port = 22
agent_sha256 = "<le SHA-256 affiché>"
```

Relancer le script met à jour l'agent et garde le jeton. Journal : `journalctl -u moli-agent`.
Le service est limité à 5 % d'un cœur pour ne jamais gêner l'écran.
