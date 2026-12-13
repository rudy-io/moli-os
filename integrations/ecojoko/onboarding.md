# Onboarding : Ecojoko

1. La personne a un compte Ecojoko (l'application mobile), avec son assistant Ecojoko déjà
   installé et relié à son compteur Linky.
2. Ranger le compte dans le coffre, par un tube, jamais au clavier :
   `printf %s "<email>" | moli-os secrets set <instance> username`
   `printf %s "<mot de passe>" | moli-os secrets set <instance> password`
3. Déclarer l'instance : `[[driver]] id = "ecojoko"`, `kind = "ecojoko"`. Option facultative
   `[driver.options] poll_seconds = 30` (de 5 à 3600).
4. Redémarrer Moli (le pilote lit ses secrets au démarrage) et vérifier la consommation temps
   réel sur la page Électricité ou par l'API.
