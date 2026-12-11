# Telegram

- Un appareil « Telegram » avec un point `notify` (texte, écriture) : Moli envoie le texte aux
  `chats` configurés, par l'API des bots, en HTTPS, sans relais.
- Canal « Telegram » des automatismes = une commande sur ce point (journalisée, au nom de
  l'automatisme).
- Image jointe : avec l'`image` d'une caméra dans le nœud `notify`, le message part en photo
  (`sendPhoto`, 10 Mo au plus), le texte en légende ; plus long que 1 024 caractères (limite d'une
  légende), il suit la photo dans un message à part. Une photo refusée ne retient jamais le texte.
  Le message avec photo part à côté de la file du pilote (jusqu'à 30 s) : l'ordre est répondu dès
  qu'il est accepté, un échec est dit à la maison. Formulaire `moli_net::multipart` (séparateur
  tiré au hasard, type d'image d'une liste fixe).
- Le jeton n'est jamais dans `moli.toml` : un gestionnaire de secrets → fichier tmpfs monté en
  lecture seule (`token_file`, par défaut `/run/secrets/telegram.token`).
- Vérifié en vrai avec un bot et un destinataire.
- Reste : la réception (parler à Moli depuis Telegram) n'est pas faite.
