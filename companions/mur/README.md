# Moli au mur

[English](README.en.md)

Un écran tactile au mur qui montre Moli seul, en plein écran : un Raspberry Pi branché
derrière un moniteur tactile. Le Pi ne fait qu'afficher : tout tourne sur le serveur Moli,
comme pour un téléphone. Pour une tablette Android, l'appli Moli a déjà son mode tablette
murale (Système › Tablette).

Ce que fait l'installation :

- connexion automatique sur la console, puis une session graphique minimale (labwc) qui
  ouvre le navigateur en plein écran sur Moli, et le rouvre s'il se ferme ;
- tactile prêt (glisser, défiler, plusieurs doigts) ; le zoom du navigateur et le retour
  arrière d'un glissé sont coupés, la page garde ses propres gestes ;
- luminosité réglée par le câble HDMI (DDC/CI), qui suit la lumière de la pièce si un
  capteur de luminosité est connu de Moli, sinon l'heure : l'écran baisse dans le noir
  mais ne s'éteint jamais (un écran éteint ne se rallume pas toujours au toucher) ;
- veille quand personne n'est dans la pièce, si un détecteur de présence est connu de Moli
  (`PRESENCE_SENSOR`, `SLEEP_AFTER` minutes) : la page devient noire et le rétroéclairage
  descend à 0, puis tout revient à la première présence ou au premier toucher. L'image
  n'est pas coupée : sans signal, l'écran se reconnecte et se rallume tout seul ;
- Wi-Fi sans mise en veille, pour que l'écran réponde tout de suite.

La page d'accueil de l'écran peut changer avec l'heure, dans l'adresse :
`?accueil=calendrier,10h:energie,17h:calendrier&retour=5` (le calendrier le matin et le
soir, l'énergie dans la journée ; retour à cette page après 5 minutes sans toucher, et au
réveil).

## Matériel

- Raspberry Pi 4 (2 Go ou plus) ou Pi 5. Un Pi 3 est trop juste pour un navigateur moderne.
- Un moniteur tactile HDMI dont le tactile passe par un câble USB (c'est le cas de presque
  tous : le Pi le voit comme une souris à plusieurs doigts). Pour essayer, n'importe quel
  écran HDMI et une souris USB font l'affaire.
- Câbles : micro-HDMI vers HDMI (Pi 4 et 5), USB-A vers le port tactile de l'écran.
- **L'alimentation officielle du Pi** (5,1 V 3 A pour un Pi 4). Un chargeur de téléphone ne
  suffit pas : le Pi manque de tension dès que le navigateur travaille, ralentit, et peut
  redémarrer en pleine installation (`vcgencmd get_throttled` différent de `0x0`).

## Installer

1. **Carte microSD**, avec Raspberry Pi Imager : *Raspberry Pi OS Lite (64-bit)*. Dans la
   personnalisation : un nom (par exemple `moli-mur`), un utilisateur, le Wi-Fi de la
   maison, SSH par clé publique.
2. **Premier démarrage**, puis depuis un ordinateur de la maison :

   ```sh
   scp -r companions/mur <utilisateur>@moli-mur.local:~/mur
   ssh <utilisateur>@moli-mur.local 'sh ~/mur/install.sh http://<serveur-moli>:8790 && sudo reboot'
   ```

3. Au redémarrage, Moli s'ouvre en plein écran. Une session SSH reste une console normale.

Si le Pi ne rejoint pas le Wi-Fi au premier démarrage, le brancher un moment en Ethernet et
créer la connexion avec `sudo nmcli device wifi connect <réseau> --ask`. Sur Raspberry Pi OS
Trixie, un fichier `network-config` écrit à la main sur la carte est lu mais pas appliqué.

Relancer `install.sh` met l'installation à jour ; l'adresse donnée remplace l'ancienne.

## Réglages

`/etc/moli-mur.conf` (`sudo nano /etc/moli-mur.conf`), pris en compte au prochain démarrage :
adresse de Moli, sens de l'écran (`ROTATION` : `normal`, `90`, `180`, `270`), luminosité de
jour et de nuit et leurs heures, capteur de luminosité de la pièce (`LIGHT_SENSOR`, un
point de Moli comme `z2m:0x…/illuminance`, lu par l'adresse de Moli). La luminosité est
relue chaque minute
(`moli-mur-light.timer`) ; `journalctl -u moli-mur-light` dit si l'écran répond en DDC/CI.

## Vérifié, et ce qui ne l'est pas encore

- Vérifié sur un Raspberry Pi 4 (4 Go, Raspberry Pi OS Lite Trixie 64 bits) : installation
  et relance, démarrage automatique, Moli en plein écran en 1080p (capture de l'écran avec
  `grim`), navigateur relancé après fermeture, pas de proposition de traduction, minuteur de
  luminosité actif. Aussi dans un Debian 13 neuf (passage jour/nuit de la luminosité, avec
  `ddcutil` simulé) ; shellcheck.
- Pas encore vérifié : le tactile, la rotation, le DDC/CI par le HDMI du Pi, le curseur (il
  peut rester visible tant qu'aucune souris ne bouge).

## Ce qui vient

L'écran est la base. La suite se fait dans le tableau de bord, donc aussi pour les
tablettes Android :

1. **Une page « Mur »** pensée pour être vue de loin : le jour, la semaine et le mois de la
   famille, une couleur par personne, la météo, les courses, et un tap pour le reste de Moli.
2. **Agendas en ligne** : en plus des fichiers `.ics` déposés à la main, l'adresse iCal
   secrète d'un agenda (Google, Apple, Outlook), relue toutes les quelques minutes, sans
   compte ni OAuth. Ajouter un événement depuis le mur viendra après (il faut écrire chez
   le fournisseur).
3. **Le tableau à dessins** de la famille : on dessine au doigt, le dessin reste au mur.
4. **Économiseur d'écran** après un moment sans toucher : photos de la maison et le journal
   du jour (météo, agenda, ce qui s'est passé).
5. **Un habillage « Parchemin » du plan 2D** : la maison dessinée à l'encre sur un vieux
   papier, des bougies à la place des ampoules (elles s'éteignent d'un souffle), des pas qui
   apparaissent là où un détecteur de mouvement voit quelqu'un, puis s'effacent.
6. **Réveil par la pièce** : l'écran remonte sa luminosité quand le détecteur de mouvement
   de la pièce voit quelqu'un.
7. **La voix** au mur (micro et haut-parleur sur le Pi, l'assistant reste sur le serveur),
   plus tard.

## Photos de famille (tableau de bord)

`moli-mur-photos` garde sur le Raspberry une copie des photos d'un service photos Moli (celui
d'une télé) et la sert à la page sur `127.0.0.1:8797` ; le tableau de bord (`#/tableau`) les
affiche comme la veille de la télé. L'écran a sa propre clé (créée sur place, elle n'en sort
pas) : `sudo moli-mur-photos --cle` donne sa partie publique, à ajouter aux clés du service.
Le certificat du service est épinglé au premier contact (`--certificat` pour le refaire).
Réglages : `PHOTOS_URL`, `PHOTOS_PORT`. Chromium est autorisé à lire la machine locale depuis
la page de Moli (règle `LocalNetworkAccessAllowedForUrls`).
