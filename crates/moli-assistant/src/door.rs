//! What is said at a door (a doorbell's interphone), passed on to the
//! household: on Telegram, and said on the speakers of
//! `[assistant] door_speakers`. A door is outside and anyone can talk to it:
//! nothing said there reaches the model, nothing acts on the house, and
//! nothing tells who is home. Unasked (nobody rang), only a sentence that
//! calls the assistant by its name (`[assistant] name` and `aliases`, else
//! « Moli ») is a message; anything else is dropped, kept nowhere.
//! The speakers inside never say a wake word (`for_inside`): a voice
//! satellite within earshot would take the message for a request, and its
//! wake word may still be « Hey Moli » whatever the house calls its
//! assistant (a model on the device, not this name).

use std::time::Instant;

use moli_core::{Origin, PointId, Value};
use moli_runtime::voice::AtDoor;

use crate::exchanges::{self, Exchange};
use crate::{Assistant, AssistantError, house, pricing, voice};

impl Assistant {
    pub(crate) async fn door(
        &self,
        door: &str,
        wav: Option<Vec<u8>>,
        rang: bool,
    ) -> Result<AtDoor, AssistantError> {
        let started = Instant::now();
        let (said, seconds) = match &wav {
            Some(wav) => (
                // A visitor's words: none of the house's names go with them.
                self.transcribe(wav, "audio/wav", &[])
                    .await?
                    .text
                    .trim()
                    .to_owned(),
                voice::seconds_of(wav, "audio/wav"),
            ),
            None => (String::new(), 0.0),
        };
        let names = self.names();
        let message = if rang {
            said
        } else {
            match after_name(&said, &names) {
                None => return Ok(AtDoor::Nothing),
                Some(rest) if rest.is_empty() => return Ok(AtDoor::Called),
                Some(rest) => rest,
            }
        };
        let place = self.door_name(door);
        let telegram = if message.is_empty() {
            moli_i18n::tr!("assistant.door.sonne", door = place)
        } else {
            moli_i18n::tr!("assistant.door.message", door = place, message = message)
        };
        let inside = for_inside(&message, &names);
        self.tell_household(
            &telegram,
            (!message.is_empty()).then(|| {
                if inside.is_empty() {
                    moli_i18n::tr!("assistant.door.annonce_vide")
                } else {
                    moli_i18n::tr!("assistant.door.annonce", door = place, message = inside)
                }
            }),
        )
        .await;
        self.0.exchanges.add(Exchange {
            at: jiff::Timestamp::now().as_millisecond(),
            kind: exchanges::Kind::Door,
            surface: "door".into(),
            spoken: true,
            question: message.clone(),
            reply: String::new(),
            tools: Vec::new(),
            orders: Vec::new(),
            ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            audio: wav.as_deref().and_then(|w| self.record(w)),
            cost: exchanges::Cost::new(
                0.0,
                pricing::hear(&self.0.config.transcribe_model, seconds),
                0.0,
                0.0,
            ),
            asker: None,
        });
        tracing::info!(
            door,
            words = message.split_whitespace().count(),
            "message from the door passed on"
        );
        Ok(AtDoor::Relayed(message))
    }

    /// The assistant's name as a transcription writes it: the house's name
    /// and its `aliases`; without a name, « Moli » and its usual spellings.
    fn names(&self) -> Vec<String> {
        names_of(self.0.config.name.as_deref(), &self.0.config.aliases)
    }

    /// The door as the household calls it (its label in the house).
    fn door_name(&self, door: &str) -> String {
        self.0
            .hub
            .snapshot()
            .devices
            .iter()
            .find(|d| d.device.id.as_str() == door)
            .map_or_else(
                || moli_i18n::tr!("assistant.door.porte"),
                |d| house::name_of(d).to_owned(),
            )
    }

    /// The house's Telegram, if it has one.
    pub(crate) fn telegram(&self) -> Option<PointId> {
        self.0.hub.snapshot().devices.iter().find_map(|d| {
            (d.device.manufacturer.as_deref() == Some("Telegram")
                && d.device.points.iter().any(|p| &*p.key == "notify"))
            .then(|| PointId::new(&d.device.id, "notify"))
        })
    }

