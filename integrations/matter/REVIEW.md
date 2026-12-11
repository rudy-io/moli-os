# Remise aux mainteneurs — stabilisation Matter, 15 novembre 2026

La contribution principale (#144) est fusionnée dans `main` depuis le commit
`dce85bb33029172417ca88ee54ceb2ef5ddef230`. Cette révision de stabilisation
prépare les corrections et la transmission décrites ci-dessous ; elle ne prétend
pas remplacer la décision des mainteneurs ni apporter de validation matérielle
supplémentaire.

La pile corrigée est livrée dans `vendor/matter-rust` avec sa licence Apache-2.0.
Les dépendances Matter utilisent des chemins internes : aucun fork personnel,
checkout voisin ou source Git n'est nécessaire au build. Les dépendances ordinaires
crates.io restent verrouillées. [Provenance et adaptations locales](../../vendor/matter-rust/MOLI-PROVENANCE.md).

## Suite à la revue des mainteneurs

Le coffre de la [PR #148](https://github.com/rudy-io/moli-os/pull/148) est désormais
fusionné dans `main` : verrou de transaction borné à trois secondes et échec explicite
si le système de fichiers ne fournit pas les verrous. Ce diff s’appuie dessus sans le
redéfinir. La redécouverte conserve les endpoints survivants
et leurs lectures compatibles ; seuls les endpoints disparus sont supprimés.
Deux points de la liste non bloquante sont traités au passage : une luminosité
à 0 % part en ordre Off au lieu de laisser la lampe à son niveau minimal, et un
nœud sans endpoint pris en charge voit ses relances reculer jusqu'à 160 s au
lieu d'être relu toutes les 10 s.
La documentation BLE/matériel a été harmonisée. Le blocage Hue ultérieur est
maintenant localisé et corrigé : requête d’abonnement trop grande, puis pare-feu
hôte bloquant les rapports vers le port éphémère. Les filtres wildcard compactent
la requête (212 → 28) et `udp_port` permet une règle hôte ciblée. Le pilote ne
modifie jamais le pare-feu. Le contrôle réel OnOff/restauration et les 190 secondes
au repos sans coupure sont documentés dans HARDWARE.md. SuppressResponse est aussi
respecté dans la pile, avec une régression de transport. Les très grands ponts
hétérogènes restent bornés par le transport et les tampons, sans promesse universelle.

Les mesures de cette révision sont indiquées dans
[RESULTS.md](../../tools/matter-e2e/RESULTS.md) et
[PERFORMANCE.md](../../docs/PERFORMANCE.md). Les valeurs des paragraphes historiques
ci-dessous restent rattachées à leurs anciens commits.

## Parcours de revue

1. [Coffre durable](../../crates/moli-runtime/src/secrets.rs) et [adaptateur](../../crates/moli-matter/src/store.rs) : fsync/rename, verrou de transaction partagé, lease exclusive et relecture au changement de propriétaire.
2. [Pilote](../../crates/moli-matter/src/lib.rs) et [familles](../../crates/moli-matter/src/features.rs) : découverte bornée, capacités annoncées, Reachable, politiques dynamiques, commandes annulables et acquittements stricts.
3. [Appairage](../../crates/moli-matter/src/live.rs) : depuis l'interface, code en mémoire jusqu'au pilote qui tourne, sans redémarrage ; attestation explicite. Un appareil [Thread](thread.md) neuf passe par le Bluetooth de l'écran, relayé ([BTP](../../crates/moli-matter/src/btp.rs)) : le serveur ne compile aucune pile Bluetooth. L'ancien code du coffre ([pairing.rs](../../crates/moli-matter/src/pairing.rs)) reste, consommé avant réseau.
4. [Contrôleur livré](../../vendor/matter-rust/crates/matter-controller/src/node.rs) : échéances absolues pour invoke, invoke temporisé et write ; abandon des envois et retransmissions après annulation. Les parseurs stricts vérifient les chemins et refusent les doublons ambigus.
5. [Dashboard thermostat](../../web/src/maison/ui/ClimateCard.svelte) : cibles chauffage/refroidissement distinctes ; une commande différée garde sa clé même si le mode change.
6. [Images](../../docs/components/exploitation.md) : image standard avec symboles par défaut. L’option de strip et l’étage `diagnostics` viennent de `main` (#202), pas de ce diff.

La compatibilité est indépendante de la marque et décrite **par fonctions**, pas
comme une garantie de toutes les fonctions de tous les appareils certifiés :
[matrice complète](COMPATIBILITY.md). Elle couvre OnOff, variation, couleur,
stores de levage, thermostat, contrôle de serrure autorisé et les capteurs indiqués.
Les fonctions optionnelles absentes ou les politiques inconnues ne donnent pas de droits d'écriture.

## Validation logicielle de cette révision

- `sh scripts/check.sh` passe sur les corrections : formatage, Clippy strict,
  tests workspace et bibliothèques Matter vendoriées, catalogue, garde anti-fuite
  et scan des secrets. Il reste six avertissements de profils préexistants et un
  avertissement de compatibilité du nom d'une lint avec le toolchain installé.
- `cargo test -p moli-matter` : **33 tests passent**. `cargo test --workspace
  --locked -q` et `sh scripts/check.sh` comprennent la régression A1, les
  commandes On/Off/brightness et la classification d'issue incertaine.
- Tests unitaires vendoriés ciblés (`--lib`) : **421 controller**, **83
  interaction** et **310 commissioning** passent ; un test Matter préexistant
  est ignoré.
- Clippy ciblé sur `moli-matter`, `moli-runtime` et `moli-api` passe avec
  `-D warnings -A unknown-lints`.
- Les E2E Matter.js en namespace réseau isolé passent sur les binaires logiciels :
  commissioning, découverte, On/Off, abonnements, redémarrage, états corrompus
  et clé erronée ; la suite étendue couvre variation/couleur, stores,
  thermostat, politiques de serrure et refus sans transmission. Ce ne sont pas
  des essais radio ni matériels.
- Audit de dépendances précédemment exécuté sans nouvel avis ; avertissement
  connu `rustls-pemfile` non maintenu. Aucun changement de dépendances dans cette
  révision. Reproductibilité et limites sont décrites dans
  [RESULTS.md](../../tools/matter-e2e/RESULTS.md).

Les mesures d'images de production sont rapportées par révision dans
[RESULTS.md](../../tools/matter-e2e/RESULTS.md) et
[PERFORMANCE.md](../../docs/PERFORMANCE.md) ; ne pas réutiliser les chiffres des
jalons historiques comme résultats de cette stabilisation.

## Taille et arbitrages

Image standard mesurée : **30 289 328 octets**, au-dessus du budget de 25 Mo. Le
retrait optionnel des symboles et l’étage `diagnostics` sont dans `main` (#202) ; ils
ne font pas partie de ce diff. [Mesures et limites](../../docs/PERFORMANCE.md).
Le minimum Rust 1.89 est nécessaire aux verrous de fichiers et validé ; les deux
adaptations de syntaxe de l'application préservent le contrôle de pièce avant envoi.

## Périmètre matériel

L'essai physique historique porte sur un pont Hue v2 et OnOff, avec observation
indépendante et restauration : [rapport](HARDWARE.md). Les nouvelles familles sont
validées sur des serveurs virtuels indépendants ; cela ne remplace pas une validation
sur chaque produit. Le matériel pour Thread/BLE, autres familles physiques, batteries
et coupures électriques n'est pas disponible chez le contributeur. Ces essais restent
à réaliser dans un environnement équipé avant une promesse de support stable.
Aucun nouveau code, appairage ou essai physique n'est attendu de l'utilisateur.
Aucune comparaison HA, charge multi-appareils ou certification cgroup/p95 n'est revendiquée.
Les rapports ne contiennent aucune donnée de sa maison.
La procédure, les précautions par famille et le modèle de rapport communautaire
sont dans [COMMUNITY-TESTS.md](COMMUNITY-TESTS.md).
