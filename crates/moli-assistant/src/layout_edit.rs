//! Edits of `home.json` that the conversation proposes (hide a device, rename
//! a room) once a person has confirmed them. The file is the family's: what
//! the edit does not touch stays as it was (unknown keys included), and it is
//! written whole then swapped in, so the dashboard that watches it never reads
//! half a file. A file that is not valid JSON is never overwritten.

use std::io::{Error, ErrorKind, Result};
use std::path::Path;

use serde_json::{Value as Json, json};

use crate::house::norm;

fn read(path: &Path) -> Result<Json> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| {
            Error::new(
                ErrorKind::InvalidData,
                format!("home.json is not valid JSON: {e}"),
            )
        }),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(e),
    }
}

/// One edit at a time: two confirmations at once would otherwise read the same
/// file and one of the two changes would be lost.
static EDITING: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn write(path: &Path, document: &Json) -> Result<()> {
    use std::io::Write as _;
    let temp = path.with_extension("json.tmp");
    let mut file = std::fs::File::create(&temp)?;
    file.write_all(&serde_json::to_vec_pretty(document)?)?;
    file.sync_all()?; // on disk before it replaces the file: a power cut leaves the old one or the new one
    std::fs::rename(&temp, path)
}

/// The house's position, as a person chose it (`location` in `home.json`): it
/// wins over `moli.toml` at start.
#[must_use]
pub fn saved_place(path: &Path) -> Option<crate::places::Place> {
    let document = read(path).ok()?;
    let at = document.get("location")?;
    let (latitude, longitude) = (at["latitude"].as_f64()?, at["longitude"].as_f64()?);
    ((-90.0..=90.0).contains(&latitude) && (-180.0..=180.0).contains(&longitude)).then(|| {
        crate::places::Place {
            label: at["place"].as_str().unwrap_or_default().to_owned(),
            latitude,
            longitude,
        }
    })
}

/// Keeps the house's position, or forgets it (`None`: `moli.toml` speaks again).
pub(crate) fn set_location(path: &Path, place: Option<&crate::places::Place>) -> Result<()> {
    let _one_at_a_time = EDITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut document = read(path)?;
    let root = document
        .as_object_mut()
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "home.json is not an object"))?;
    match place {
        Some(p) => {
            root.insert(
                "location".into(),
                json!({ "place": p.label, "latitude": p.latitude, "longitude": p.longitude }),
            );
        }
        None => {
            root.remove("location");
        }
    }
    write(path, &document)
}

/// Hides a device from the dashboard and from the model, or shows it again.
pub fn set_hidden(path: &Path, device: &str, hidden: bool) -> Result<()> {
    let _one_at_a_time = EDITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut document = read(path)?;
    let root = document
        .as_object_mut()
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "home.json is not an object"))?;
    let list = root.entry("hidden").or_insert_with(|| json!([]));
    let list = list
        .as_array_mut()
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "`hidden` is not a list"))?;
    list.retain(|h| h.as_str() != Some(device));
    if hidden {
        list.push(json!(device));
    }
    write(path, &document)
}

/// Turns one brick of the dashboard on or off for the whole house: the ids
/// switched off are listed in `bricks.off`. Only the dashboard reads it; the
/// drivers behind a brick keep running.
pub fn set_brick(path: &Path, brick: &str, on: bool) -> Result<()> {
    let _one_at_a_time = EDITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut document = read(path)?;
    let root = document
        .as_object_mut()
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "home.json is not an object"))?;
    let bricks = root.entry("bricks").or_insert_with(|| json!({}));
    let bricks = bricks
        .as_object_mut()
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "`bricks` is not an object"))?;
    let off = bricks.entry("off").or_insert_with(|| json!([]));
    let off = off
        .as_array_mut()
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "`bricks.off` is not a list"))?;
    off.retain(|b| b.as_str() != Some(brick));
    if !on {
        off.push(json!(brick));
    }
    write(path, &document)
}