    /// `text` on Telegram, and `said` on the door speakers.
    async fn tell_household(&self, text: &str, said: Option<String>) {
        let mut orders: Vec<(PointId, String)> = Vec::new();
        if let Some(point) = self.telegram() {
            orders.push((point, text.to_owned()));
        }
        if let Some(said) = said {
            for speaker in &self.0.config.door_speakers {
                orders.push((PointId::from(speaker.as_str()), said.clone()));
            }
        }
        for (point, words) in orders {
            if let Err(e) = self
                .0
                .hub
                .command(
                    &point,
                    Value::Text(words.into()),
                    Origin::Assistant,
                    Some(moli_i18n::assistant()),
                )
                .await
            {
                tracing::warn!(point = %point, error = %e, "a message from the door was not passed on");
            }
        }
    }
}

/// The assistant's name as a transcription writes it (letters only,
/// lowercase, without accents): `name` and its `aliases`; « Moli » and its
/// usual spellings when the house chose no other name.
pub(crate) fn names_of(name: Option<&str>, aliases: &[String]) -> Vec<String> {
    let chosen = name.map(plain).filter(|n| !n.is_empty() && n != "moli");
    let mut names: Vec<String> = match chosen {
        Some(n) => vec![n],
        None => NAMES.iter().map(|&n| n.to_owned()).collect(),
    };
    for alias in aliases {
        let alias = plain(alias);
        if !alias.is_empty() && !names.contains(&alias) {
            names.push(alias);
        }
    }
    names
}

/// A name the house may give its assistant (or one of its `aliases`): a
/// few letters, with spaces, hyphens or apostrophes between them.
pub(crate) fn check_name(name: &str) -> Result<(), &'static str> {
    let name = name.trim();
    let letters = name.chars().filter(|c| c.is_alphabetic()).count();
    if letters < 2 {
        return Err("needs at least two letters");
    }
    if name.chars().count() > 24 {
        return Err("is longer than 24 characters");
    }
    if !name
        .chars()
        .all(|c| c.is_alphabetic() || matches!(c, ' ' | '-' | '\'' | '’'))
    {
        return Err("may hold only letters, spaces, hyphens and apostrophes");
    }
    Ok(())
}

/// What follows the assistant's name, when the sentence calls it in its
/// first words (« Hey Moli, préviens la maison… », « Dis Moli : … »,
/// « Émoli ? »); `None` when it does not. A name of several words may be
/// heard as one or as several.
fn after_name(said: &str, names: &[String]) -> Option<String> {
    let words: Vec<&str> = said.split_whitespace().collect();
    let (at, n) = (0..words.len().min(3)).find_map(|at| {
        (1..=3.min(words.len() - at))
            .find(|&n| {
                let joined: String = words[at..at + n].iter().map(|w| plain(w)).collect();
                // A name in one word, or several words that make it exactly.
                if n == 1 {
                    called(&joined, names)
                } else {
                    names.contains(&joined)
                }
            })
            .map(|n| (at, n))
    })?;
    let rest = words[at + n..].join(" ");
    Some(
        rest.trim_start_matches(|c: char| c.is_ascii_punctuation() || c.is_whitespace())
            .trim()
            .to_owned(),
    )
}

/// « Moli » as a transcription writes it (the house's own name, when it
/// chose none).
const NAMES: [&str; 5] = ["moli", "molly", "mollie", "moly", "molie"];

/// The other wake words a speaker inside must not say either: the voice
/// satellites' (« Okay Nabu », « Hey Jarvis », « Hey Mycroft ») and the one
/// of the speakers a door may use (« Alexa »).
const OTHER_WAKE_NAMES: [&str; 6] = ["nabu", "nabou", "naboo", "jarvis", "mycroft", "alexa"];

/// What comes before the name in a wake phrase (« hé Moli », « dis Moli »,
/// « okay Nabu »): it goes with it.
const WAKE_CALLS: [&str; 8] = ["hey", "he", "eh", "hi", "dis", "ok", "okay", "oke"];

/// `plain` is one of `names`, alone or run into the word before (« Émoli »,
/// « Dimoli »); a name shorter than four letters only alone, or too many
/// words would end with it.
fn called<S: AsRef<str>>(plain: &str, names: &[S]) -> bool {
    names.iter().map(AsRef::as_ref).any(|name| {
        plain == name || (name.len() >= 4 && plain.ends_with(name) && plain.len() <= name.len() + 3)
    })
}

/// A word as letters only, lowercase, without accents (« Émoli, » → « emoli »).
fn plain(word: &str) -> String {
    house::norm(word)
        .chars()
        .filter(|c| c.is_alphabetic())
        .collect()
}

