# Onboarding : WiZ

1. Demander : les appareils sont-ils sur le même réseau que Moli (la diffusion suffit) ou ailleurs
   (donner leurs adresses dans `hosts`) ? Une adresse fixe aide mais n'est pas exigée.
2. Dans l'appli WiZ, réglages de sécurité de la maison : permettre toutes les commandes locales.
   Aucun secret.
3. Déclarer `kind = "wiz"` (options facultatives : `hosts`, `discovery`, `poll_secs`) ;
   `moli-os check-config`, redémarrer.
4. Vérifier : chaque appareil arrive sous le nom « WiZ » et la fin de sa MAC (WiZ ne donne pas sur
   le réseau local le nom choisi dans son appli) ; le renommer dans Moli.
5. Tester, humain présent, hors chambre et hors heures calmes : éteindre puis rallumer une lumière,
   changer sa luminosité et sa couleur, remettre l'état initial.
