# Ecojoko

- Un appareil « Ecojoko » avec la consommation temps réel (`power`, W) et, quand la passerelle
  a une sonde, les températures et humidités intérieure/extérieure (lecture seule).
- L'API cloud d'Ecojoko n'a pas de clé durable : le pilote se connecte avec le compte
  (`username`, `password`, dans le coffre chiffré), par `POST /login` avec `{"l": …, "p": …}`,
  et garde les **cookies** de session en mémoire. Il se reconnecte une fois si la session tombe
  (401/403) ; un compte refusé l'arrête (ne jamais rejouer un mauvais mot de passe).
- Le User-Agent est de type navigateur : Ecojoko renvoie des données dégradées sinon.
- Le cloud ne sert des valeurs vivantes que quelques minutes après la lecture de `/gateways` ;
  le pilote relit cette liste sur un intervalle de maintien.
- Reste : HC/HP, kWh réseau journaliers, prix du kWh et contrat (lisibles via `powerstat` et
  `suppliers`) ne sont pas encore exposés.