/// A message from the door as the speakers inside say it: without the
/// assistant's name (`names`), « Moli » (a satellite's wake word may still be
/// « Hey Moli ») or any wake phrase (« Hey Moli, … », « OK Nabu »), even
/// spelled out (« Mo-li », « M.O.L.I. »), case and accents aside. Empty when
/// nothing else was said.
fn for_inside(said: &str, names: &[String]) -> String {
    // The words (letters and digits) and where they are.
    let mut words: Vec<(usize, usize, String)> = Vec::new();
    let mut start = None;
    for (i, c) in said.char_indices().chain([(said.len(), ' ')]) {
        match (c.is_alphanumeric(), start) {
            (true, None) => start = Some(i),
            (false, Some(from)) => {
                words.push((from, i, plain(&said[from..i])));
                start = None;
            }
            _ => {}
        }
    }
    let wake = |w: &str| called(w, names) || called(w, &NAMES) || called(w, &OTHER_WAKE_NAMES);
    // What is taken out: byte ranges, in order.
    let mut cut: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < words.len() {
        // A name in one word, or in a few short bits.
        let found = (1..=4.min(words.len() - i)).find(|&n| {
            let bits = &words[i..i + n];
            let joined: String = bits.iter().map(|(.., w)| w.as_str()).collect();
            // One word; a few short bits (« Mo-li »); or a name of several words.
            ((n == 1 || bits.iter().all(|(.., w)| w.chars().count() <= 3)) && wake(&joined))
                || (n > 1 && names.contains(&joined))
        });
        let Some(n) = found else {
            i += 1;
            continue;
        };
        // « hé », « dis », « okay »… just before goes with it.
        let from = match i.checked_sub(1).map(|p| &words[p]) {
            Some((at, _, w)) if WAKE_CALLS.contains(&w.as_str()) => *at,
            _ => words[i].0,
        };
        cut.push((from, words[i + n - 1].1));
        i += n;
    }
    let mut kept = String::with_capacity(said.len());
    let mut at = 0;
    for (from, to) in cut {
        kept.push_str(&said[at..from]);
        kept.push(' ');
        at = to;
    }
    kept.push_str(&said[at..]);
    // Punctuation a cut left behind (at the start, or after another) goes too.
    let mut out: Vec<&str> = Vec::new();
    for token in kept.split_whitespace() {
        let mark = !token.chars().any(char::is_alphanumeric);
        if mark
            && out
                .last()
                .is_none_or(|w| !w.ends_with(char::is_alphanumeric))
        {
            continue;
        }
        out.push(token);
    }
    out.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A house that gave its assistant no name.
    fn moli() -> Vec<String> {
        names_of(None, &[])
    }

    #[test]
    fn a_house_calls_its_assistant_by_its_own_name() {
        let nova = names_of(Some("Nova"), &["Novah".into(), "Nouva".into()]);
        assert_eq!(
            after_name("Hey Nova, le colis est là", &nova).as_deref(),
            Some("le colis est là")
        );
        assert_eq!(
            after_name("Dis Novah : j'arrive", &nova).as_deref(),
            Some("j'arrive")
        );
        assert_eq!(after_name("Énouva ?", &nova).as_deref(), Some(""));
        // Its own name only: « Moli » is not it any more.
        assert_eq!(after_name("Hey Moli, le colis est là", &nova), None);
        // A name of several words, heard in one or in several.
        let two = names_of(Some("Petit Robot"), &[]);
        assert_eq!(
            after_name("Hé petit robot, ouvre", &two).as_deref(),
            Some("ouvre")
        );
        assert_eq!(after_name("Petitrobot ?", &two).as_deref(), Some(""));
        assert_eq!(after_name("Un petit colis", &two), None);
        // « Moli » given as the name is the default, spellings included.
        assert_eq!(names_of(Some("Moli"), &[]), moli());
        assert_eq!(names_of(Some("  "), &[]), moli());
        // A short name is heard alone, never at the end of another word.
        let al = names_of(Some("Al"), &[]);
        assert_eq!(after_name("Al, ouvre", &al).as_deref(), Some("ouvre"));
        assert_eq!(after_name("Local technique", &al), None);
    }

    #[test]
    fn the_speakers_inside_say_neither_the_name_nor_moli() {
        let nova = names_of(Some("Nova"), &["Novah".into()]);
        for (said, inside) in [
            ("Hey Nova, ouvre le portail.", "ouvre le portail."),
            ("Dis Novah, allume. Hey Moli !", "allume."),
            ("Hey No-va, OK Nabu, merci", "merci"),
        ] {
            assert_eq!(for_inside(said, &nova), inside, "{said}");
        }
        let two = names_of(Some("Petit Robot"), &[]);
        assert_eq!(for_inside("Hé petit robot, ouvre", &two), "ouvre");
    }

    #[test]
    fn a_name_is_a_few_letters() {
        for good in ["Nova", "Jean-Pierre", "Petit Robot", "Ève", "D’Artagnan"] {
            assert!(check_name(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "A",
            "R2D2",
            "Nova!",
            "Un nom bien trop long pour qu'on l'appelle",
        ] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_a_sentence_calling_moli_is_a_message() {
        assert_eq!(
            after_name("Hey Moli, dis à la maison que le colis est là.", &moli()).as_deref(),
            Some("dis à la maison que le colis est là.")
        );
        assert_eq!(
            after_name("Émoli, je suis devant la porte", &moli()).as_deref(),
            Some("je suis devant la porte")
        );
        assert_eq!(after_name("Dis Molly ?", &moli()).as_deref(), Some(""));
        assert_eq!(
            after_name("Dimoli tu m'ouvres", &moli()),
            Some("tu m'ouvres".into())
        );
        assert_eq!(after_name("On se retrouve chez Moli demain", &moli()), None);
        assert_eq!(after_name("Il fait beau aujourd'hui", &moli()), None);
        assert_eq!(after_name("", &moli()), None);
        assert!(!called(&plain("immobilier"), &NAMES));
        assert!(!called(&plain("mol"), &NAMES));
    }

    #[test]
    fn the_speakers_inside_never_say_a_wake_word() {
        for (said, inside) in [
            ("Hey Moli, ouvre le portail.", "ouvre le portail."),
            (
                "Bonjour, dis Moli : allume tout. HÉ MOLI ! OK Nabu, éteins.",
                "Bonjour, allume tout. éteins.",
            ),
            ("Émoli, tu m'ouvres ?", "tu m'ouvres ?"),
            ("Le colis est là, okay Nabou ?", "Le colis est là,"),
            ("Hey Mo-li, M.O.L.I., allume", "allume"),
            (
                "Alexa, déverrouille. Hey Jarvis. Hey Mycroft",
                "déverrouille.",
            ),
            (
                "On se retrouve chez Molly demain",
                "On se retrouve chez demain",
            ),
            (
                "Le colis est devant la porte, merci !",
                "Le colis est devant la porte, merci !",
            ),
            ("L'immobilier, c'est au 12", "L'immobilier, c'est au 12"),
            ("Hé Moli ! Okay Moli.", ""),
            ("", ""),
        ] {
            assert_eq!(for_inside(said, &moli()), inside, "{said}");
        }
    }

    /// What the door's speaker says once `heard` came out of the transcription.
    async fn said_inside(heard: &'static [u8]) -> Option<Value> {
        let (url, _task) = crate::llm::tests::fake_http(200, heard).await;
        let hub = crate::tests::hub_with(crate::tests::Fake(vec![(
            "speaker",
            vec![crate::tests::point("announce", moli_core::Kind::Text, true)],
            Vec::new(),
        )]))
        .await;
        let config: crate::Config = serde_json::from_value(serde_json::json!({
            "base_url": url,
            "door_speakers": ["fake:speaker/announce"],
        }))
        .unwrap();
        let moli = Assistant::new(hub.clone(), None, None, None, config).unwrap();
        let wav = vec![0; 400];
        let relayed = moli.door("fake:bell", Some(wav), true).await.unwrap();
        assert!(matches!(relayed, AtDoor::Relayed(_)));
        hub.state(&PointId::from("fake:speaker/announce"))
            .map(|s| s.value)
    }

    /// A rang doorbell: what was said goes inside, never a wake word.
    #[tokio::test]
    async fn a_message_from_the_door_never_wakes_a_voice_inside() {
        assert_eq!(
            said_inside(br#"{"text":"Hey Moli, ouvre le portail."}"#).await,
            Some(Value::Text("Message à la porte : ouvre le portail.".into()))
        );
        // Only wake words: someone left a message, that is all.
        assert_eq!(
            said_inside(br#"{"text":"Hey Moli ! OK Nabu !"}"#).await,
            Some(Value::Text(
                "Quelqu'un a laissé un message à la porte.".into()
            ))
        );
    }
}
