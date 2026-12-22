# Onboarding : Valetudo

1. Dans Valetudo (Connectivité › MQTT) : activer MQTT, noter le broker, le « Topic prefix »
   (`valetudo` par défaut) et l'identifiant du robot. Pour avoir `clean_time` et `clean_area`,
   cocher l'exposition des statistiques courantes.
2. Un compte du broker pour Moli, avec lecture et écriture sur `<prefix>/#`. Le mot de passe va
   dans le coffre, par un tube :
   `printf %s "$V" | moli-os secrets set <instance> password`.
3. Déclarer `kind = "valetudo"` avec `host` (facultatif : `port`, `topic_prefix`, `username`,
   `password_env`, `client_id`) ; `moli-os check-config`, redémarrer.
4. Vérifier : le robot arrive avec le nom donné dans Valetudo, sa batterie et son état ; sa carte
   s'affiche sur l'Accueil.
5. Tester, humain présent, hors heures calmes : faire sonner, démarrer, pause, reprendre, retour à
   la base.
