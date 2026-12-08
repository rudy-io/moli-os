//! What `home.json` asks of the Accueil, checked: the cards its `home` list
//! names. The dashboard ignores what it does not know; this says so, at
//! start, in `moli-os check-config`, and when the file changes, so a typo
//! does not hide a card in silence.

use std::sync::Mutex;

use serde_json::Value;

/// The Accueil's cards, as `home` names them (`web/src/maison/lib/home-cards.js`).
pub const HOME_CARDS: &[&str] = &[
    "lights", "energy", "charts", "routines", "climate", "robot", "doorbell", "remote", "outdoor",
];

/// What the dashboard will leave out of `home.json`, one line each.
#[must_use]
pub fn warnings(layout: &Value) -> Vec<String> {
    let mut out = Vec::new();
    match layout.get("home") {
        None => {}
        Some(Value::Array(names)) => {
            for name in names {
                match name.as_str() {
                    Some(n) if HOME_CARDS.contains(&n) => {}
                    Some(n) => out.push(format!(
                        "home.json `home`: unknown card « {n} », ignored (known: {})",
                        HOME_CARDS.join(", ")
                    )),
                    None => out.push(format!(
                        "home.json `home`: {name} is not a card name, ignored"
                    )),
                }
            }
        }
        Some(_) => out.push("home.json `home`: a list of card names is expected, ignored".into()),
    }
    out
}

/// Logs [`warnings`] once per content of the file (every page reads it).
pub(crate) fn log_once(layout: &Value) {
    static LAST: Mutex<Option<u64>> = Mutex::new(None);
    let lines = warnings(layout);
    let digest = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        lines.hash(&mut h);
        h.finish()
    };
    let mut last = LAST
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if *last == Some(digest) {
        return;
    }
    *last = Some(digest);
    for line in lines {
        tracing::warn!("{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn without_a_list_nothing_is_said() {
        assert!(warnings(&json!({ "favorites": {} })).is_empty());
        assert!(warnings(&json!({ "home": ["lights", "energy", "outdoor"] })).is_empty());
    }

    #[test]
    fn a_typo_or_a_wrong_shape_is_said() {
        let said = warnings(&json!({ "home": ["energy", "lumieres", 3] }));
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(said[0].contains("« lumieres »") && said[0].contains("lights"));
        assert!(said[1].contains('3'));
        assert_eq!(warnings(&json!({ "home": "energy" })).len(), 1);
    }

    #[test]
    fn the_dashboard_knows_the_same_cards() {
        let js = include_str!("../../../web/src/maison/lib/home-cards.js");
        let start = js.find("export const HOME_CARDS").unwrap();
        let line = &js[start..start + js[start..].find("];").unwrap()];
        for name in HOME_CARDS {
            assert!(
                line.contains(&format!("'{name}'")),
                "{name} in home-cards.js"
            );
        }
        assert_eq!(line.matches('\'').count(), HOME_CARDS.len() * 2);
    }
}
