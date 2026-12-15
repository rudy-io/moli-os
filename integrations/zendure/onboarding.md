# Onboarding : Zendure SolarFlow

1. Activer l'API locale : dans l'application Zendure, ajouter **HEMS** puis quitter
   l'application (sous EN 18031 l'API HTTP est désactivée par défaut).
2. Trouver l'adresse du SolarFlow (application Zendure → infos de l'appareil, ou mDNS
   `_zendure._tcp`).
3. Déclarer l'instance : `[[driver]] id = "zendure"`, `kind = "zendure"`,
   `[driver.options] host = "192.168.x.y"`. Options facultatives `port` (80) et
   `poll_seconds` (10, de 5 à 3600).
4. Redémarrer Moli et vérifier les valeurs ; essayer un ordre prudent (par exemple
   `output_limit`) et confirmer sur l'appareil avant de s'appuyer sur le pilotage.
