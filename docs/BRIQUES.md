# Briques : ne payer que ce qu'on utilise

Moli OS doit tenir sur une très petite machine. Une brique dont la maison ne se sert pas ne doit
rien coûter : ni mémoire, ni processeur, ni place sur le disque. Il y a deux façons de la couper.

## 1. À l'exécution : la configuration

Ce qui n'est pas dans `moli.toml` ne démarre pas. Aucune tâche n'est lancée et rien n'est gardé en
mémoire.

| Brique | Comment la couper |
|---|---|
| Un pilote (`[[driver]]`) | ne pas le déclarer, ou `enabled = false` |
| Assistant (voix, récapitulatif, échanges) | `[assistant] enabled = false` (sans section, il reste là, en attente d'une clé) |
| Historique des valeurs | `[server] history_days = 0` |
| Énergie | pas de section `[energy]` |
| Cellier | pas de section `[pantry]` |
| Luminaires, scènes, rythme | pas de `[[fixture]]`, de `[[scene]]` ni de `[rhythm]` |
| Chauffage | pas de `[[heating]]` |
| Météo extérieure | pas de section `[outdoor]` |
| Calendriers | pas de pilote `calendar` |

Le cœur reste toujours là : le hub et son journal, les automatismes, l'API, le serveur MCP et le
tableau de bord.

## 2. À la compilation : les fonctionnalités Cargo

Chaque pilote qui ne sert qu'au binaire est une fonctionnalité Cargo du crate `moli-os`, au nom de
son type (`hue`, `z2m`, `linky-tic`, `sonos`…). Elles sont toutes présentes par défaut
(`toutes-les-briques`). Pour une petite carte, on ne garde que les siennes :

```sh
cargo build --release -p moli-os --no-default-features --features hue,z2m
```

Un pilote déclaré dans `moli.toml` mais absent du binaire est refusé au démarrage, avec son nom.
La vérification (`scripts/check.sh`) compile aussi la version sans aucune brique.

Le code d'un pilote compilé mais pas configuré ne coûte presque pas de mémoire : ses pages ne sont
jamais lues sur le disque. Ce qui se gagne à la compilation, c'est surtout la taille du binaire et
de l'image (mesures ci-dessous).

Ne sont pas encore séparables : `zigbee`, `tuya`, `airzone`, `profile` et `demo` (le binaire les
utilise aussi pour ses commandes), ainsi que `overkiz`, `host`, `calendar` et `helpers` (d'autres
briques s'en servent).

## Mesures

| Binaire release (Windows x86_64, non épuré, 11 déc. 2026) | Taille |
|---|---:|
| Toutes les briques (défaut) | 36,0 Mo |
| `--features hue,z2m` | 26,2 Mo |
| Aucune brique | 25,7 Mo |

Retirer les 47 pilotes enlève environ 10 Mo de binaire, soit 28 %. Le reste, c'est le cœur : hub, API, automatismes, historique, assistant, météo et tableau de bord embarqué. En mémoire, le gain est faible : un pilote non configuré ne démarre de toute façon pas.

Mémoire en fonctionnement : voir [PERFORMANCE.md](PERFORMANCE.md).
