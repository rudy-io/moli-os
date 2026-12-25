# Matter server

- Réutilisé : le protocole WebSocket du Matter server (`start_listening`, puis
  `attribute_updated` / `node_updated` / `node_removed`) ; les points viennent d'une table
  cluster/attribut (`crates/moli-matter-server/src/map.rs`), sans code par marque.
- `fixtures/nodes.json` : 9 nœuds réels (lampes Wi-Fi), réduits aux attributs modélisés,
  rejoués par les tests de `map.rs`.
- Cluster 69 : contact (0x0015) ou fuite d'eau (0x0043) selon le `Descriptor` de l'endpoint, sinon ignoré.
  Endpoints pontés (cluster 57) ignorés.
- Le WebSocket du serveur n'a ni mot de passe ni TLS : même machine ou tunnel.
- Identité : un appareil par endpoint, `<nœud>` pour l'endpoint 1, `<nœud>-<endpoint>` pour les autres. Le nom vient de `NodeLabel` (sinon produit + numéro).
- Reste : les plages de température de couleur annoncées par certaines lampes
  sont fausses : bornées par profil de modèle (`models`).
