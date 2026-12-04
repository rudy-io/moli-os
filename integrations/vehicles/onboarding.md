# Onboarding : voitures (Torque Pro)

1. Un jeton par véhicule, tiré au hasard (20 caractères ou plus), gardé dans le gestionnaire
   de secrets de la maison ; dans `moli.toml`, seulement son SHA-256 :

   ```toml
   [[driver]]
   id = "voitures"
   kind = "vehicles"

   [[driver.options.vehicle]]
   id = "voiture"                  # identifiant stable, jamais renommé
   name = "Voiture"
   token_sha256 = "<sha256 du jeton, en hexadécimal>"
   # mil_key = "k101"              # PID perso 0101 de Torque (voyant + nombre de codes)

   [[driver.options.vehicle.maintenance]]
   id = "vidange"
   name = "Vidange"
   every_km = 15000
   every_months = 12
   ```
2. Cloudflare : une application Access « bypass » limitée à `<hôte>/api/torque/*` et, si
   l'écran de la voiture est utilisé, `<hôte>/api/car/*`. Le jeton reste obligatoire, même
   sur le réseau local. Ne pas journaliser les URL complètes de ces routes dans le proxy.
   Sans accès distant, Torque peut envoyer son lot au retour sur le Wi-Fi de la maison.
3. Torque Pro → Paramètres → Journalisation et envoi : cocher « Upload to web server »,
   adresse `https://<hôte>/api/torque/<jeton>`, « Test settings » doit répondre sans erreur ;
   choisir les PID à journaliser (vitesse, régime, liquide de refroidissement, PID 01 31
   « distance depuis l'effacement des codes » pour le compteur, PID personnalisé `0101`
   avec l'équation `A` et `mil_key` pour le voyant),
   activer « Enable logging » et la journalisation GPS.
4. Donner le kilométrage une fois (point `odometer_set`), puis noter le dernier entretien
   (`maintenance_done`) : les échéances partent de là.
   Un entretien daté dans le passé garde son propre kilométrage sans remplacer le compteur
   actuel. Sans kilométrage sur cet entretien, son échéance en kilomètres reste inconnue.

Les relevés chiffrés doivent porter `time`, l'heure de mesure en millisecondes Unix fournie
par Torque. Un ancien relevé ou un doublon est ignoré ; une date de plus de cinq minutes
dans le futur est refusée. Métadonnées et codes défaut seuls peuvent omettre `time`.
GET et POST partagent 60 envois par dix secondes et par véhicule. Une file pleine répond
503 afin que Torque garde le lot et réessaie ; une requête mal formée est acquittée sans effet.

Pour l'écran de la voiture, déclarer seulement les lectures et actions souhaitées :

```toml
[[driver.options.vehicle.share]]
id = "office"
point = "z2m:office/temperature"

[[driver.options.vehicle.action]]
id = "light"
name = "Éclairer le bureau"
point = "z2m:office-light/state"
value = true
```

`GET /api/car/<jeton>/dashboard` rend `{car, car_meta, shared, actions, at}` : `car` associe directement
les clés des points du véhicule à leurs valeurs, `shared` utilise les identifiants ci-dessus,
`car_meta` associe chaque clé à `{ts, online}`. `ts` est la date de mesure en millisecondes Unix,
pas celle du polling ; les mesures Torque conservent leur champ `time`. Pour une décision
liée au stationnement, exiger une vitesse récente (20 secondes maximum), `online: true`
et aucune date future. `at` date la réponse seulement et ne prouve jamais la fraîcheur d'une mesure.
`actions` ne contient que `{id, name}`. Une action se demande par POST sur
`/api/car/<jeton>/action/<id>` ; 200 signifie exécutée, 202 signifie en attente d'un humain.
Le tableau de bord et les actions ont chacun un quota de 20 requêtes par dix secondes.
Le jeton ne donne aucun droit de validation. Remplacer son hash puis redémarrer pour le révoquer.
