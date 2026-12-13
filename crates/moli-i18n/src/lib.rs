//! The house's words in its language.
//!
//! A house speaks one language (`[server] language`, or the one chosen at
//! the installation): its errors, notices and assistant use it, and so does
//! the dashboard. The words live in `locales/<language>/<area>.json`, flat
//! keys prefixed by their area (`automatismes.held`), `{name}` for
//! parameters, `_one` / `_other` suffixes for plurals. They are embedded at
//! build time.
//!
//! The house also names its assistant (`[assistant] name`, « Moli » by
//! default): every word that speaks of it says `{assistant}`, filled here
//! for all of them, so no caller has to pass it.
//!
//! A missing word falls back to French, then to its key: visible, so found.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::{OnceLock, RwLock};

include!(concat!(env!("OUT_DIR"), "/catalogues.rs"));

/// The language every word falls back to.
pub const FALLBACK: &str = "fr";

type Words = HashMap<String, String>;

/// One language's words, parsed the first time they are asked for: a house
/// that speaks French never holds the English catalogue in memory.
fn words(language: &str) -> Option<&'static Words> {
    static PARSED: OnceLock<HashMap<&'static str, OnceLock<Words>>> = OnceLock::new();
    let parsed = PARSED.get_or_init(|| {
        CATALOGUES
            .iter()
            .map(|(lang, _)| (*lang, OnceLock::new()))
            .collect()
    });
    let (lang, slot) = parsed.get_key_value(language)?;
    Some(slot.get_or_init(|| {
        let mut all = Words::new();
        for (l, json) in CATALOGUES {
            // A catalogue that does not parse is a build mistake: its words
            // fall back, and the check script names the file.
            if l == lang
                && let Ok(words) = serde_json::from_str::<Words>(json)
            {
                all.extend(words);
            }
        }
        all.shrink_to_fit();
        all
    }))
}

fn current() -> &'static RwLock<String> {
    static LANGUAGE: OnceLock<RwLock<String>> = OnceLock::new();
    LANGUAGE.get_or_init(|| RwLock::new(FALLBACK.to_owned()))
}

/// The languages Moli speaks (those with a catalogue).
#[must_use]
pub fn languages() -> Vec<&'static str> {
    let mut list: Vec<&'static str> = CATALOGUES.iter().map(|(lang, _)| *lang).collect();
    list.sort_unstable();
    list.dedup();
    list
}

/// The house's language, from now on. An unknown one is refused: the
/// house keeps speaking the one it had.
pub fn set_language(language: &str) -> bool {
    let language = language.trim().to_ascii_lowercase();
    if !CATALOGUES.iter().any(|(lang, _)| *lang == language) {
        return false;
    }
    *current()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = language;
    true
}

/// The house's language.
#[must_use]
pub fn language() -> String {
    current()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// The assistant's name when the house gives it none.
pub const DEFAULT_ASSISTANT: &str = "Moli";

fn assistant_name() -> &'static RwLock<String> {
    static NAME: OnceLock<RwLock<String>> = OnceLock::new();
    NAME.get_or_init(|| RwLock::new(DEFAULT_ASSISTANT.to_owned()))
}

/// The house's assistant is called `name` from now on (`{assistant}` in
/// every word). An empty name brings back the default.
pub fn set_assistant(name: &str) {
    let name = name.trim();
    *assistant_name()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = if name.is_empty() {
        DEFAULT_ASSISTANT.to_owned()
    } else {
        name.to_owned()
    };
}

/// The house's assistant's name (« Moli » unless the house chose another).
#[must_use]
pub fn assistant() -> String {
    assistant_name()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// The word for `key` in the house's language.
#[must_use]
pub fn tr(key: &str) -> String {
    trf(key, &[])
}

/// The word for `key`, `{name}` replaced by each argument; `count` chooses
/// between `key_one` and `key_other` when they exist.
#[must_use]
pub fn trf(key: &str, args: &[(&str, &dyn Display)]) -> String {
    let language = language();
    let in_language = |k: &str| words(&language).and_then(|w| w.get(k));
    let in_fallback = |k: &str| words(FALLBACK).and_then(|w| w.get(k));
    let found = pick(&language, key, args, &in_language)
        .or_else(|| pick(FALLBACK, key, args, &in_fallback));
    found.map_or_else(
        || key.to_owned(),
        |template| render_named(template, args, &assistant()),
    )
}

/// The template for `key` among the words `get` knows: the plural form for
/// `count` first (`_one` or `_other`, by the language's rule), else `key`.
fn pick<'a>(
    language: &str,
    key: &str,
    args: &[(&str, &dyn Display)],
    get: &dyn Fn(&str) -> Option<&'a String>,
) -> Option<&'a String> {
    let count = args
        .iter()
        .find(|(name, _)| *name == "count")
        .and_then(|(_, v)| v.to_string().parse::<f64>().ok());
    count
        .map(|n| {
            if singular(language, n) {
                "_one"
            } else {
                "_other"
            }
        })
        .and_then(|suffix| get(&format!("{key}{suffix}")))
        .or_else(|| get(key))
}

