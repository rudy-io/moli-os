# Onboarding : Philips Hue par Bluetooth

1. Demander : les ampoules sont-elles reliées à un Hue Bridge ? Si oui, prendre `hue`. Sinon, la
   machine de Moli est-elle sous Linux, avec un Bluetooth, à portée des ampoules ?
2. Appairer chaque ampoule, une fois, sur cette machine : la rendre visible depuis l'appli Hue, puis
   `bluetoothctl` : `scan on`, `pair <adresse>`, `trust <adresse>`. (Étape non testée par nous :
   l'ampoule d'essai était déjà appairée.) `bluetoothctl devices Paired` doit la montrer.
3. En conteneur, donner à Moli le D-Bus du système : ajouter
   `/run/dbus/system_bus_socket:/var/run/dbus/system_bus_socket` aux `volumes` (le chemin dans le
   conteneur est bien `/var/run`). L'utilisateur de Moli
   (1000 dans l'image) doit exister sur la machine, sinon D-Bus refuse la connexion. Prévenir :
   cette prise donne accès aux autres services du D-Bus que la machine permet à cet utilisateur.
4. Déclarer `kind = "hue-bt"` (aucune option) ; `moli-os check-config`, redémarrer.
5. Vérifier : chaque ampoule arrive sous le nom que BlueZ lui connaît.
6. Tester, humain présent, hors chambre et hors heures calmes : éteindre puis rallumer, changer la
   luminosité et la couleur, remettre l'état initial.