/// The Accueil's list (`home`) before and after a person's change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeList {
    /// `None`: the file had no list (the Accueil shows every card).
    pub before: Option<Vec<String>>,
    /// `None`: still no list (adding a card that is already shown).
    pub after: Option<Vec<String>>,
}

/// Puts a card on the Accueil (`on`, at the end of `home`) or takes it off
/// (it stays in `cards`), for the whole house. `known` are the Accueil's own
/// cards; `custom:<id>` names one of the house's `cards`. Without a list,
/// adding changes nothing (the card is shown already) and removing writes
/// one: the Accueil as it was, without that card. `Ok(None)`: a name the
/// Accueil does not know; nothing is written.
pub fn set_home_card(
    path: &Path,
    name: &str,
    on: bool,
    known: &[&str],
) -> Result<Option<HomeList>> {
    let _one_at_a_time = EDITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut document = read(path)?;
    let root = document
        .as_object_mut()
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "home.json is not an object"))?;
    let ids: Vec<String> = root
        .get("cards")
        .and_then(Json::as_array)
        .map(|cards| {
            cards
                .iter()
                .filter_map(|c| c.get("id")?.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let is_known = |n: &str| {
        known.contains(&n)
            || n.strip_prefix("custom:")
                .is_some_and(|id| ids.iter().any(|i| i == id))
    };
    if !is_known(name) {
        return Ok(None);
    }
    let before: Option<Vec<String>> = root.get("home").and_then(Json::as_array).map(|list| {
        let mut seen: Vec<String> = Vec::new();
        for n in list.iter().filter_map(Json::as_str) {
            if is_known(n) && !seen.iter().any(|s| s == n) {
                seen.push(n.to_owned());
            }
        }
        seen
    });
    let after = match (before.clone(), on) {
        (None, true) => None,
        (None, false) => Some(
            ids.iter()
                .map(|id| format!("custom:{id}"))
                .chain(known.iter().map(|n| (*n).to_owned()))
                .filter(|n| n != name)
                .collect(),
        ),
        (Some(mut list), true) => {
            if !list.iter().any(|n| n == name) {
                list.push(name.to_owned());
            }
            Some(list)
        }
        (Some(list), false) => Some(list.into_iter().filter(|n| n != name).collect()),
    };
    if after != before
        && let Some(list) = &after
    {
        root.insert("home".into(), json!(list));
        write(path, &document)?;
    }
    Ok(Some(HomeList { before, after }))
}

/// What [`save_custom_card`] did with one of the house's cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SavedCard {
    /// A card of this id was there: replaced where it stood. It never stays
    /// on the Accueil: `taken_off` when it was there and left it (a person
    /// puts it back, having seen what the agent wrote).
    Replaced { taken_off: bool },
    /// A new card, at the end of `cards`: never on the Accueil, a person puts
    /// it there.
    Added,
    /// `cards` already holds `max` cards: nothing written.
    Full,
}

/// Writes one of the house's cards (`cards`, #343) as an agent made it:
/// replaced where it stood when its `id` is there, else added at the end.
/// What an agent wrote never reaches the Accueil by itself: a new card is
/// not on it, and a card replaced while on it leaves it. Without a `home`
/// list (every card shown), one is written first, the Accueil as it was
/// (`known`: the Accueil's own cards), without this card. The card is
/// written as given: the caller checked it.
pub fn save_custom_card(path: &Path, card: &Json, max: usize, known: &[&str]) -> Result<SavedCard> {
    let id = card
        .get("id")
        .and_then(Json::as_str)
        .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "a card needs an `id`"))?
        .to_owned();
    let _one_at_a_time = EDITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut document = read(path)?;
    let root = document
        .as_object_mut()
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "home.json is not an object"))?;
    let cards = root.entry("cards").or_insert_with(|| json!([]));
    let cards = cards
        .as_array_mut()
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "`cards` is not a list"))?;
    let ids: Vec<String> = cards
        .iter()
        .filter_map(|c| c.get("id")?.as_str().map(str::to_owned))
        .collect();
    let saved = if ids.contains(&id) {
        if let Some(old) = cards
            .iter_mut()
            .find(|c| c.get("id").and_then(Json::as_str) == Some(id.as_str()))
        {
            *old = card.clone();
        }
        SavedCard::Replaced {
            taken_off: off_the_accueil(root, &ids, &id, known),
        }
    } else {
        if cards.len() >= max {
            return Ok(SavedCard::Full);
        }
        cards.push(card.clone());
        off_the_accueil(root, &ids, &id, known);
        SavedCard::Added
    };
    write(path, &document)?;
    Ok(saved)
}

