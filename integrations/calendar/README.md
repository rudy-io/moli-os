# Calendrier (jours fériés, calendriers .ics)

Le genre du jour et les calendriers de la maison, pour les automatismes qui ne tournent pas
pareil un jour calme : les annonces plus tard le matin, un autre programme de chauffage, un
réveil qui ne sonne pas… Et la page « Calendrier » du tableau de bord, faite pour un écran au
mur. **Rien ne sort de la maison** : un calendrier en ligne est seulement lu.

**« Jours »**, toujours là :

- `weekend` : samedi ou dimanche ;
- `holiday` et `holiday_name` : un jour férié français (« Noël », ou vide), calculé sur place :
  les dates fixes, le lundi de Pâques, l'Ascension et le lundi de Pentecôte ; avec
  `alsace_moselle = true`, le Vendredi saint et la Saint-Étienne en plus ;
- `workday` : ni week-end ni férié ;
- `quiet_day` : week-end, férié, ou un événement aujourd'hui dans un calendrier `quiet = true`.
  Tant qu'un calendrier `quiet` n'a jamais pu être lu, un jour ouvré est inconnu (`null`).

**Un appareil par calendrier** (`[[driver.options.calendar]]`), lu dans un fichier iCalendar
(`.ics`) du dossier `data` (`file`, par défaut `calendars/<id>.ics`) :

- **déposé à la main** : un export d'agenda, le calendrier scolaire d'une zone (l'Éducation
  nationale publie un `.ics` par zone)… Le fichier est relu dès qu'il change ; pour ajouter un
  événement à la main, on l'ajoute au fichier ;
- **en ligne** (`online = true`) : un agenda Google, iCloud, Outlook… par son adresse secrète au
  format iCal. Une personne de la maison la donne dans Système › Calendrier (depuis la maison,
  jamais par un accès distant) ; elle est rangée chiffrée avec les secrets (`url_<id>`), jamais
  dans la configuration ni renvoyée au tableau de bord. Le pilote la relit toutes les dix minutes
  (deux minutes après un échec) et remplace le fichier d'un coup ; `webcal://` vaut `https://`.
  Tant qu'elle manque, ou si l'agenda ne répond pas, le pilote le dit (sans jamais écrire
  l'adresse) et garde ce qu'il avait lu.

`color` (`#rrggbb`, facultatif) : la couleur du calendrier sur la page ; sans elle, une couleur
d'une palette, dans l'ordre.

Un événement écrit par l'appli SimpleCal sans heure (elle le met de 9 h à 10 h pile) prend
l'heure écrite dans son nom (« 19h30 théâtre », « dentiste 9h », « 14:30 ») pour une heure,
sinon il compte pour la journée.

`person` (facultatif) : à qui est le calendrier, quand une personne en a plusieurs (un perso, un
pro…) : `person = "Alex"` sur chacun, et la page n'en montre qu'une pastille et qu'une
colonne, dans une seule couleur.

- `on` : un événement aujourd'hui ; `event` : son nom (plusieurs : séparés par des virgules) ;
- `next`, `next_event`, `next_days` : le prochain événement qui commence après aujourd'hui (date
  `AAAA-MM-JJ`, nom, jours d'ici là).

Ce qui est lu : les `VEVENT` (`SUMMARY`, `DTSTART` en date ou en heure, avec `TZID` ou en UTC,
`DTEND` ou `DURATION`, `STATUS:CANCELLED` écarté), à la journée : un événement compte pour
chaque jour qu'il touche, la fin d'un événement à la journée étant exclue (comme le veut le
format). Un événement dont la fin égale le début compte pour ce jour-là. Répétition :
`RRULE:FREQ=YEARLY` (avec `INTERVAL`, `COUNT`, `UNTIL`), pour un anniversaire ; une autre règle
n'est pas suivie (l'événement compte une fois, le journal le dit).

Un fichier absent ou illisible est signalé par le pilote ; les événements déjà lus restent
valables tant que le fichier n'est pas relu avec succès.

**Dans le tableau de bord** :

- la carte « Calendrier » de Système montre les événements des calendriers et les jours fériés
  des douze mois à venir, groupés par mois (lecture seule ; route `GET /api/calendars`, réservée
  au foyer : un invité ne la lit pas), et pour chaque calendrier en ligne le bouton qui donne son
  adresse (`PUT /api/calendars/online`, une personne de la maison, depuis la maison) ;
- la page « Calendrier » (`#/calendrier`) montre un jour, une semaine (sept jours à partir
  d'aujourd'hui) ou un mois, une couleur par calendrier, avec l'heure et la météo ; un appui
  sur une pastille masque un calendrier sur cet écran. Elle lit `GET /api/agenda?from=AAAA-MM-JJ&days=n`
  (62 jours au plus, foyer). Ici les événements sont lus à l'heure, et les répétitions suivies :
  `RRULE` quotidienne, hebdomadaire, mensuelle ou annuelle (`INTERVAL`, `COUNT`, `UNTIL`,
  `BYDAY`, `BYMONTHDAY`, `BYMONTH`, `WKST`), `EXDATE`, et les occurrences déplacées ou annulées
  (`RECURRENCE-ID`). Une règle plus rare (`BYSETPOS`…) n'est pas suivie : l'événement compte une
  fois.

**Un écran qui s'ouvre sur le calendrier** : chaque écran choisit sa page d'accueil et le délai
au bout duquel il y revient quand personne n'y touche (réglages de l'écran, « Cet écran au
repos »). Pour un écran que personne ne règle à la main, l'adresse suffit :
`http://<maison>:8790/?accueil=calendrier&retour=5#/calendrier`.

**Le calendrier de la maison** (#375) : un calendrier déclaré avec `managed = true` (un seul)
est écrit par Moli. Une personne (code de la maison) y **ajoute** un événement à la journée
(nom, premier et dernier jour, et **jour calme** ou non) et en **retire** un, depuis la carte ; tant qu'il est vide, son
fichier peut manquer. Bornes : 80 caractères pour le nom, un an au plus, finir aujourd'hui ou
plus tard et commencer dans les douze mois, 200 événements. « Jour calme » est noté dans
l'événement (`X-MOLI-QUIET:TRUE`, ignoré des autres agendas) : ses jours comptent dans
`quiet_day` comme ceux d'un calendrier `quiet`, sans que tout le calendrier le soit (des congés
oui, une visite non). Chaque changement est journalisé
(réglage `calendar.<instance>.<id>`).
Ses événements apparaissent aussi sur la page « Calendrier », comme ceux des autres calendriers
déclarés. Il porte les jours qui changent la vie de la maison (congés, invités, jours calmes) ;
un rendez-vous ou un anniversaire va plutôt dans la page Famille (`famille.json`), qui ne compte
pas pour `quiet_day`. La carte le rappelle en une phrase.

```toml
[[driver.options.calendar]]
id = "maison"
name = "Maison"
file = "calendars/maison.ics"
quiet = false     # le calendrier entier ne fait pas de jours calmes ; chaque événement le peut
managed = true
```

**Remplacer un calendrier par un fichier** : depuis la carte, une personne envoie un `.ics`
(4 Mo au plus) pour un calendrier déclaré, autre que celui de la maison (le calendrier scolaire
de la nouvelle année). Le fichier est lu avant tout : pas un calendrier ou aucun événement lu,
il est refusé et l'ancien reste. Écrit à côté puis renommé ; à la maison seulement (pas depuis
l'accès à distance) ; journalisé. Un nouveau calendrier se déclare toujours dans `moli.toml`.

Fixture : un extrait du calendrier scolaire de la zone A tel que publié (données publiques ; les `UID` en `@example.com`).
