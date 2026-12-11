# Ecojoko

- Un appareil « Ecojoko » avec la consommation temps réel (`power`, W) et, quand la passerelle
  a une sonde, les températures et humidités intérieure/extérieure (lecture seule).
- Il expose aussi, via `powerstat` et `suppliers` : la conso réseau du jour et de la semaine
  avec le partage heures creuses / heures pleines, le coût (€) du jour et de la semaine, la
  période tarifaire courante et un libellé du contrat.
- L'API cloud d'Ecojoko n'a pas de clé durable : le pilote se connecte avec le compte
  (`username`, `password`, dans le coffre chiffré), par `POST /login` avec `{"l": …, "p": …}`,
  et garde les **cookies** de session en mémoire. Un 401/403 sur la lecture temps réel ferme
  la session et le pilote se reconnecte ; si la lecture est encore refusée juste après la
  reconnexion, il se met en pause (pas de boucle login → refus). Les lectures facultatives
  (température, humidité, `powerstat`) ne ferment jamais la session : un refus y laisse la
  valeur absente. Un compte refusé à la connexion l'arrête (ne jamais rejouer un mauvais mot
  de passe) ; sur une panne réseau, les tentatives de reconnexion espacent leur délai.
- Le User-Agent est de type navigateur (avec l'URL du projet) : Ecojoko renvoie des données
  dégradées sans lui.
- Le cloud ne sert des valeurs vivantes que quelques minutes après la lecture de `/gateways` ;
  le pilote relit cette liste sur un intervalle de maintien.