/// `custom:<id>` out of the Accueil's list, written first when there is none
/// (the Accueil as it was: the house's cards `ids`, then `known`). A name left
/// in the list without its card (an edit by hand) goes too: a new card of that
/// id must not appear by itself. Whether the card was on the Accueil.
fn off_the_accueil(
    root: &mut serde_json::Map<String, Json>,
    ids: &[String],
    id: &str,
    known: &[&str],
) -> bool {
    let name = format!("custom:{id}");
    if !root.get("home").is_some_and(Json::is_array) {
        let list: Vec<String> = ids
            .iter()
            .map(|i| format!("custom:{i}"))
            .chain(known.iter().map(|n| (*n).to_owned()))
            .collect();
        root.insert("home".into(), json!(list));
    }
    let Some(list) = root.get_mut("home").and_then(Json::as_array_mut) else {
        return false;
    };
    let before = list.len();
    list.retain(|n| n.as_str() != Some(name.as_str()));
    list.len() != before
}

/// An agent asks that one of the house's cards be deleted (`by`: who asks,
/// kept on the card as `delete_asked` until a person deletes or keeps it),
/// or a person keeps it (`None`: the request is gone). `Ok(None)`: no card of
/// this id, nothing written; `Ok(Some(asked))`: who had asked before (`None`
/// when nobody had). A request already there is left as it is.
pub fn ask_delete_custom_card(
    path: &Path,
    id: &str,
    by: Option<&str>,
) -> Result<Option<Option<String>>> {
    let _one_at_a_time = EDITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut document = read(path)?;
    let Some(card) = document
        .get_mut("cards")
        .and_then(Json::as_array_mut)
        .and_then(|cards| {
            cards
                .iter_mut()
                .find(|c| c.get("id").and_then(Json::as_str) == Some(id))
        })
        .and_then(Json::as_object_mut)
    else {
        return Ok(None);
    };
    let before = card
        .get("delete_asked")
        .and_then(Json::as_str)
        .map(str::to_owned);
    match (by, &before) {
        (Some(_), Some(_)) | (None, None) => return Ok(Some(before)),
        (Some(by), None) => {
            card.insert("delete_asked".into(), json!(by));
        }
        (None, Some(_)) => {
            card.remove("delete_asked");
        }
    }
    write(path, &document)?;
    Ok(Some(before))
}

/// Takes one of the house's cards away: out of `cards`, and its name out of
/// the Accueil's list. `Ok(None)`: no card of this id, nothing written;
/// `Ok(Some(card))`: the card that was there.
pub fn delete_custom_card(path: &Path, id: &str) -> Result<Option<Json>> {
    let _one_at_a_time = EDITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut document = read(path)?;
    let root = document
        .as_object_mut()
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "home.json is not an object"))?;
    let Some(cards) = root.get_mut("cards").and_then(Json::as_array_mut) else {
        return Ok(None);
    };
    let Some(at) = cards
        .iter()
        .position(|c| c.get("id").and_then(Json::as_str) == Some(id))
    else {
        return Ok(None);
    };
    let gone = cards.remove(at);
    let name = format!("custom:{id}");
    if let Some(list) = root.get_mut("home").and_then(Json::as_array_mut) {
        list.retain(|n| n.as_str() != Some(name.as_str()));
    }
    write(path, &document)?;
    Ok(Some(gone))
}