/// The language's own rule: in French 0 and 1 are singular (« 0 appareil »),
/// in English only 1.
fn singular(language: &str, n: f64) -> bool {
    match language {
        "fr" => n.abs() < 2.0,
        _ => (n - 1.0).abs() < f64::EPSILON,
    }
}

/// `{name}` replaced by each argument, then `{assistant}` by the house's
/// assistant's name (unless an argument already gave it).
fn render_named(template: &str, args: &[(&str, &dyn Display)], assistant: &str) -> String {
    let text = render(template, args);
    if args.iter().any(|(name, _)| *name == "assistant") {
        text
    } else {
        text.replace("{assistant}", assistant)
    }
}

/// `{name}` replaced by each argument.
fn render(template: &str, args: &[(&str, &dyn Display)]) -> String {
    let mut text = template.to_owned();
    for (name, value) in args {
        text = text.replace(&format!("{{{name}}}"), &value.to_string());
    }
    text
}

/// `tr!("area.key")` or `tr!("area.key", name = value, …)`.
#[macro_export]
macro_rules! tr {
    ($key:expr) => {
        $crate::tr($key)
    };
    ($key:expr, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::trf($key, &[$((stringify!($name), &$value as &dyn ::std::fmt::Display)),+])
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_word_shows_its_key_and_languages_are_checked() {
        assert!(languages().contains(&"fr"));
        assert_eq!(tr("absent.key"), "absent.key");
        assert_eq!(tr!("absent.key", name = "Sam"), "absent.key");
        assert!(!set_language("xx"), "an unknown language is refused");
        assert_eq!(language(), "fr");
    }

    #[test]
    fn the_assistant_is_called_by_the_houses_name() {
        let none: [(&str, &dyn Display); 0] = [];
        assert_eq!(
            render_named("Demande à {assistant}…", &none, "Nova"),
            "Demande à Nova…"
        );
        // A caller that names it on purpose wins.
        let given: [(&str, &dyn Display); 1] = [("assistant", &"Moli")];
        assert_eq!(
            render_named("Tu es {assistant}.", &given, "Nova"),
            "Tu es Moli."
        );
        // Without a name chosen, the words are those they always were.
        assert_eq!(
            render_named("Parler à {assistant}", &none, DEFAULT_ASSISTANT),
            "Parler à Moli"
        );
    }

    #[test]
    fn plurals_and_parameters() {
        let words: Words = [
            ("salut", "Bonjour {name}"),
            ("appareils_one", "{count} appareil"),
            ("appareils_other", "{count} appareils"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        let get = |k: &str| words.get(k);
        let one: [(&str, &dyn Display); 1] = [("count", &1)];
        let three: [(&str, &dyn Display); 1] = [("count", &3)];
        let sam: [(&str, &dyn Display); 1] = [("name", &"Sam")];
        let zero: [(&str, &dyn Display); 1] = [("count", &0)];
        assert_eq!(
            render(pick("fr", "appareils", &zero, &get).unwrap(), &zero),
            "0 appareil",
            "French: zero is singular"
        );
        assert_eq!(
            pick("en", "appareils", &zero, &get).unwrap(),
            "{count} appareils",
            "English: zero is plural"
        );
        assert_eq!(
            render(pick("fr", "appareils", &one, &get).unwrap(), &one),
            "1 appareil"
        );
        assert_eq!(
            render(pick("fr", "appareils", &three, &get).unwrap(), &three),
            "3 appareils"
        );
        assert_eq!(
            render(pick("fr", "salut", &sam, &get).unwrap(), &sam),
            "Bonjour Sam"
        );
        assert!(pick("fr", "absent", &sam, &get).is_none());
    }
}
