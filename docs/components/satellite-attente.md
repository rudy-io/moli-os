# Paroles d’attente sur le lecteur du satellite

Sans enceinte externe configurée, une phrase `Meanwhile` courte (160 caractères au plus)
est proposée au lecteur `media_player` du satellite après deux secondes de traitement
à compter de la transcription. Une réponse prête avant ce seuil annule la phrase.
Une seule phrase est autorisée par tour ; elle ne rejoint pas l’historique de conversation.

Cette phrase passe par `MediaPlayerCommandRequest` en annonce, avec une URL FLAC de
`announcement_for`, qui associe aussi l'enveloppe visuelle à la sortie. Elle n’émet ni `TTS_END`, ni `RUN_END` : le tour reste ouvert et le
microphone reste arrêté pendant la recherche. Le chemin d’une enceinte externe est conservé.

Une réponse finale arrivée pendant l’annonce attend son état `ANNOUNCING` puis un état
valide de sortie. Un état idle antérieur au démarrage ne suffit pas. L’attente est bornée :
3 secondes pour constater le démarrage, 8 secondes de lecture, et au plus 3 secondes
supplémentaires une fois la réponse finale prête. Une expiration envoie `STOP` avec
`announcement=true`, puis livre la réponse finale. Cet arrêt vide la file des annonces
sans arrêter la musique ordinaire sur les lecteurs à deux pipelines.

Un arrêt utilisateur, une nouvelle demande ou une erreur annule le texte en attente,
arrête l’annonce déjà envoyée et oublie la réponse retenue. Les résultats d’une ancienne
génération sont ignorés. Aucune échéance de l’attente ne reste active après la réponse.

Les tests chiffrés de `moli-esphome` vérifient ces transitions sans appareil, réseau de
maison ou fournisseur TTS. Ils ne remplacent pas une écoute sur le firmware installé :
le comportement sonore et la prise en compte effective de STOP restent à vérifier sur
le matériel avant de déclarer la recette audio réelle réussie.

La transition réelle du lecteur est traitée pour `voice_visual` avant de libérer la
réponse finale : la fin de la phrase d'attente ferme son clip, jamais celui de la
réponse suivante. Une expiration ou une interruption ferme aussi la trace. Un
ancien `VoiceAssistantAnnounceFinished` est ignoré pendant l'attente. Le point
conversationnel peut rester `thinking` pendant ces mots et devenir `speaking`
quand la réponse finale est prête ; il ne remplace pas l'horloge du lecteur.
Après un STOP forcé, la trace attend un état lecteur inactif avant de faire
confiance au départ suivant : un ancien démarrage tardif ne doit pas animer la
réponse finale. Si le firmware n'envoie pas cet état, la bouche reste fermée.

Contrats ESPHome : [API native](https://github.com/esphome/esphome/blob/dev/esphome/components/api/api.proto),
[lecteur speaker](https://github.com/esphome/esphome/blob/dev/esphome/components/speaker/media_player/speaker_media_player.cpp).