/// Renames a room, the old name kept as an alias (so labels and devices that
/// still say the old name keep resolving to the room). A room the file does
/// not list yet (the devices name it) is added.
pub(crate) fn rename_room(path: &Path, from: &str, to: &str) -> Result<()> {
    let _one_at_a_time = EDITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut document = read(path)?;
    let root = document
        .as_object_mut()
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "home.json is not an object"))?;
    let rooms = root.entry("rooms").or_insert_with(|| json!([]));
    let rooms = rooms
        .as_array_mut()
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "`rooms` is not a list"))?;
    let names = |room: &Json| -> Vec<String> {
        std::iter::once(&room["name"])
            .chain(room["aliases"].as_array().into_iter().flatten())
            .filter_map(|n| n.as_str().map(norm))
            .collect()
    };
    let (from_key, to_key) = (norm(from), norm(to));
    let index = rooms.iter().position(|r| names(r).contains(&from_key));
    let taken = rooms
        .iter()
        .enumerate()
        .any(|(i, r)| Some(i) != index && names(r).contains(&to_key));
    if taken {
        return Err(Error::new(
            ErrorKind::AlreadyExists,
            "a room already has that name",
        ));
    }
    match index {
        Some(i) => {
            let entry = &mut rooms[i];
            let old = entry["name"].as_str().unwrap_or(from).to_owned();
            entry["name"] = json!(to);
            let aliases = entry
                .as_object_mut()
                .ok_or_else(|| Error::new(ErrorKind::InvalidData, "a room is not an object"))?
                .entry("aliases")
                .or_insert_with(|| json!([]));
            if let Some(aliases) = aliases.as_array_mut() {
                aliases.retain(|a| a.as_str().map(norm).as_ref() != Some(&to_key));
                if norm(&old) != to_key
                    && !aliases
                        .iter()
                        .any(|a| a.as_str().map(norm) == Some(norm(&old)))
                {
                    aliases.push(json!(old));
                }
            }
        }
        None => rooms.push(json!({ "name": to, "aliases": [from] })),
    }
    write(path, &document)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::house::Layout;

    fn file(content: Option<&str>) -> std::path::PathBuf {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "moli-layout-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("home.json");
        if let Some(content) = content {
            std::fs::write(&path, content).unwrap();
        }
        path
    }

    fn json_of(path: &Path) -> Json {
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    #[test]
    fn the_location_is_kept_in_the_file_and_read_back_and_the_rest_stays() {
        let path = file(Some(r#"{"title":"Chez nous","hidden":["a:1"]}"#));
        assert_eq!(saved_place(&path), None);
        let place = crate::places::Place {
            label: "Lyon (Auvergne-Rhône-Alpes, France)".into(),
            latitude: 45.76,
            longitude: 4.84,
        };
        set_location(&path, Some(&place)).unwrap();
        assert_eq!(saved_place(&path), Some(place.clone()));
        let doc = json_of(&path);
        assert_eq!(doc["title"], "Chez nous");
        assert_eq!(doc["hidden"], json!(["a:1"]));
        assert_eq!(
            doc["location"]["place"],
            "Lyon (Auvergne-Rhône-Alpes, France)"
        );
        set_location(&path, None).unwrap();
        assert_eq!(saved_place(&path), None);
        assert!(json_of(&path).get("location").is_none());
    }

    #[test]
    fn a_location_out_of_the_earth_is_not_read_back() {
        let path = file(Some(
            r#"{"location":{"place":"X","latitude":120.0,"longitude":4.0}}"#,
        ));
        assert_eq!(saved_place(&path), None);
        let path = file(Some("not json"));
        assert_eq!(saved_place(&path), None);
    }

    #[test]
    fn a_device_is_hidden_and_shown_again_and_the_rest_of_the_file_stays() {
        let path = file(Some(
            r#"{"title":"Chez nous","rooms":[{"name":"Salon"}],"hidden":["a:1"],"other":{"x":1}}"#,
        ));
        set_hidden(&path, "b:2", true).unwrap();
        assert_eq!(json_of(&path)["hidden"], json!(["a:1", "b:2"]));
        set_hidden(&path, "b:2", true).unwrap();
        assert_eq!(json_of(&path)["hidden"], json!(["a:1", "b:2"]), "no twice");
        set_hidden(&path, "a:1", false).unwrap();
        let doc = json_of(&path);
        assert_eq!(doc["hidden"], json!(["b:2"]));
        assert_eq!(doc["title"], "Chez nous");
        assert_eq!(
            doc["other"],
            json!({ "x": 1 }),
            "keys the edit does not know stay"
        );
        assert_eq!(doc["rooms"], json!([{ "name": "Salon" }]));
        assert!(
            !path.with_extension("json.tmp").exists(),
            "nothing left behind"
        );
    }

    #[test]
    fn a_brick_is_switched_off_and_on_again_without_touching_the_rest() {
        let path = file(Some(r#"{"title":"Chez nous","bricks":{"order":["a"]}}"#));
        set_brick(&path, "plan", false).unwrap();
        set_brick(&path, "plan", false).unwrap();
        set_brick(&path, "voix", false).unwrap();
        let doc = json_of(&path);
        assert_eq!(doc["bricks"]["off"], json!(["plan", "voix"]), "no twice");
        assert_eq!(
            doc["bricks"]["order"],
            json!(["a"]),
            "keys the edit does not know stay"
        );
        set_brick(&path, "plan", true).unwrap();
        let doc = json_of(&path);
        assert_eq!(doc["bricks"]["off"], json!(["voix"]));
        assert_eq!(doc["title"], "Chez nous");
    }

    #[test]
    fn two_edits_at_once_both_land_and_the_file_stays_valid() {
        let path = file(Some("{}"));
        let threads: Vec<_> = (0..12)
            .map(|i| {
                let path = path.clone();
                std::thread::spawn(move || set_hidden(&path, &format!("a:{i}"), true).unwrap())
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(json_of(&path)["hidden"].as_array().unwrap().len(), 12);
    }

    #[test]
    fn hiding_works_without_a_file_yet() {
        let path = file(None);
        set_hidden(&path, "a:1", true).unwrap();
        assert_eq!(json_of(&path), json!({ "hidden": ["a:1"] }));
    }

    #[test]
    fn a_room_is_renamed_and_keeps_its_old_name_as_an_alias() {
        let path = file(Some(
            r#"{"rooms":[{"name":"Salon","aliases":["Séjour d'été"]},{"name":"Cuisine"}]}"#,
        ));
        rename_room(&path, "salon", "Séjour").unwrap();
        let doc = json_of(&path);
        assert_eq!(doc["rooms"][0]["name"], "Séjour");
        assert_eq!(doc["rooms"][0]["aliases"], json!(["Séjour d'été", "Salon"]));
        assert_eq!(doc["rooms"][1], json!({ "name": "Cuisine" }));
    }

    #[test]
    fn a_room_the_file_does_not_list_is_added_with_the_old_name_as_alias() {
        let path = file(Some(r#"{"rooms":[{"name":"Cuisine"}]}"#));
        rename_room(&path, "Salon", "Séjour").unwrap();
        assert_eq!(
            json_of(&path)["rooms"][1],
            json!({ "name": "Séjour", "aliases": ["Salon"] })
        );
    }

    #[test]
    fn the_new_name_of_another_room_is_refused_and_the_file_is_untouched() {
        let content = r#"{"rooms":[{"name":"Salon"},{"name":"Cuisine"}]}"#;
        let path = file(Some(content));
        let e = rename_room(&path, "Salon", "cuisine").unwrap_err();
        assert_eq!(e.kind(), ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), content);
    }

    #[test]
    fn a_card_goes_on_and_off_the_accueil_and_the_rest_of_the_file_stays() {
        const KNOWN: &[&str] = &["warmth", "lights", "energy"];
        let path = file(Some(
            r#"{"title":"Chez nous","cards":[{"id":"portail","title":"Entrées"}]}"#,
        ));
        // No list: adding changes nothing, the card is shown already.
        let added = set_home_card(&path, "custom:portail", true, KNOWN)
            .unwrap()
            .unwrap();
        assert_eq!((added.before, added.after), (None, None));
        assert!(json_of(&path).get("home").is_none());
        // Removing writes the Accueil as it was, without the card.
        let removed = set_home_card(&path, "lights", false, KNOWN)
            .unwrap()
            .unwrap();
        assert_eq!(removed.before, None);
        let written = json_of(&path);
        assert_eq!(
            written["home"],
            json!(["custom:portail", "warmth", "energy"])
        );
        assert_eq!(written["title"], "Chez nous");
        assert_eq!(written["cards"][0]["title"], "Entrées");
        // Back at the end of the list.
        let back = set_home_card(&path, "lights", true, KNOWN)
            .unwrap()
            .unwrap();
        assert_eq!(
            back.after,
            Some(vec![
                "custom:portail".into(),
                "warmth".into(),
                "energy".into(),
                "lights".into()
            ])
        );
        // A name the Accueil does not know: nothing written.
        let before = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            set_home_card(&path, "custom:absente", true, KNOWN).unwrap(),
            None
        );
        assert_eq!(
            set_home_card(&path, "inconnue", false, KNOWN).unwrap(),
            None
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    }

    #[test]
    fn an_agents_new_card_never_reaches_the_accueil_by_itself() {
        const KNOWN: &[&str] = &["warmth", "lights"];
        let path = file(Some(
            r#"{"title":"Chez nous","cards":[{"id":"portail","rows":[]}]}"#,
        ));
        let card = json!({ "id": "garage", "title": "Garage", "rows": [[{ "device": "a:1" }]] });
        assert_eq!(
            save_custom_card(&path, &card, 12, KNOWN).unwrap(),
            SavedCard::Added
        );
        let written = json_of(&path);
        // No list before: the Accueil as it was is written, without the new card.
        assert_eq!(
            written["home"],
            json!(["custom:portail", "warmth", "lights"])
        );
        assert_eq!(written["cards"][1], card);
        assert_eq!(written["title"], "Chez nous");

        // A person put it on the Accueil; replaced by an agent, it stays
        // where it stood in `cards` but leaves the Accueil.
        set_home_card(&path, "custom:garage", true, KNOWN).unwrap();
        let again = json!({ "id": "garage", "title": "Atelier", "rows": [] });
        assert_eq!(
            save_custom_card(&path, &again, 12, KNOWN).unwrap(),
            SavedCard::Replaced { taken_off: true }
        );
        let written = json_of(&path);
        assert_eq!(written["cards"][1], again);
        assert_eq!(written["cards"].as_array().unwrap().len(), 2);
        assert_eq!(
            written["home"],
            json!(["custom:portail", "warmth", "lights"])
        );
        // Replaced again while off the Accueil: nothing to take off.
        assert_eq!(
            save_custom_card(&path, &again, 12, KNOWN).unwrap(),
            SavedCard::Replaced { taken_off: false }
        );
    }

    #[test]
    fn a_card_replaced_without_a_list_leaves_the_accueil_the_rest_stays() {
        let path = file(Some(
            r#"{"cards":[{"id":"a","rows":[]},{"id":"b","rows":[]}]}"#,
        ));
        let a = json!({ "id": "a", "title": "Portail", "rows": [] });
        assert_eq!(
            save_custom_card(&path, &a, 12, &["lights"]).unwrap(),
            SavedCard::Replaced { taken_off: true }
        );
        assert_eq!(json_of(&path)["home"], json!(["custom:b", "lights"]));
    }

    #[test]
    fn a_name_left_in_the_list_does_not_show_a_new_card_of_that_id() {
        let path = file(Some(r#"{"home":["lights","custom:vieille"],"cards":[]}"#));
        let card = json!({ "id": "vieille", "rows": [] });
        assert_eq!(
            save_custom_card(&path, &card, 12, &["lights"]).unwrap(),
            SavedCard::Added
        );
        assert_eq!(json_of(&path)["home"], json!(["lights"]));
    }

    #[test]
    fn a_full_house_of_cards_takes_no_more_and_is_untouched() {
        let content = r#"{"cards":[{"id":"a","rows":[]}]}"#;
        let path = file(Some(content));
        let card = json!({ "id": "b", "rows": [] });
        assert_eq!(
            save_custom_card(&path, &card, 1, &[]).unwrap(),
            SavedCard::Full
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), content);
        // Replacing one stays possible.
        let a = json!({ "id": "a", "title": "A", "rows": [] });
        assert_eq!(
            save_custom_card(&path, &a, 1, &[]).unwrap(),
            SavedCard::Replaced { taken_off: true }
        );
    }

    #[test]
    fn a_delete_request_is_set_once_and_kept_away() {
        let path = file(Some(r#"{"cards":[{"id":"a","rows":[]}]}"#));
        assert_eq!(
            ask_delete_custom_card(&path, "a", Some("Claude")).unwrap(),
            Some(None)
        );
        let once = std::fs::read_to_string(&path).unwrap();
        // Asked again (by anyone): who asked first stays, nothing written.
        assert_eq!(
            ask_delete_custom_card(&path, "a", Some("Autre")).unwrap(),
            Some(Some("Claude".into()))
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), once);
        // Kept by a person: the request goes; kept again: nothing to say.
        assert_eq!(
            ask_delete_custom_card(&path, "a", None).unwrap(),
            Some(Some("Claude".into()))
        );
        assert_eq!(json_of(&path)["cards"][0], json!({ "id": "a", "rows": [] }));
        assert_eq!(
            ask_delete_custom_card(&path, "a", None).unwrap(),
            Some(None)
        );
        assert_eq!(
            ask_delete_custom_card(&path, "b", Some("Claude")).unwrap(),
            None
        );
    }

    #[test]
    fn a_card_deleted_leaves_the_cards_and_the_accueil() {
        let path = file(Some(
            r#"{"home":["custom:a","lights","custom:b"],"cards":[{"id":"a","rows":[]},{"id":"b","rows":[]}]}"#,
        ));
        let gone = delete_custom_card(&path, "a").unwrap();
        assert_eq!(gone, Some(json!({ "id": "a", "rows": [] })));
        let written = json_of(&path);
        assert_eq!(written["home"], json!(["lights", "custom:b"]));
        assert_eq!(written["cards"], json!([{ "id": "b", "rows": [] }]));
        let before = std::fs::read_to_string(&path).unwrap();
        assert_eq!(delete_custom_card(&path, "a").unwrap(), None);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    }

    #[test]
    fn a_card_and_a_brick_changed_one_after_the_other_both_stay() {
        let path = file(Some(r#"{"home":["energy","lights"]}"#));
        set_home_card(&path, "energy", false, &["energy", "lights"]).unwrap();
        set_brick(&path, "plan", false).unwrap();
        let written = json_of(&path);
        assert_eq!(written["home"], json!(["lights"]));
        assert_eq!(written["bricks"]["off"], json!(["plan"]));
    }

    #[test]
    fn a_file_that_is_not_json_is_never_overwritten() {
        let path = file(Some("{ pas du json"));
        assert!(set_hidden(&path, "a:1", true).is_err());
        assert!(rename_room(&path, "Salon", "Séjour").is_err());
        assert!(set_home_card(&path, "energy", false, &["energy"]).is_err());
        assert!(save_custom_card(&path, &json!({ "id": "a", "rows": [] }), 12, &[]).is_err());
        assert!(delete_custom_card(&path, "a").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ pas du json");
    }

    #[tokio::test]
    async fn the_layout_the_assistant_reads_follows_the_edits() {
        let path = file(Some(r#"{"rooms":[{"name":"Salon"}]}"#));
        set_hidden(&path, "z2m:cam", true).unwrap();
        rename_room(&path, "Salon", "Séjour").unwrap();
        let layout = Layout::load(Some(&path)).await;
        assert!(layout.hides("z2m:cam"));
        assert_eq!(
            layout.room("Salon"),
            "Séjour",
            "the old name still finds the room"
        );
        assert_eq!(layout.room("séjour"), "Séjour");
    }
}
