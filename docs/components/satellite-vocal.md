# Le satellite vocal (ESPHome)

Un appareil posé dans une pièce : on dit un mot de réveil, on parle, Moli répond par la voix
de l'appareil. C'est l'équivalent d'une enceinte connectée, mais **le cerveau est Moli** : le
dialogue avec le satellite reste sur le réseau local, sans passer par Home Assistant.
La transcription (STT), le modèle de conversation (LLM) et la synthèse vocale (TTS) utilisent
par défaut OpenAI. Whisper et Piper peuvent prendre le relais en local pour la transcription
et la voix, si ces services sont installés et configurés ; ce n'est pas un secours local du
LLM. Voir les [réglages de l'assistant](moli.md).

Le pilote `esphome` (`crates/moli-esphome`) parle l'**API native d'ESPHome** — TCP 6053,
chiffrée par Noise — **sans aucune bibliothèque ESPHome** : le transport est écrit depuis la
spécification Noise (`noise.rs`, `frame.rs`), les messages à la main (`api.rs`). L'appareil
reste un appareil ESPHome ordinaire, que l'on construit et met à jour avec ESPHome.

## Ce que Moli attend de l'appareil

Cinq composants du firmware, chacun pour une raison précise :

| Composant ESPHome | Ce que Moli en fait | Obligatoire |
|---|---|---|
| `voice_assistant` | tout le dialogue : Moli s'abonne, reçoit le son, renvoie la voix | **oui** |
| `micro_wake_word` | le mot de réveil est détecté **sur l'appareil**, sans réseau | oui en pratique |
| `media_player` | joue l'URL de la réponse ; Moli y lit le volume et la sourdine | **oui** |
| `event` (`double_press`) | un double appui met fin à la conversation | non |
| `speaker` + `microphone` | l'audio lui-même (I2S) | **oui** |

Moli ne fait **aucune** détection de mot de réveil et n'envoie pas le son de la réponse par
l'API native ESPHome : il donne à l'appareil une URL **FLAC**, que celui-ci va chercher en
HTTP. Avec la synthèse cloud, le son arrive au fil de sa génération ; avec Piper en local,
la synthèse est terminée avant l'envoi.

## Le matériel

| | Ce qu'il faut |
|---|---|
| Minimum | un **ESP32-S3** (PSRAM recommandée : le mot de réveil tourne en local), un micro I2S (INMP441…), un ampli I2S + haut-parleur (MAX98357A…) |
| Prêt à l'emploi | **Home Assistant Voice Preview Edition** (ESP32-S3, deux micros, XMOS), M5Stack Atom Echo, Tab5… tous parlent le même `voice_assistant` |
| Réseau | l'appareil et Moli sur le **même réseau** ; l'appareil doit joindre Moli en HTTP sur `:8790` |

Le Wi-Fi et le 2,4 GHz sont ceux de l'ESP32 : pas de 5 GHz seul.

## Le firmware

Un squelette complet. **Validé** par `esphome config` (ESPHome **2026.9.1**, `Configuration is
valid!`), mais **jamais flashé sur un appareil** : les broches sont des exemples, à adapter au
câblage réel.

```yaml
substitutions:
  broche_micro_donnees: GPIO15
  broche_i2s_entree_horloge: GPIO4
  broche_i2s_entree_bits: GPIO5
  broche_hp_donnees: GPIO16
  broche_i2s_sortie_horloge: GPIO6
  broche_i2s_sortie_bits: GPIO7
  broche_bouton: GPIO18   # pas GPIO0 : broche de démarrage (strapping)

esphome:
  name: moli-satellite
  friendly_name: Satellite Moli
  min_version: 2026.3.0

esp32:
  board: esp32-s3-devkitc-1
  variant: esp32s3
  framework:
    type: esp-idf

psram:
  mode: octal
  speed: 80MHz

wifi:
  ssid: !secret wifi_ssid
  password: !secret wifi_password

logger:
  level: INFO

api:
  encryption:
    key: !secret api_key

ota:
  - platform: esphome

i2s_audio:
  - id: bus_entree
    i2s_lrclk_pin: ${broche_i2s_entree_horloge}
    i2s_bclk_pin: ${broche_i2s_entree_bits}
  - id: bus_sortie
    i2s_lrclk_pin: ${broche_i2s_sortie_horloge}
    i2s_bclk_pin: ${broche_i2s_sortie_bits}

microphone:
  - platform: i2s_audio
    id: micro
    i2s_audio_id: bus_entree
    i2s_din_pin: ${broche_micro_donnees}
    adc_type: external
    pdm: false
    sample_rate: 16000
    bits_per_sample: 32bit
    channel: left        # « mono » est refusé par ESPHome

speaker:
  - platform: i2s_audio
    id: hp_sortie
    i2s_audio_id: bus_sortie
    i2s_dout_pin: ${broche_hp_donnees}
    dac_type: external
    sample_rate: 48000
    bits_per_sample: 16bit
    channel: mono

media_source:
  - platform: audio_http
    id: annonces_http
    buffer_size: 250000

media_player:
  - platform: speaker_source
    id: enceinte
    name: None
    announcement_pipeline:
      format: FLAC
      sample_rate: 48000
      num_channels: 1
      speaker: hp_sortie
      sources:
        - annonces_http

micro_wake_word:
  id: mww
  microphone: micro
  models:
    - model: hey_jarvis        # mot livré avec ESPHome ; « hey Moli » demande un modèle entraîné
      id: hey_jarvis
  on_wake_word_detected:
    - voice_assistant.start:
        wake_word: !lambda return wake_word;

voice_assistant:
  id: va
  microphone: micro
  media_player: enceinte
  micro_wake_word: mww
  use_wake_word: false
  on_client_connected:
    - micro_wake_word.start:
  on_client_disconnected:
    - voice_assistant.stop:
  on_end:
    - wait_until:
        not:
          media_player.is_announcing:
            id: enceinte
    - micro_wake_word.start:

binary_sensor:
  - platform: gpio
    id: bouton
    internal: true
    pin:
      number: ${broche_bouton}
      inverted: true
    on_multi_click:
      - timing:
          - ON for at most 1s
          - OFF for at least 0.25s
        then:
          - voice_assistant.start:
      - timing:
          - ON for at most 1s
          - OFF for at most 0.25s
          - ON for at most 1s
          - OFF for at least 0.25s
        then:
          - event.trigger:
              id: bouton_evenement
              event_type: double_press

event:
  - platform: template
    id: bouton_evenement
    name: Bouton
    event_types:
      - double_press
```

### Ce qu'il ne faut pas retirer

- **`media_source: audio_http`** et sa présence dans `announcement_pipeline.sources` : sans
  elle, l'appareil ne sait pas aller chercher le FLAC de Moli. Une annonce sans source HTTP
  échoue silencieusement côté appareil.
- **`on_client_connected` → `micro_wake_word.start`** : le mot de réveil ne tourne que
  lorsqu'un client est connecté. Sans cette ligne, l'appareil est sourd.
- **`voice_assistant.media_player`** : c'est par lui que passe la voix de la réponse.

### Construire l'image

Deux chemins, le même YAML :

| Chemin | Comment |
|---|---|
| **ESPHome Device Builder** (l'add-on de Home Assistant) | créer un appareil, coller le YAML, *Install* → OTA. Le constructeur parle directement à l'appareil, **il n'a pas besoin que l'intégration ESPHome de HA gère l'appareil** |
| Ligne de commande / Docker | `docker run --rm -v ./:/config esphome/esphome run moli-satellite.yaml` |

**Rien à installer à côté.** ESPHome n'est pas un service auquel Moli se connecterait : c'est un
**firmware** qui tourne sur l'appareil. Le constructeur ne sert qu'à compiler et flasher, et
celui de Home Assistant fait très bien l'affaire — inutile d'en avoir un second. Moli, lui,
parle directement à l'appareil sur le port 6053 : il ne passe **ni par ESPHome, ni par Home
Assistant**.

La ligne Docker ci-dessus n'est donc pas une seconde installation : c'est le même outil, en
local, pour **valider un YAML hors ligne** (`esphome config`, ce qui a servi à écrire cette
page) ou pour flasher depuis un poste qui n'a pas Home Assistant.

Renseigner `secrets.yaml` (`wifi_ssid`, `wifi_password`, `api_key`) — la clé contient exactement
32 octets encodés en base64.

### Deux configurations de référence, éprouvées

Plutôt que d'inventer, s'inspirer de ce qui tourne déjà :

- **Home Assistant Voice PE** :
  [configuration officielle](https://github.com/esphome/home-assistant-voice-pe) (`home-assistant-voice.yaml`) — LED,
  bouton unique et double, sourdine matérielle, timers, deux micros ;
- **M5Stack Tab5** : [configuration vocale](https://devices.esphome.io/devices/m5stack-tab5/#voice-assistant)
  (`M5Stack-Tab5/voice-assistant.yaml`) — à compléter par la configuration matérielle de la page.

## Le mot de réveil

Il n'y a **pas de « hey Moli »** dans le firmware, et ce n'est pas un réglage de Moli : le mot est
détecté **sur l'appareil**, par un petit modèle (microWakeWord) qui tourne hors ligne. ESPHome
n'en fournit que quelques-uns, entraînés à l'avance — `okay_nabu`, `hey_mycroft`, `hey_jarvis`.
Le squelette ci-dessus prend `hey_jarvis` parce qu'il existe ; aucun de ces mots ne nomme Moli, et
cela n'a aucune importance pour lui : il reçoit la phrase prononcée **après** le mot, jamais le
mot lui-même.

`wake_words` dans `moli.toml` ne peut donc qu'**activer** un mot que le firmware contient déjà
(voir « Pièges » 5) — il ne peut pas en inventer un.

| Je veux | Comment |
|---|---|
| **Le plus simple** | garder un mot du catalogue (`hey_jarvis`, `okay_nabu`, `hey_mycroft`) ; c'est toujours Moli qui répond |
| **« hey Moli »** | entraîner un modèle microWakeWord (dépôt `kahrendt/microWakeWord`, quelques heures), puis déclarer son JSON dans `models:` — un manifeste de modèle porte un champ `trained_languages`, donc une phrase française est possible |
| **Sans mot de réveil** | un appui sur le bouton lance la conversation (voir le `binary_sensor` du squelette) |

Un mot entraîné sur une autre langue s'entend moins bien en français : pour une phrase française,
l'entraîner avec des enregistrements français.

**Un assistant à un autre nom** (`[assistant] name`, voir [moli.md](moli.md)) : le mot de réveil
**ne suit pas** le nom. Moli ne fait que choisir, parmi les mots que l'appareil annonce, ceux à
activer (`wake_words`, `set_wake_words`) ; il ne peut ni charger ni entraîner un modèle. En attendant
un modèle pour ce nom, la maison garde un mot existant (`okay_nabu`, `hey_jarvis`, « hey Moli » si
elle en a entraîné un) ou le bouton : c'est toujours son assistant qui répond, sous son nom. Pour
que le mot suive le nom :

1. entraîner un modèle microWakeWord pour la phrase (« hey Nova ») : dépôt `kahrendt/microWakeWord`,
   voix de synthèse (Piper) puis enregistrements réels, et un modèle par langue au besoin ;
2. publier son manifeste JSON et son `.tflite` à une adresse que l'appareil joint, et le déclarer
   dans `micro_wake_word: models:` du YAML (`- model: http://…/hey_nova.json`) ;
3. recompiler et flasher le firmware, puis mettre l'id du modèle dans `wake_words` côté Moli
   (`max_active_wake_words = 1` : un seul mot actif).

À la sonnette, en revanche, le nom marche tout de suite : elle reconnaît le texte transcrit, pas un
mot de réveil.

## La configuration côté Moli

```toml
[[driver]]
id = "salon"                  # le nom que tu veux ; il préfixe les appareils
kind = "esphome"

[driver.options]
host = "192.168.1.x"                          # l'adresse de l'appareil
media_base = "http://192.168.1.x:8790"        # remplacer x par l'adresse de Moli vue par l'appareil
wake_words = ["hey_jarvis"]                   # vide : l'appareil garde les siens
mac = "aa:bb:cc:dd:ee:ff"                     # optionnel (voir « Pièges »)
logs = "warn"                                 # none, error, warn, info, debug
```

| Option | Défaut | Effet |
|---|---|---|
| `host` | — | adresse de l'appareil (obligatoire) |
| `port` | `6053` | port de l'API native |
| `media_base` | absent | **sans elle, aucune voix** : l'appareil ne saurait pas où prendre le son |
| `window_s` | `8` | secondes pour commencer à parler à chaque ouverture du micro, y compris après une réponse |
| `wake_words` | vide | ids des mots à activer parmi ceux du firmware |
| `mac` | absent | adresse attendue : garde-fou du provisionnement et recherche d'un appareil qui a changé d'adresse |
| `logs` | `warn` | le journal de l'appareil, reversé dans celui de Moli |
| `speaker` | absent | une enceinte qui dit les réponses à la place de l'appareil : son point `announce` (par exemple `sonos:RINCON_…/announce`) |

**Les réponses sur une enceinte** (`speaker`) : l'appareil écoute et garde ses petits sons (réveil,
carillon de fin), l'enceinte dit la réponse par-dessus ce qu'elle joue (une Sonos baisse la télé le temps de
la phrase). L'appareil affiche qu'il répond, attend que l'enceinte ait fini (son point `speaking`), puis
joue un dixième de seconde de silence et se remet à écouter : il n'entend jamais la réponse. Si l'enceinte
est en silence (`quiet`), refuse, ou ne commence pas dans les 5 s, l'appareil dit la réponse lui-même.

**Les mots d'attente** : quand la réponse demande d'aller chercher quelque chose (le web, la météo,
l'historique, la consommation…), l'enceinte dit quelques mots pendant ce temps, propres à ce qui est fait
(« Je cherche sur internet. », « Je regarde la météo. », « Je regarde. » par défaut), une fois par tour. La
réponse suit dans la file de l'enceinte. Sans `speaker`, l'appareil les dit lui-même sur son lecteur
(`media_player`), en annonce, si la réponse n'est pas prête deux secondes après la transcription ; l'attente
est bornée et la réponse finale passe toujours en premier (détail : [satellite-attente.md](satellite-attente.md)).
Ils ne sont pas dits tant qu'un écran joue (`quiet_during_tv`), et ils n'entrent pas dans la conversation. Les
listes sont dans `locales/*/assistant.json` (`assistant.voice.wait.*`).

**Une question au web** : sa réponse est demandée courte et faite pour l'oreille, puis dite telle quelle,
sans repasser par le modèle de conversation (une à deux secondes de moins). Au-delà de 300 caractères, le
modèle la résume comme avant.

**La clé chiffrée** vit dans le coffre, jamais dans `moli.toml` :

```sh
read -rs V; printf %s "$V" | moli-os secrets set salon api_key; unset V
```

La valeur est celle de `api: encryption: key:` du firmware (base64). Le pilote la convertit en
clé Noise (`noise::psk_from_base64`).

**Les lumières la nuit** : pendant les heures calmes (`[guard] quiet_hours`), un ordre du satellite
attend qu'une personne le valide, comme tout ordre d'agent. Pour qu'il allume ou éteigne les
lumières sans cela, l'écrire dans `moli.toml` (coupé par défaut) :

```toml
[guard]
voice_lights = true
```

Seul le marche/arrêt d'une vraie lumière en profite ; pièces et appareils protégés, mode `pin` et
code à chaque fois gardent leur garde ([SECURITY-MODEL.md](../SECURITY-MODEL.md)). Un ordre réussi
reçoit une confirmation courte (« Voilà. »), sans second appel au modèle ; un refus ou un échec
continue d'être expliqué.

## Ce que le satellite publie dans Moli

### Animation vocale des écrans

Le bus/SSE diffuse aussi `voice_visual`, un événement éphémère réservé au foyer :
`device`, `clip`, `phase` (`audio`, `playing`, `stopped`), `ts` en millisecondes,
`offset_ms`, `step_ms: 40`, `levels` (0 à 255) et `complete`. Le `clip` aléatoire
est distinct de l'identifiant média : il ne permet de télécharger aucun son.
Ni texte, ni URL, ni échantillon audio ne sont inclus. Aucun historique ni snapshot
ne conserve ces événements ; les invités ne les reçoivent pas, même si l'appareil
fait partie des pièces qui leur sont visibles.

`audio` décrit l'énergie RMS du PCM **de sortie**, après amplification de la voix
cloud, par fenêtres de 40 ms. Les paquets contiennent au plus 25 niveaux et la
trace s'arrête à 60 secondes ; un fragment PCM ou un demi-échantillon à cheval
sur deux morceaux ne décale pas la trace. La fin `complete` termine les données,
pas la lecture. Aucun abonné ne peut ralentir le flux sonore.

L'état `speaking` reste celui de la **préparation** et n'anime pas la bouche.
`playing` vient d'une transition fraîche du lecteur ESPHome vers `PLAYING` ou
`ANNOUNCING`. Ce signal est celui du pipeline du firmware, pas une position
mesurée au convertisseur audio : le tampon matériel peut décaler le son réel.
Si le lecteur était déjà actif et ne fournit aucune nouvelle transition, l'écran
conserve une bouche fermée. `VoiceAssistantAnnounceFinished`, arrêt du lecteur,
nouvelle demande, fin de conversation ou déconnexion ferme la trace. Un morceau
arrivant après l'arrêt ne peut pas la relancer. La précision acoustique doit être
mesurée sur chaque modèle ; elle n'est pas garantie à la milliseconde près.

Les annonces Sonos utilisent le PCM16 mono du WAV Piper. Le départ et la fin
proviennent de `ACTIVE` puis `DONE`, `DISMISSED`, `INTERRUPTED` ou `ERROR`, filtrés
sur **l'identifiant exact du clip chargé**. Un clip d'une autre application ne
déclenche rien. Sans identifiant ou état de lecture exploitable, l'écran n'invente
aucune parole. Le suivi de lecture est borné à 65 secondes.

Référence du protocole : [audioClipStatus Sonos](https://docs.sonos.com/reference/audioclipstatus)
et [états audioClip](https://docs.sonos.com/reference/audioclip-parameters).

| Point | Écriture | Valeurs |
|---|---|---|
| `state` | non | `idle`, `listening`, `thinking`, `speaking` |
| `volume` | oui | 0 à 100 % (lu sur le `media_player` de l'appareil) |
| `muted` | oui | vrai / faux |
| `wake_word` | non | le dernier mot de réveil entendu (son id dans le firmware) |
| `say` | oui | un texte (500 caractères au plus) dit à voix haute, dans la voix de Moli |
| `mic_muted` | oui | vrai / faux : coupe les micros (interrupteur `Mute` du firmware) |
| `buttons_disabled` | oui | vrai / faux : le bouton et la molette ne font plus rien (interrupteur `Disable physical controls` du firmware) |

Les deux derniers points n'existent que si le firmware a ces interrupteurs, ce qui est le cas du Voice PE.
`muted` coupe le **haut-parleur** et laisse les micros allumés ; `mic_muted` coupe les **micros**. Un
interrupteur matériel de micro resté en position coupée l'emporte sur `mic_muted`.
`buttons_disabled` laisse active la remise à zéro par un appui très long sur le bouton (22 s sur le Voice PE),
qui effacerait le Wi-Fi et la clé.

`say` est une **annonce** : elle passe par-dessus ce que l'appareil joue, qui revient ensuite.
C'est une commande comme une autre — **la garde s'applique** (pièce protégée, heures calmes).

## Une conversation, pas à pas

1. L'appareil entend son mot de réveil et envoie `VoiceAssistantRequest{start}` avec la phrase
   du mot.
2. Moli s'abonne s'il ne l'est pas déjà (`subscribe_voice_assistant`) et **accepte** :
   `VoiceAssistantResponse{port: 0}` — port 0 veut dire « le son passe par l'API », pas par UDP.
3. Moli envoie `RUN_START`, puis `STT_START`, et **écoute**. Il **découpe lui-même** le début et
   la fin de la phrase (VAD, `moli-audio`) : `STT_VAD_START` quand la voix commence,
   `STT_VAD_END` quand elle s'arrête. L'appareil ne décide jamais de la fin.
4. La phrase est transcrite (cloud par défaut, Whisper local en secours), puis le texte part
   chez le modèle de conversation et la réponse revient.
5. `INTENT_END{conversation_id, continue_conversation=1}`, `TTS_START{text}`, puis
   `TTS_END{url}` — une URL FLAC préparée par `brain.announcement_url`
   (`/api/voice/<id aléatoire>.flac`, disponible pendant **60 secondes**), puis `RUN_END`.
6. L'appareil ouvre cette URL HTTP et joue la réponse en **annonce** : la synthèse cloud est
   transmise au fil de sa génération, sans attendre le fichier complet. Le secours Piper
   produit d'abord un WAV complet, converti en FLAC pour l'annonce. À la fin de la lecture,
   l'appareil envoie `VoiceAssistantAnnounceFinished`.
7. Moli attend alors une nouvelle demande pendant `CONTINUE_WAIT` (5 s) : la conversation reste
   ouverte **sans redire le mot de réveil**, mais **seulement si le tour a agi** (un ordre, une
   proposition, un outil qui change quelque chose) : « et la cuisine aussi » marche après
   « allume le salon ». Après une simple réponse (l'heure, la météo, « je ne comprends pas »),
   la réponse est dite puis le carillon clôt la conversation. Sans cette règle, un salon
   vivant était pris pour la question suivante, et la suivante, pendant des minutes
   (7 nov. 2026). Exception : quand Moli n'a pas agi parce que la phrase ne le demandait pas
   clairement et qu'il pose une question, il écoute la réponse (« oui »). Sinon, retour à `idle`.
8. Pour raccrocher : une phrase de fin dite seule (« merci », « c'est tout », « stop »,
   « au revoir »…), une **phrase d'arrêt n'importe où dans ce qui est dit** (« arrête de nous
   écouter », « tais-toi », « éteins-toi », « laisse tomber », « chut », « ça suffit » :
   `assistant.voice.stop`, vérifiée avant le modèle, qui avait pris « éteins-toi » pour la
   lumière du salon), un double appui, ou **une transcription vide**. Une transcription
   surtout dans un autre alphabet (cyrillique, chinois…) compte comme vide : c'est le bruit de
   la pièce mal transcrit. Une seule suffit sur un satellite (le silence
   est enregistré dans l'historique comme une fausse activation, mais il n'y a pas de second
   essai : la conversation s'arrête). Moli envoie alors
   `INTENT_END{continue_conversation=0}` et **un carillon** qu'il fabrique lui-même
   (`sound.rs`, aucun fichier sur l'appareil). Ce carillon est un média FLAC complet sous
   `/api/media/<nom aléatoire>.flac`, valable **5 minutes**, distinct des réponses sous
   `/api/voice/`.
9. Si l'appareil demande l'arrêt (`VoiceAssistantRequest{start=false}`, un appui sur le bouton), Moli oublie
   la conversation et envoie toujours `RUN_END`. Sans lui, un arrêt pendant que Moli réfléchit laisse le firmware
   attendre pour de bon (`AWAITING_RESPONSE`) : ses LED clignotent et il n'entend plus son mot de réveil.

## Près d'une télé

Un satellite posé près d'un écran prend parfois un dialogue pour son mot de réveil, puis la suite du film
pour une conversation. Avec cette option, tant qu'un écran joue dans sa pièce, il ne parle que s'il a
fait quelque chose, et il raccroche toujours après un tour :

```toml
[assistant]
quiet_during_tv = true
```

Un écran joue quand un appareil de la pièce publie `media_state = "playing"`, ou `source = "tv"` avec
`playing` vrai (la barre de son qui porte le son de la télé). Pendant une pause, il répond normalement. Une
simple question (« quelle heure est-il ? ») reste sans réponse tant que l'écran joue, le carillon marquant la fin.

## ⚠️ Un seul cerveau : Home Assistant **ou** Moli

C'est le piège qui coûte une soirée, et il est vérifié dans le code des deux côtés.

**Côté ESPHome** (`components/voice_assistant/voice_assistant.cpp`, `client_subscription`) :
l'assistant vocal n'accepte **qu'un** client. Un second est refusé, et l'appareil écrit :

```
Multiple API Clients attempting to connect to Voice Assistant
  Current client: …
  New client: …
```

**Côté Home Assistant** (`components/esphome/assist_satellite.py`) : dès que l'appareil est une
entrée ESPHome avec les capacités d'assistant vocal, HA **s'abonne systématiquement** dans
`async_added_to_hass`. Ce n'est pas une option que l'on décoche.

**Conséquence** : si HA et Moli gèrent le même appareil, **le premier client abonné tient
l'assistant vocal**, et le second est refusé. Si HA s'est abonné en premier, Moli verra
l'appareil, ses points et son état `idle`, mais ne recevra aucune demande de conversation.
`subscribe_voice_assistant` est un message sans réponse : Moli ne reçoit pas de confirmation
du refus.

Deux issues, à choisir :

| Je veux | Alors |
|---|---|
| **Moli comme cerveau** | ne pas laisser HA gérer l'appareil : refuser la découverte, ou supprimer/ignorer l'entrée ESPHome de cet appareil dans HA. Le **Device Builder continue de le flasher en OTA** (il parle à l'appareil directement), seules les entités disparaissent de HA |
| **HA comme cerveau** | désactiver ce pilote dans Moli pour éviter qu'il s'abonne en premier ; le pilote ne propose pas de mode lecture seule sans abonnement vocal |

Vérification, côté appareil : le journal ESPHome doit **cesser** d'afficher
`Multiple API Clients…` une fois HA retiré.

## Pièges

1. **`media_base` doit être l'adresse que l'appareil joint.** L'appareil va chercher le FLAC
   lui-même : `127.0.0.1` ne peut pas marcher, et un nom d'hôte résolu seulement par le PC non
   plus. Sans `media_base`, une demande de conversation est refusée et l'état reste `idle`
   (journal : `voice request: no assistant or no media_base`).
2. **La clé, selon qui l'a posée.** Si HA a provisionné l'appareil, c'est *sa* clé : la reprendre
   depuis le YAML (`api: encryption: key:`) et la poser dans le coffre. Si l'appareil n'a **pas**
   de clé, Moli lui en donne une — mais seulement si `mac` correspond, et **seulement s'il n'en
   tient aucune** : un appareil qui parle en clair alors que Moli a une clé déclenche une
   **demande à un humain**, jamais un remplacement silencieux (`run`, `provision`).
3. **L'appareil redémarre après 15 minutes sans aucun client** (comportement ESPHome). Moli
   garde la connexion ouverte, répond aux pings et en ping toutes les 20 s ; 90 s de silence =
   connexion morte, reconnexion de 5 s à 60 s.
4. **Un seul `media_player`.** Le pilote retient le **dernier** `media_player` annoncé par
   l'appareil (`lib.rs`, dans `open`) : avec plusieurs (par exemple un lecteur de groupe en plus
   de l'enceinte), le volume, la sourdine et `say` peuvent viser le mauvais. En déclarer un.
5. **`wake_words` ne peut activer que ce que le firmware contient.** Aucun des mots demandés
   n'existe : Moli ne touche à rien et l'appareil garde les siens (avertissement au journal).
   Le firmware rapporte `max_active_wake_words = 1` avec `micro_wake_word` : **un seul mot**.
6. **Un double appui ne raccroche que si le firmware émet l'événement.** L'entité `event` doit
   exister et émettre `double_press` ; sinon la conversation se ferme par la voix ou le silence.
7. **Un appareil qui change d'adresse.** Avec `mac`, quand l'appareil ne répond plus, le pilote
   frappe le port 6053 sur les 253 adresses du /24 (64 à la fois, 800 ms chacune), au plus une
   fois toutes les 10 minutes, et **avertit** en donnant la nouvelle adresse : `host` reste à
   corriger à la main.
8. **Le journal de l'appareil peut entrer dans celui de Moli** (`logs = "info"`), préfixé
   `device:`. Utile pour un mot de réveil qui ne se déclenche pas ; coûteux en volume au
   niveau `debug`.

## Vérifier que ça marche

| Contrôle | Attendu |
|---|---|
| `GET /api/health` | le pilote `esphome` en `running` |
| `GET /api/devices` | un appareil `salon:<mac>`, en ligne, avec les cinq points |
| Dire le mot de réveil | `state` passe à `listening`, puis `thinking`, puis `speaking` |
| Écrire sur `say` | l'appareil dit la phrase en annonce ; `state` suit la conversation, pas cette commande |
| Journal de Moli | `esphome device connected`, puis `satellite listened` avec les niveaux, puis `assistant turn` avec `timeline` (chaque appel du modèle et chaque outil, en millisecondes) et `satellite turn` avec les durées |

## Ce que Moli ne fait pas (encore)

- **Les minuteurs** de l'assistant (`on_timer_*` d'ESPHome) : Moli ne les envoie pas.
- **Le son par UDP** (ancien mode) : Moli impose `port: 0`, donc l'API.
- **Le multi-micro** du Voice PE (deux canaux) : Moli lit le premier canal.
- **`INTENT_PROGRESS` avec `tts_start_streaming`** : ce mécanisme du protocole ESPHome n'est
  pas implémenté. Moli attend le texte complet de la réponse avant `TTS_END`, mais le son
  cloud est déjà transmis en **streaming HTTP** par l'URL `/api/voice/`.

## Voir aussi

- le pilote et le contrat général : [pilotes.md](pilotes.md)
- l'assistant, la voix et les réglages : [moli.md](moli.md)
- les profils déclaratifs, pour un appareil HTTP simple **sans** code : [profils.md](profils.md)
