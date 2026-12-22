//! What `home.json` asks of the Accueil, checked: the cards its `home` list
//! names, and the house's own cards (`cards`, #343). The dashboard ignores
//! what it does not know; this says so, in `moli-os check-config` and in the
//! log when the file changes, so a typo does not hide a card in silence.
//!
//! The cards are bounded and resolved here, before the dashboard sees them
//! ([`cards`]): a card shown to a guest has lost what the guest cannot see,
//! never naming it; a device the house no longer has is « unavailable ».

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use moli_core::{DeviceId, Kind};
use moli_runtime::DeviceView;
use serde_json::{Map, Value};

/// Cards in `cards`, rows in a card, items in a row, characters in a text.
pub const MAX_CARDS: usize = 12;
pub const MAX_ROWS: usize = 6;
pub const MAX_ITEMS: usize = 4;
pub const MAX_TEXT: usize = 40;

/// The Accueil's cards, as `home` names them: the `home` names of the
/// dashboard's registry (`web/src/maison/lib/accueil-cards.js`), in its order.
pub const HOME_CARDS: &[&str] = &[
    "warmth", "lights", "energy", "charts", "routines", "climate", "robot", "doorbell", "remote",
    "outdoor",
];

/// What a person's own Accueil (`people.<id>.page`) is made of: the kinds the
/// dashboard draws (`PERSON_BLOCKS`, `web/src/maison/lib/person-home.js`).
pub const PERSON_BLOCKS: &[&str] = &["buttons", "light", "lights", "climate", "warmth"];

/// The icon names the dashboard draws (`web/src/maison/lib/icons.js`).
fn icons() -> &'static HashSet<&'static str> {
    static NAMES: OnceLock<HashSet<&'static str>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let js = include_str!("../../../web/src/maison/lib/icons.js");
        let start = js.find("export const icons = {").unwrap_or(0);
        let end = start + js[start..].find("\n};").unwrap_or(0);
        js[start..end]
            .lines()
            .skip(1)
            .filter_map(|line| {
                let name = line.trim().split(':').next()?.trim().trim_matches('\'');
                (!name.is_empty()
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
                .then_some(name)
            })
            .collect()
    })
}

