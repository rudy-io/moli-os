# Onboarding : WLED

1. Demander l'adresse du contrôleur (appli WLED, ou la liste des appareils de la box). Une
   adresse fixe aide mais n'est pas exigée.
2. Aucun secret : l'API locale de WLED n'en a pas.
3. Déclarer `kind = "wled"` avec `host` (facultatif : `port`, `mac`, `poll_secs`,
   `transition_ms`) ; une instance par contrôleur ; `moli-os check-config`, redémarrer.
4. Vérifier : la lumière arrive avec le nom donné dans WLED (« WLED » et la fin de sa MAC si
   personne ne l'a renommée).
5. Tester, humain présent, hors chambre et hors heures calmes : éteindre puis rallumer, changer la
   luminosité et la couleur, remettre l'état initial.
