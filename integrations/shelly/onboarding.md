# Onboarding : Shelly (Gen2 et suivants)

1. Demander : l'adresse IP de chaque Shelly (application Shelly ou box ; une réservation DHCP
   est conseillée, mais Moli suit l'appareil par son adresse MAC si la box lui en donne une
   autre), et à quoi sert chaque sortie (chauffe-eau, volet, éclairage…).
2. Une instance par Shelly : `kind = "shelly"`, `host` (et `mac` si on la connaît).
   Nommer les sorties dans l'application Shelly, ou plus tard dans Moli (étiquettes).
3. Mot de passe (conseillé une fois l'installation finie) : le poser dans l'application
   Shelly, puis le ranger par un tube : `moli-os secrets set <instance> password`.
   **Shelly sur pile** (Flood Gen4…) : il dort, Moli l'écoute sur le broker MQTT de la maison.
   Dans sa page web (le réveiller d'un appui pour l'ouvrir) ou l'application : MQTT activé,
   serveur `<broker>:1883`, un compte du broker à lui (qui n'écrit que sous son préfixe),
   « RPC status notifications over MQTT » coché. L'instance Moli n'a pas de `host` mais
   `mqtt = { host = "<broker>", topic_prefix = "shellyfloodg4-<mac>", username = "<compte de Moli>", name = "Fuite pompe" }`,
   et le mot de passe du compte de Moli : `moli-os secrets set <instance> mqtt_password`.
   Ses appareils apparaissent à son premier réveil : un appui sur son bouton après le
   redémarrage de Moli.
4. `moli-os check-config`, redémarrer Moli.
5. Détecteur de fuite : un linge humide sur la sonde, `water_leak` passe à vrai dans la seconde
   puis revient à faux ; poser alors les alertes « fuite » et « muet » (disponibilité).
6. Tester, humain présent : lire la puissance d'une sortie et du compteur, puis couper et
   remettre une sortie **neutre** (jamais une charge dont on ne connaît pas l'effet : un
   chauffe-eau sur contacteur, une pompe). Une pince d'arrivée générale doit donner une
   puissance positive quand la maison soutire, négative quand elle injecte : sinon, la
   pince est à l'envers (la retourner, ou `reverse` dans l'application Shelly).