/// A card's `id`: lowercase letters, digits and dashes, 40 at most.
fn id_ok(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_TEXT
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The ids of the cards that will be shown (well-formed, first of a name).
fn card_ids(layout: &Value) -> HashSet<String> {
    layout
        .get("cards")
        .and_then(Value::as_array)
        .map(|cards| {
            cards
                .iter()
                .take(MAX_CARDS)
                .filter_map(|c| c.get("id")?.as_str())
                .filter(|id| id_ok(id))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// What the dashboard will leave out of `home.json`, one line each.
#[must_use]
pub fn warnings(layout: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let ids = card_ids(layout);
    match layout.get("home") {
        None => {}
        Some(Value::Array(names)) => {
            for name in names {
                match name.as_str() {
                    Some(n) if HOME_CARDS.contains(&n) => {}
                    Some(n) if n.strip_prefix("custom:").is_some_and(|id| ids.contains(id)) => {}
                    Some(n) if n.starts_with("custom:") => out.push(format!(
                        "home.json `home`: « {n} » names no card of `cards`, ignored"
                    )),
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
    card_warnings(layout.get("cards"), &mut out);
    people_warnings(layout.get("people"), &mut out);
    out
}

fn people_warnings(people: Option<&Value>, out: &mut Vec<String>) {
    let people = match people {
        None => return,
        Some(Value::Object(people)) => people,
        Some(_) => {
            out.push("home.json `people`: an object by person id is expected, ignored".into());
            return;
        }
    };
    for (id, person) in people {
        let Some(page) = person.get("page").and_then(Value::as_array) else {
            out.push(format!(
                "home.json `people.{id}`: no `page` (a list of blocks), ignored"
            ));
            continue;
        };
        for (n, block) in page.iter().enumerate() {
            let kind = block.get("kind").and_then(Value::as_str).unwrap_or("");
            if !PERSON_BLOCKS.contains(&kind) {
                out.push(format!(
                    "home.json `people.{id}.page` [{n}]: unknown kind « {kind} », ignored (known: {})",
                    PERSON_BLOCKS.join(", ")
                ));
            }
        }
    }
}

/// `home.json`'s `people` as this caller receives them: a guest reads its own
/// page only, never what the others' are made of.
pub(crate) fn people(layout: &mut Map<String, Value>, guest: Option<&str>) {
    let Some(id) = guest else { return };
    if let Some(Value::Object(people)) = layout.get_mut("people") {
        people.retain(|who, _| who == id);
    } else {
        layout.remove("people");
    }
}

fn card_warnings(cards: Option<&Value>, out: &mut Vec<String>) {
    let cards = match cards {
        None => return,
        Some(Value::Array(cards)) => cards,
        Some(_) => {
            out.push("home.json `cards`: a list of cards is expected, ignored".into());
            return;
        }
    };
    if cards.len() > MAX_CARDS {
        out.push(format!(
            "home.json `cards`: {MAX_CARDS} cards at most, the others are left out"
        ));
    }
    let mut seen = HashSet::new();
    for (n, card) in cards.iter().take(MAX_CARDS).enumerate() {
        let at = |what: &str| format!("home.json `cards` [{n}]: {what}");
        let Some(card) = card.as_object() else {
            out.push(at("not a card, ignored"));
            continue;
        };
        let id = card.get("id").and_then(Value::as_str).unwrap_or_default();
        if !id_ok(id) {
            out.push(at(
                "`id` is missing or not lowercase letters, digits and dashes (40 at most): card ignored",
            ));
            continue;
        }
        let at = |what: &str| format!("home.json card « {id} »: {what}");
        if !seen.insert(id) {
            out.push(at("a card already has this id, ignored"));
            continue;
        }
        text_warning(card, "title", &at, out);
        icon_warning(card, &at, out);
        let rows = card.get("rows").and_then(Value::as_array);
        let Some(rows) = rows else {
            out.push(at("`rows` (a list of rows) is missing: card ignored"));
            continue;
        };
        if rows.len() > MAX_ROWS {
            out.push(at(&format!(
                "{MAX_ROWS} rows at most, the others are left out"
            )));
        }
        for row in rows.iter().take(MAX_ROWS) {
            let Some(items) = row.as_array() else {
                out.push(at("a row is not a list of items, ignored"));
                continue;
            };
            if items.len() > MAX_ITEMS {
                out.push(at(&format!(
                    "{MAX_ITEMS} items a row at most, the others are left out"
                )));
            }
            for item in items.iter().take(MAX_ITEMS) {
                let Some(item) = item.as_object() else {
                    out.push(at("an item is not an object, ignored"));
                    continue;
                };
                let kinds = ["point", "device", "camera"]
                    .iter()
                    .filter(|k| item.get(**k).and_then(Value::as_str).is_some())
                    .count();
                if kinds != 1 {
                    out.push(at(
                        "an item needs one of `point`, `device` or `camera`, ignored",
                    ));
                    continue;
                }
                if let Some(point) = item.get("point").and_then(Value::as_str)
                    && !point.contains('/')
                {
                    out.push(at(&format!(
                        "« {point} » is not a point (« <device>/<key> »)"
                    )));
                }
                if item.contains_key("state") && !item.contains_key("point") {
                    out.push(at("`state` goes on a `point` item only, ignored"));
                }
                text_warning(item, "name", &at, out);
                icon_warning(item, &at, out);
            }
        }
    }
}

fn text_warning(
    object: &Map<String, Value>,
    key: &str,
    at: &dyn Fn(&str) -> String,
    out: &mut Vec<String>,
) {
    match object.get(key) {
        None | Some(Value::Null) => {}
        Some(Value::String(text)) if text.chars().count() <= MAX_TEXT => {}
        Some(Value::String(_)) => out.push(at(&format!(
            "`{key}` longer than {MAX_TEXT} characters, cut"
        ))),
        Some(_) => out.push(at(&format!("`{key}` is not a text, ignored"))),
    }
}

fn icon_warning(object: &Map<String, Value>, at: &dyn Fn(&str) -> String, out: &mut Vec<String>) {
    if let Some(icon) = object.get("icon")
        && !icon.as_str().is_some_and(|i| icons().contains(i))
    {
        out.push(at(&format!(
            "unknown icon {icon}, the default one is drawn"
        )));
    }
}

/// `home.json`'s `cards` as the dashboard of this caller receives them:
/// bounded, every item resolved against `devices` (what this caller sees).
/// For a guest, what it cannot see is gone (cameras too: a guest has no
/// image), and a card left empty with it; for anyone else, a device the
/// house does not have is marked `missing` (« unavailable »).
pub(crate) fn cards(layout: &mut Map<String, Value>, devices: &[DeviceView], guest: bool) {
    let Some(Value::Array(cards)) = layout.remove("cards") else {
        return;
    };
    let devices: HashMap<&DeviceId, &DeviceView> =
        devices.iter().map(|v| (&v.device.id, v)).collect();
    let mut seen = HashSet::new();
    let shown: Vec<Value> = cards
        .into_iter()
        .take(MAX_CARDS)
        .filter_map(|card| {
            let card = card.as_object()?;
            let id = card.get("id")?.as_str().filter(|id| id_ok(id))?.to_owned();
            if !seen.insert(id.clone()) {
                return None;
            }
            let rows: Vec<Value> = card
                .get("rows")?
                .as_array()?
                .iter()
                .take(MAX_ROWS)
                .filter_map(|row| {
                    let items: Vec<Value> = row
                        .as_array()?
                        .iter()
                        .take(MAX_ITEMS)
                        .filter_map(|item| resolve(item.as_object()?, &devices, guest))
                        .collect();
                    (!items.is_empty()).then_some(Value::Array(items))
                })
                .collect();
            if rows.is_empty() && guest {
                return None;
            }
            let mut out = Map::new();
            out.insert("id".into(), Value::String(id));
            copy_text(card, "title", &mut out);
            copy_icon(card, &mut out);
            // An agent asked that it be deleted: a person decides (never a guest).
            if !guest {
                copy_text(card, "delete_asked", &mut out);
            }
            out.insert("rows".into(), Value::Array(rows));
            Some(Value::Object(out))
        })
        .collect();
    layout.insert("cards".into(), Value::Array(shown));
}

/// One item, as the dashboard draws it; `None` when it is not one, or (for a
/// guest) when it shows what the guest does not see.
fn resolve(
    item: &Map<String, Value>,
    devices: &HashMap<&DeviceId, &DeviceView>,
    guest: bool,
) -> Option<Value> {
    let text = |key: &str| item.get(key).and_then(Value::as_str);
    let mut out = Map::new();
    let found = match (text("point"), text("device"), text("camera")) {
        (Some(point), None, None) => {
            out.insert("point".into(), Value::String(point.to_owned()));
            let found = spec(devices, point).is_some();
            // The state of what an impulse moves: a contact (or any binary
            // the item can read). Shown only when it is there to read.
            if found
                && let Some(state) = text("state")
                && spec(devices, state)
                    .is_some_and(|s| s.access.read && matches!(s.kind, Kind::Binary))
            {
                out.insert("state".into(), Value::String(state.to_owned()));
            }
            found
        }
        (None, Some(device), None) => {
            out.insert("device".into(), Value::String(device.to_owned()));
            devices.contains_key(&DeviceId::from(device))
        }
        (None, None, Some(camera)) => {
            if guest {
                return None;
            }
            out.insert("camera".into(), Value::String(camera.to_owned()));
            devices
                .get(&DeviceId::from(camera))
                .is_some_and(|v| v.camera)
        }
        _ => return None,
    };
    if !found {
        // A guest cannot tell a device it does not see from one the house
        // lost: neither is named.
        if guest {
            return None;
        }
        out.insert("missing".into(), Value::Bool(true));
    }
    copy_text(item, "name", &mut out);
    copy_icon(item, &mut out);
    Some(Value::Object(out))
}

fn spec<'a>(
    devices: &HashMap<&DeviceId, &'a DeviceView>,
    point: &str,
) -> Option<&'a moli_core::PointSpec> {
    let (device, key) = point.rsplit_once('/')?;
    devices.get(&DeviceId::from(device))?.device.point(key)
}

fn copy_text(from: &Map<String, Value>, key: &str, to: &mut Map<String, Value>) {
    if let Some(text) = from.get(key).and_then(Value::as_str) {
        let text = text.trim();
        if !text.is_empty() {
            to.insert(
                key.into(),
                Value::String(text.chars().take(MAX_TEXT).collect()),
            );
        }
    }
}

fn copy_icon(from: &Map<String, Value>, to: &mut Map<String, Value>) {
    if let Some(icon) = from.get("icon").and_then(Value::as_str)
        && icons().contains(icon)
    {
        to.insert("icon".into(), Value::String(icon.to_owned()));
    }
}

/// The icon names a card may use, sorted (for an agent composing one).
pub(crate) fn icon_names() -> Vec<&'static str> {
    let mut names: Vec<&str> = icons().iter().copied().collect();
    names.sort_unstable();
    names
}

/// Every device, point or camera a card names (its items' `point`,
/// `device`, `camera` and `state`), as written.
pub(crate) fn item_refs(card: &Value) -> Vec<String> {
    card.get("rows")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_array)
        .flatten()
        .flat_map(|item| {
            ["point", "device", "camera", "state"]
                .iter()
                .filter_map(|k| item.get(*k)?.as_str().map(str::to_owned))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// A card with only what the dashboard reads (`id`, `title`, `icon`,
/// `rows`; an item's `point`, `device`, `camera`, `state`, `name`, `icon`):
/// what an agent adds besides never swells `home.json`.
pub(crate) fn known_fields(card: &Value) -> Value {
    let keep = |from: &Value, keys: &[&str]| -> Map<String, Value> {
        keys.iter()
            .filter_map(|k| Some(((*k).to_owned(), from.get(*k)?.clone())))
            .collect()
    };
    let mut out = keep(card, &["id", "title", "icon"]);
    if let Some(rows) = card.get("rows").and_then(Value::as_array) {
        let rows: Vec<Value> = rows
            .iter()
            .map(|row| {
                Value::Array(
                    row.as_array()
                        .into_iter()
                        .flatten()
                        .map(|item| {
                            Value::Object(keep(
                                item,
                                &["point", "device", "camera", "state", "name", "icon"],
                            ))
                        })
                        .collect(),
                )
            })
            .collect();
        out.insert("rows".into(), Value::Array(rows));
    }
    Value::Object(out)
}

/// What is wrong with one card an agent wrote (`save_card`), one line each;
/// empty: it can be written as it is. The house's rules for `cards` hold,
/// with nothing left out quietly: every item needs a device of `devices`
/// (what this agent sees), a `state` a binary to read, a camera a camera,
/// and a card has at least one item.
pub(crate) fn card_errors(card: &Value, devices: &[DeviceView]) -> Vec<String> {
    let layout = serde_json::json!({ "cards": [card] });
    let mut out = Vec::new();
    card_warnings(layout.get("cards"), &mut out);
    let devices_by_id: HashMap<&DeviceId, &DeviceView> =
        devices.iter().map(|v| (&v.device.id, v)).collect();
    let id = card.get("id").and_then(Value::as_str).unwrap_or_default();
    let mut items = 0;
    for row in card
        .get("rows")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        for item in row.as_array().into_iter().flatten() {
            items += 1;
            let Some(item) = item.as_object() else {
                continue;
            };
            let Some(shown) = resolve(item, &devices_by_id, false) else {
                continue;
            };
            let what = ["point", "device", "camera"]
                .iter()
                .find_map(|k| item.get(*k).and_then(Value::as_str))
                .unwrap_or_default();
            if shown.get("missing").is_some() {
                out.push(format!("card « {id} »: « {what} » is not in the house"));
            } else if let Some(state) = item.get("state").and_then(Value::as_str)
                && shown.get("state").is_none()
            {
                out.push(format!(
                    "card « {id} »: `state` « {state} » is not a binary point to read"
                ));
            }
        }
    }
    if items == 0 && card.get("rows").is_some_and(Value::is_array) {
        out.push(format!("card « {id} »: `rows` holds no item"));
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
    fn the_names_follow_the_registry_of_the_dashboard() {
        let js = include_str!("../../../web/src/maison/lib/accueil-cards.js");
        let mut names: Vec<&str> = Vec::new();
        for line in js.lines().filter(|l| l.starts_with("registerCard(")) {
            if let Some(rest) = line.split("home: '").nth(1) {
                let name = rest.split('\'').next().unwrap_or_default();
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        assert_eq!(names, HOME_CARDS, "accueil-cards.js and HOME_CARDS");
    }

    #[test]
    fn the_person_blocks_follow_the_dashboard() {
        let js = include_str!("../../../web/src/maison/lib/person-home.js");
        let line = js
            .lines()
            .find(|l| l.starts_with("export const PERSON_BLOCKS"))
            .unwrap();
        let names: Vec<&str> = line.split('\'').skip(1).step_by(2).collect();
        assert_eq!(names, PERSON_BLOCKS, "person-home.js and PERSON_BLOCKS");
    }

    #[test]
    fn a_person_page_is_checked() {
        let page = json!([{ "kind": "buttons", "items": [] }, { "kind": "lihgt" }]);
        let said = warnings(&json!({ "people": { "alex": { "page": page }, "sam": {} } }));
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(said[0].contains("people.alex") && said[0].contains("« lihgt »"));
        assert!(said[1].contains("people.sam"));
        assert_eq!(warnings(&json!({ "people": ["alex"] })).len(), 1);
    }

    #[test]
    fn a_guest_reads_its_own_page_only() {
        let layout = json!({ "people": { "alex": { "page": [] }, "sam": { "page": [] } } });
        let mut seen = layout.as_object().unwrap().clone();
        people(&mut seen, Some("sam"));
        assert_eq!(seen["people"], json!({ "sam": { "page": [] } }));
        let mut seen = layout.as_object().unwrap().clone();
        people(&mut seen, None);
        assert_eq!(seen["people"].as_object().unwrap().len(), 2);
        let mut odd = json!({ "people": "alex" }).as_object().unwrap().clone();
        people(&mut odd, Some("sam"));
        assert!(!odd.contains_key("people"));
    }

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

    fn view(id: &str, points: &[(&str, Kind, bool)], camera: bool) -> DeviceView {
        use moli_core::{Access, Device, PointSpec, Semantic};
        DeviceView {
            device: std::sync::Arc::new(Device {
                id: DeviceId::from(id),
                instance: "x".into(),
                native_name: id.into(),
                manufacturer: None,
                model: None,
                description: None,
                native_room: None,
                members: Vec::new(),
                points: points
                    .iter()
                    .map(|(key, kind, write)| PointSpec {
                        key: (*key).into(),
                        label: (*key).into(),
                        kind: kind.clone(),
                        access: Access {
                            read: !write,
                            write: *write,
                        },
                        unit: None,
                        semantic: Semantic::Other,
                    })
                    .collect(),
            }),
            label: moli_core::Label::default(),
            online: Some(true),
            state: std::collections::BTreeMap::default(),
            camera,
            printer: false,
            live: false,
            review: false,
        }
    }

    fn house() -> Vec<DeviceView> {
        let cycle = Kind::Enum {
            values: vec!["cycle".into()],
        };
        vec![
            view("relais:garage", &[("impulse", cycle, true)], false),
            view("z2m:porte", &[("contact", Kind::Binary, false)], false),
            view("frigate:garage", &[], true),
        ]
    }

    fn entrance() -> Value {
        json!({ "cards": [{
            "id": "entrees-sorties", "title": "Entrées/Sorties", "icon": "gate",
            "rows": [
                [{ "point": "relais:garage/impulse", "name": "Garage", "state": "z2m:porte/contact" },
                 { "point": "relais:parti/impulse", "name": "Portail" }],
                [{ "camera": "frigate:garage" }]
            ]
        }]})
    }

    fn served(layout: Value, devices: &[DeviceView], guest: bool) -> Value {
        let Value::Object(mut layout) = layout else {
            unreachable!()
        };
        cards(&mut layout, devices, guest);
        layout["cards"].clone()
    }

    #[test]
    fn a_delete_request_reaches_a_person_never_a_guest() {
        let mut layout = entrance();
        layout["cards"][0]["delete_asked"] = json!("Claude");
        assert_eq!(
            served(layout.clone(), &house(), false)[0]["delete_asked"],
            "Claude"
        );
        assert!(
            served(layout, &house(), true)[0]
                .get("delete_asked")
                .is_none()
        );
    }

    #[test]
    fn an_agents_card_keeps_only_what_the_dashboard_reads() {
        let card = json!({ "id": "a", "extra": [1, 2], "rows": [[
            { "device": "z2m:x", "name": "X", "colour": "red" }]] });
        assert_eq!(
            known_fields(&card),
            json!({ "id": "a", "rows": [[{ "device": "z2m:x", "name": "X" }]] })
        );
        assert_eq!(
            item_refs(
                &json!({ "rows": [[{ "point": "a:1/x", "state": "b:2/c" }], [{ "camera": "c:3" }]] })
            ),
            ["a:1/x", "b:2/c", "c:3"]
        );
    }

    #[test]
    fn a_card_reaches_the_dashboard_resolved() {
        let cards = served(entrance(), &house(), false);
        let card = &cards[0];
        assert_eq!(card["title"], "Entrées/Sorties");
        assert_eq!(card["icon"], "gate");
        let garage = &card["rows"][0][0];
        assert_eq!(garage["state"], "z2m:porte/contact");
        assert!(garage.get("missing").is_none());
        assert_eq!(
            card["rows"][0][1]["missing"], true,
            "a device the house lost: unavailable, the page holds"
        );
        assert_eq!(card["rows"][1][0]["camera"], "frigate:garage");
    }

    #[test]
    fn a_guest_never_sees_what_it_cannot_nor_its_name() {
        // The guest sees the contact only.
        let sight: Vec<DeviceView> = house()
            .into_iter()
            .filter(|v| v.device.id == DeviceId::from("z2m:porte"))
            .collect();
        let cards = served(entrance(), &sight, true);
        assert_eq!(cards, json!([]), "nothing left: no card");
        let text = serde_json::to_string(&served(entrance(), &house(), true)).unwrap();
        assert!(!text.contains("Portail"), "an unknown device is not named");
        assert!(!text.contains("frigate"), "a guest has no camera image");
        assert!(text.contains("Garage"));
    }

    #[test]
    fn a_card_is_bounded() {
        let long = "x".repeat(100);
        let row: Vec<Value> = (0..9)
            .map(|_| json!({ "device": "z2m:porte", "name": long, "icon": "nope" }))
            .collect();
        let rows: Vec<Value> = (0..9).map(|_| Value::Array(row.clone())).collect();
        let many: Vec<Value> = (0..20)
            .map(|n| json!({ "id": format!("c{n}"), "title": long, "rows": rows }))
            .collect();
        let layout = json!({ "cards": many });
        let said = warnings(&layout);
        let cards = served(layout, &house(), false);
        assert_eq!(cards.as_array().unwrap().len(), MAX_CARDS);
        let card = &cards[0];
        assert_eq!(card["title"].as_str().unwrap().chars().count(), MAX_TEXT);
        assert_eq!(card["rows"].as_array().unwrap().len(), MAX_ROWS);
        assert_eq!(card["rows"][0].as_array().unwrap().len(), MAX_ITEMS);
        assert!(
            card["rows"][0][0].get("icon").is_none(),
            "unknown icon left out"
        );
        for what in [
            "12 cards",
            "6 rows",
            "4 items",
            "longer than 40",
            "unknown icon",
        ] {
            assert!(said.iter().any(|l| l.contains(what)), "{what}: {said:?}");
        }
    }

    #[test]
    fn a_state_must_be_a_binary_to_read() {
        let layout = json!({ "cards": [{ "id": "a", "rows": [[
            { "point": "relais:garage/impulse", "state": "relais:garage/impulse" }
        ]] }] });
        assert!(
            served(layout, &house(), false)[0]["rows"][0][0]
                .get("state")
                .is_none()
        );
    }

    #[test]
    fn malformed_cards_are_said_and_left_out() {
        let layout = json!({
            "home": ["custom:entrees", "custom:nulle-part"],
            "cards": [
                { "id": "entrees", "rows": [[{ "point": "relais:garage/impulse", "camera": "frigate:garage" }]] },
                { "id": "entrees", "rows": [] },
                { "id": "Pas Bon", "rows": [] },
                { "id": "sans-lignes" }
            ]
        });
        let said = warnings(&layout);
        for what in [
            "« custom:nulle-part »",
            "one of `point`",
            "already has this id",
            "`id` is missing",
            "`rows`",
        ] {
            assert!(said.iter().any(|l| l.contains(what)), "{what}: {said:?}");
        }
        assert!(!said.iter().any(|l| l.contains("« custom:entrees »")));
        let cards = served(layout, &house(), false);
        assert_eq!(cards.as_array().unwrap().len(), 1, "{cards}");
    }

    #[test]
    fn the_dashboard_icons_are_known() {
        for name in ["gate", "power", "garage", "cctv", "light"] {
            assert!(icons().contains(name), "{name}");
        }
        assert!(icons().len() > 100);
    }
}
