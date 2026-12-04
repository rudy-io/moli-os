# Moli Maison : confidentialité / privacy

*Français ci-dessous, English below.*

## Français

**Moli Maison** est l'appli mobile de Moli OS, un logiciel libre de maison connectée que chaque
foyer installe chez lui, sur sa propre machine. L'appli se connecte uniquement à l'adresse de la
maison que vous lui indiquez. **Nous n'exploitons aucun serveur qui reçoive vos données.**

**Ce que l'appli envoie, et à qui.** Avec votre accord (autorisations du téléphone), l'appli envoie
votre position, le niveau et la charge de la batterie et le nom du réseau Wi-Fi de votre téléphone,
pour que votre maison sache si vous êtes là et puisse s'adapter (lumières, alarme, chauffage). Ces
données vont **uniquement à votre serveur Moli**, chez vous. Nous ne les recevons pas, ne les
stockons pas et ne les partageons avec personne. Si votre maison utilise un assistant en ligne
(que vous configurez vous-même, avec votre propre clé), votre serveur lui confie l'état des
appareils pour répondre (« quelqu'un est à la maison »), **jamais votre position précise ni le nom
de votre Wi-Fi**.

**Microphone.** Il n'est utilisé que lorsque vous touchez le bouton pour parler à Moli, l'assistant.
Ce que vous dites va à votre serveur Moli, qui peut, selon la façon dont vous l'avez configuré, le
transmettre au service de reconnaissance vocale que vous avez choisi.

**Corrections de l'assistant.** Quand vous corrigez une réponse de Moli (« Pas ça »), la phrase et
la bonne action sont notées sur votre serveur Moli (`assistant-corrections.jsonl`, les deux derniers
mégaoctets au plus, avec les règles apprises dans `assistant-rules.json`, qui se lisent avec le code de la
maison). Elles ne sont envoyées nulle part : elles ne quittent la maison
que si vous les exportez vous-même, à la main, par exemple pour réentraîner votre modèle.

**Appareil photo.** Il n'est utilisé que lorsque vous scannez un ticket de caisse dans le Cellier.
La photo va à votre serveur Moli, qui peut, selon la façon dont vous l'avez configuré, la transmettre
au service de lecture que vous avez choisi. Sur votre serveur Moli, elle est effacée 90 jours après
la validation du ticket (Moli y veille au démarrage puis chaque jour) ; le service de lecture applique
sa propre politique de conservation. La photo d'un brouillon que personne n'a validé
reste sur votre serveur jusqu'à ce que quelqu'un le supprime ; le supprimer efface aussitôt ses
photos.

**Notifications.** Si vous les autorisez, votre maison peut vous en envoyer, par le service de
notifications d'Expo et d'Apple. Le jeton de notification n'est envoyé qu'à votre serveur Moli.

**Services en ligne que votre maison peut contacter.** Certaines intégrations de Moli OS, si vous
les activez, envoient des données depuis votre serveur Moli vers un service tiers. Les
**collectes de déchets (RecycleApp)** : votre code postal, votre rue et votre numéro partent vers
Fost Plus (recycleapp.be) toutes les 6 heures, pour lire le calendrier de votre adresse.

**Compte.** Aucun compte chez nous. Votre identifiant et votre mot de passe sont ceux de votre propre
maison Moli. Aucune publicité, aucun traceur, aucune mesure d'audience.

**Supprimer vos données.** Retirez le téléphone dans votre Moli (Système), ou supprimez l'appli :
elle ne garde que l'adresse de votre maison et son jeton d'appairage, dans le trousseau du téléphone.

**Contact.** Une question : ouvrez une *issue* sur <https://github.com/rudy-io/moli-os/issues>.
L'éditeur de l'appli est celui qu'indique sa fiche sur l'App Store.

## English

**Moli Maison** is the mobile app of Moli OS, open-source smart home software that each household
runs at home, on its own machine. The app only connects to the house address you give it. **We run
no server that receives your data.**

**What the app sends, and to whom.** With your permission (phone settings), the app sends your
location, your phone's battery level and charging state and the name of its Wi-Fi network, so your
house knows whether you are home and adapts (lights, alarm, heating). This data goes **only to your
own Moli server**, at home. We do not receive, store or share it. If your house uses an online
assistant (which you set up yourself, with your own key), your server gives it the state of the
devices to answer ("someone is home"), **never your precise location or your Wi-Fi's name**.

**Microphone.** Used only when you tap the button to talk to Moli, the assistant. What you say goes
to your Moli server, which may, depending on how you set it up, pass it to the speech recognition
service you chose.

**Assistant corrections.** When you correct one of Moli's answers ("Not that"), the sentence and the
right action are written on your Moli server (`assistant-corrections.jsonl`, the last two megabytes at
most, with the rules learned in `assistant-rules.json`, read with the house code). They are sent nowhere: they only leave the house if you export them yourself,
by hand, for instance to retrain your model.

**Camera.** Used only when you scan a till receipt in the Cellier. The photo goes to your Moli
server, which may, depending on how you set it up, pass it to the reading service you chose. On your
Moli server, it is erased 90 days after the receipt is validated (Moli checks at startup, then every
day); the reading service applies its own retention policy. The
photo of a draft nobody has validated stays on your server until someone deletes the draft; deleting
it erases its photos right away.

**Notifications.** If you allow them, your house can send you notifications through Expo's and
Apple's notification services. The notification token is only sent to your Moli server.

**Online services your house may contact.** Some Moli OS integrations, if you turn them on,
send data from your Moli server to a third-party service. **Waste collections (RecycleApp)**:
your postal code, street and house number go to Fost Plus (recycleapp.be) every 6 hours, to read
your address's calendar.

**Account.** No account with us. Your name and password are those of your own Moli house. No ads,
no trackers, no analytics.

**Deleting your data.** Remove the phone in your Moli (System), or delete the app: it only keeps
your house's address and its pairing token, in the phone's keychain.

**Contact.** Questions: open an issue at <https://github.com/rudy-io/moli-os/issues>. The publisher
of the app is the one shown on its App Store page.
