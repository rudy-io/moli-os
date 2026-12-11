# Thread devices / Appareils Thread

## FR

Moli ajoute un appareil Matter-over-Thread **neuf** depuis son interface, sans
redémarrer, sans chip-tool et sans rien taper dans un terminal :
**Système → Ajouter un appareil → Un appareil Matter ?**, le code de l’appareil
(les 11 chiffres ou le texte `MT:…` du QR code), « Neuf (Thread) ».

- **Le Bluetooth est celui de l’écran** qui affiche la page : l’appli Moli sur
  Android, ou Chrome ou Edge, sur un ordinateur ou un téléphone Android (adresse
  en `https`, ou `localhost`). Brave le coupe par défaut
  (`brave://flags/#brave-web-bluetooth-api`) ; ni l’appli iOS ni aucun
  navigateur iOS ne l’ont.
  Le serveur n’a besoin d’aucun adaptateur Bluetooth. Cet écran ne fait que
  relayer des octets : Moli fait BTP, PASE, la vérification du certificat,
  l’installation du fabric et l’envoi du réseau Thread. La clé du réseau et
  celles du fabric ne quittent pas Moli en clair.
- **Le réseau Thread** est lu à chaque ajout sur l’API REST du routeur de
  bordure OpenThread (`otbr-agent`, `GET /node/dataset/active`) :

  ```toml
  [driver.options]
  otbr = "192.168.1.x"   # ou "otbr.local:8081" ; port 8081 par défaut
  ```

  Sans `otbr`, ou s’il ne répond pas, la page demande une fois le texte que
  donne `ot-ctl dataset active -x` sur le routeur ; Moli le garde dans son
  coffre (`<instance>/thread_dataset`) pour les ajouts suivants.
- Après l’envoi du réseau, l’appareil rejoint Thread, et Moli termine en IP à
  travers le routeur de bordure (CASE), puis le pilote comme les autres. Il
  apparaît aussitôt, sans pièce : nom et pièce se posent depuis sa fiche.

Le code n’est jamais gardé : il va en mémoire au pilote qui tourne. Un seul
ajout à la fois. Rien n’est retenté tout seul : après un échec incertain
(`network_join`), vérifier l’appareil (et le remettre à zéro) avant de
recommencer.

Un appareil Thread **déjà** dans une autre application (Maison d’Apple,
Google Home…) s’ajoute par la même page, « Déjà dans une autre application »,
avec le code de partage qu’elle affiche : Moli le joint en IP par le routeur de
bordure, sans Bluetooth. Si son annonce d’appairage ne traverse pas le routeur
(il répond au ping mais l’ajout échoue à la découverte), donner son adresse et
son rythme de sommeil (`pairing_address`, `pairing_idle_ms`, `pairing_active_ms`,
voir le [README](README.md)).

Moli ne crée, ne configure ni ne flashe aucun routeur de bordure : il en faut un
qui marche, avec sa route IPv6 et le mDNS jusqu’à Moli
([guide OpenThread](https://openthread.io/guides/border-router)). Sur Proxmox,
le passage de la radio, le multicast et le routage IPv6 se vérifient hors de Moli.

Validation : une prise IKEA GRILLPLATS neuve (Thread, firmware 1.4.6) a été
ajoutée par ce chemin avec Chrome, puis Brave, sur Android, puis avec l’appli
Moli sur Android. **« Déjà dans une autre application » n’a pas encore abouti
sur du vrai matériel** : couvert par des tests seulement ([matrice communautaire](COMMUNITY-TESTS.md)).

## EN

Moli adds a **new** Matter-over-Thread device from its interface, without a
restart, without chip-tool and without typing anything in a terminal:
**System → Add a device → A Matter device?**, the device’s code (its 11 digits
or the `MT:…` text of its QR code), “New (Thread)”.

- **Bluetooth comes from the screen** showing the page: the Moli app on
  Android, or Chrome or Edge, on a computer or an Android phone (over `https`,
  or `localhost`). Brave turns it off by default
  (`brave://flags/#brave-web-bluetooth-api`); neither the iOS app nor any iOS
  browser has it. The server needs
  no Bluetooth adapter. That screen only relays bytes: Moli runs BTP, PASE,
  attestation, fabric installation and Thread provisioning. The network key and
  the fabric keys never leave Moli in clear.
- **The Thread network** is read at each pairing from the OpenThread border
  router REST API (`otbr-agent`, `GET /node/dataset/active`), configured with
  `otbr = "host[:port]"` (port 8081 by default). Without it, or when it does not
  answer, the page asks once for the text `ot-ctl dataset active -x` prints on
  the router; Moli keeps it in its vault (`<instance>/thread_dataset`).
- Once provisioned, the device joins Thread and Moli finishes over IP through
  the border router (CASE), then drives it like any other. It shows up at once,
  without a room.

The code is never kept: it goes, in memory, to the running driver. One pairing
at a time, nothing retried by itself. A Thread device already in another app is
added from the same page (“Already in another app”) with the sharing code that
app shows, over IP through the border router (`pairing_address` and its pace if
its commissionable record does not cross the router; see [README.md](README.md)).

Moli does not create, configure or flash a border router. Validated on
hardware: a new IKEA GRILLPLATS (Thread, firmware 1.4.6) added this way with
Chrome, then Brave, on Android, then with the Moli Android app. **“Already in
another app” has not yet succeeded on real hardware**: covered by tests only.
