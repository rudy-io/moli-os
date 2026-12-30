//! What a transcription can be trusted with. Speech to text writes the
//! nearest words it knows: « montre la carte essai-agent » became « montre la
//! carte et ses agents », and the model, left without the screen, ordered a
//! point nobody has (21 Dec. 2026). So: the house's own names are given to the
//! transcription (`Assistant::vocabulary`), a spoken turn acts only when the
//! person's words ask for it (`acts`), an order goes to the device they name
//! (`misaimed`), and one that failed is never told as done (`truthful`).

use std::collections::BTreeSet;

use moli_core::{DeviceId, PointId, Semantic};
use moli_runtime::DeviceView;
use serde_json::{Value as Json, json};

use super::{Action, Assistant, Message, Role, Run, house, word_list};
use crate::house::Layout;
use crate::house_tools::{Family, family_of};

/// Names given to the transcription at most.
const MAX_TERMS: usize = 100;
const MAX_TERM_CHARS: usize = 60;
/// A confirmation (« oui, vas-y ») is this short.
const MAX_YES_WORDS: usize = 6;
/// An answer to Moli's question (« celle du salon ») is this short.
const MAX_ANSWER_WORDS: usize = 8;

/// What a person's words ask for, as the safety nets read it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Asked {
    /// Something to show.
    pub show: bool,
    /// Something to do now.
    pub act: bool,
    /// Something to do later, or whenever something happens.
    pub automate: bool,
}

/// What becomes of an order to another device than the one named.
pub(crate) enum Astray {
    /// The same order, to the device named.
    Turned(Json),
    /// Nothing leaves: what the model is told.
    KeptBack(Json),
}

/// The words of `text`, lowercase, one space around each. Accents stay:
/// « allume » is an order, « allumé » tells how things are.
fn padded(text: &str) -> String {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    format!(" {} ", words.join(" "))
}

fn has(said: &str, key: &str) -> bool {
    word_list(key).iter().any(|w| said.contains(&padded(w)))
}

fn starts(said: &str, key: &str) -> bool {
    word_list(key).iter().any(|w| said.starts_with(&padded(w)))
}

/// A question about how things are, and nothing else: « quelle température il
/// fait ? », not « quelle température il fait, et allume la lampe ».
fn only_asks(said: &str) -> bool {
    starts(said, "assistant.asks.question") && !has(said, "assistant.asks.compound")
}

fn act_now(said: &str) -> bool {
    // « Fais voir » and « je veux voir » ask for the screen, not for an order.
    let mut rest = said.to_owned();
    for shown in word_list("assistant.asks.show") {
        rest = rest.replace(&padded(&shown), " ");
    }
    !only_asks(said)
        && (has(&rest, "assistant.asks.act") || starts(&rest, "assistant.asks.act_first"))
}

fn act_later(said: &str) -> bool {
    has(said, "assistant.asks.automate")
        || said
            .split(' ')
            .any(|w| w.starts_with(|c: char| c.is_ascii_digit()))
}

/// What the last thing said asks for, in the light of the conversation:
/// « oui » to Moli's question, « et la cuisine aussi » after an order.
pub(crate) fn asked(messages: &[Message]) -> Asked {
    let mut before = Asked::default();
    let mut questioned = false;
    // « Shall I turn on the floor lamp or the bedside one? »: its name alone
    // (« the floor lamp ») is the order.
    let mut offered = false;
    for message in messages {
        if message.role == Role::Assistant {
            questioned = message.content.trim_end().ends_with('?');
            offered = questioned && has(&padded(&message.content), "assistant.asks.act");
            continue;
        }
        let said = padded(&message.content);
        let count = said.split_whitespace().count();
        let refused = starts(&said, "assistant.asks.no");
        let yes = questioned && count <= MAX_YES_WORDS && starts(&said, "assistant.asks.yes");
        let goes_on = !refused
            && !only_asks(&said)
            && ((questioned && count <= MAX_ANSWER_WORDS) || has(&said, "assistant.asks.follow"));
        before = Asked {
            show: has(&said, "assistant.asks.show") || (goes_on && before.show),
            act: act_now(&said) || yes || (goes_on && (before.act || offered)),
            automate: act_later(&said) || yes || (goes_on && before.automate),
        };
        questioned = false;
        offered = false;
    }
    before
}

/// The words that tell devices apart in `text`: no case, no accents, none of
/// the little ones (« le volet du salon sud » is said of « Volet salon Sud »).
fn telling(text: &str) -> BTreeSet<String> {
    let little = word_list("assistant.asks.little");
    house::norm(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !little.iter().any(|l| l == w))
        .map(str::to_owned)
        .collect()
}

/// The words an order's device is checked against: the last ones said, or
/// Moli's question when they only say yes to it. None when they speak of
/// several devices at once (« all the shutters but the south one »).
pub(crate) fn named(messages: &[Message]) -> BTreeSet<String> {
    let Some(at) = messages.iter().rposition(|m| m.role == Role::User) else {
        return BTreeSet::new();
    };
    let mut text = messages[at].content.clone();
    let said = padded(&text);
    if said.split_whitespace().count() <= MAX_YES_WORDS
        && starts(&said, "assistant.asks.yes")
        && let Some(question) = messages[..at]
            .last()
            .filter(|m| m.role == Role::Assistant && m.content.trim_end().ends_with('?'))
    {
        text = format!("{} {text}", question.content);
    }
    if has(&padded(&text), "assistant.asks.several") {
        return BTreeSet::new();
    }
    telling(&text)
}

/// Whether `tool` is held back: the turn was heard, and the words do not ask
/// for what it does.
pub(crate) fn held_back(tool: &str, run: &Run) -> bool {
    run.spoken
        && match tool {
            "set" | "ambiance" => !run.asked.act,
            "automation" => !run.asked.automate,
            _ => false,
        }
}

/// An order that failed is told as failed: the model said « already on » of an
/// order the house had refused. One that may have been carried out is told as
/// such, neither done nor failed.
pub(crate) fn truthful(reply: String, actions: &[Action]) -> String {
    let names = |status: &str| {
        let mut names: Vec<&str> = Vec::new();
        for action in actions.iter().filter(|a| a.status == status) {
            if action.device != "?" && !names.contains(&action.device.as_str()) {
                names.push(&action.device);
            }
        }
        names
    };
    let done = names("done");
    // Tried again on the right point of the same device: it worked.
    let left = |status: &str| -> Vec<&str> {
        names(status)
            .into_iter()
            .filter(|name| !done.contains(name))
            .collect()
    };
    let (failed, unsure) = (left("failed"), left("unsure"));
    let nowhere = done.is_empty()
        && actions
            .iter()
            .any(|a| a.status == "failed" && a.device == "?");
    let lower = reply.to_lowercase();
    let says = |key: &str| word_list(key).iter().any(|w| lower.contains(w.as_str()));
    let hides_failure = (nowhere || !failed.is_empty()) && !says("assistant.asks.admits");
    let hides_doubt = !unsure.is_empty() && !says("assistant.asks.doubts");
    if !hides_failure && !hides_doubt {
        return reply;
    }
    // The reply says what is not so (« it's on »): it is not kept beside.
    let mut told = Vec::new();
    if !failed.is_empty() && !done.is_empty() {
        told.push(moli_i18n::tr!(
            "assistant.reply.partly_failed",
            done = done.join(", "),
            failed = failed.join(", ")
        ));
    } else if !failed.is_empty() {
        told.push(moli_i18n::tr!(
            "assistant.reply.failed",
            devices = failed.join(", ")
        ));
    } else if nowhere {
        told.push(moli_i18n::tr!("assistant.reply.no_such_device"));
    } else if !done.is_empty() {
        told.push(moli_i18n::tr!(
            "assistant.reply.done_for",
            devices = done.join(", ")
        ));
    }
    if !unsure.is_empty() {
        told.push(moli_i18n::tr!(
            "assistant.reply.unsure",
            devices = unsure.join(", ")
        ));
    }
    if actions.iter().any(|a| a.status == "held") {
        told.push(reply);
    }
    told.join(" ")
}

/// The reply of a turn whose order was kept back (`Assistant::misaimed`) and
/// never given again to the right device: not told as done.
pub(crate) fn owns_up(reply: String, run: &Run) -> String {
    let mut left: Vec<&str> = Vec::new();
    for (id, name) in &run.astray {
        if !ordered(run, id) && !left.contains(&name.as_str()) {
            left.push(name);
        }
    }
    let lower = reply.to_lowercase();
    if left.is_empty()
        || reply.trim_end().ends_with('?')
        || word_list("assistant.asks.admits")
            .iter()
            .any(|w| lower.contains(w.as_str()))
    {
        return reply;
    }
    let mut done: Vec<&str> = Vec::new();
    for action in run.actions.iter().filter(|a| a.status == "done") {
        if !done.contains(&action.device.as_str()) {
            done.push(&action.device);
        }
    }
    if done.is_empty() {
        moli_i18n::tr!("assistant.reply.failed", devices = left.join(", "))
    } else {
        moli_i18n::tr!(
            "assistant.reply.partly_failed",
            done = done.join(", "),
            failed = left.join(", ")
        )
    }
}

/// Whether the turn already gave an order to this device.
fn ordered(run: &Run, id: &DeviceId) -> bool {
    run.actions
        .iter()
        .any(|a| a.status != "failed" && a.point.split().is_some_and(|(d, _)| d == *id))
}

/// Most of what was heard is in another alphabet: the transcription took the
/// room for Russian or Chinese (7 Nov. 2026: « Семакия пишет », « 你都好食 »).
/// The house speaks French or English: nobody spoke to Moli.
pub(crate) fn foreign_script(text: &str) -> bool {
    let latin = |c: char| {
        c.is_ascii_alphabetic() || matches!(c, '\u{00C0}'..='\u{024F}' | '\u{1E00}'..='\u{1EFF}')
    };
    let (letters, latins) = text
        .chars()
        .filter(|c| c.is_alphabetic())
        .fold((0usize, 0usize), |(all, l), c| {
            (all + 1, l + usize::from(latin(c)))
        });
    letters > 0 && latins * 2 < letters
}

/// The transcription gave back the names it was given: over a silence, some
/// models read their hint out.
pub(crate) fn echoes(text: &str, vocabulary: &[String]) -> bool {
    text.matches(',').count() >= 2 && padded(&vocabulary.join(" ")).contains(&padded(text))
}

impl Assistant {
    /// The names the household says: its assistant, rooms, cards and devices
    /// (those one can act on first). Its people only with `transcribe_people`:
    /// this leaves the house with the recording.
    pub(crate) async fn vocabulary(&self) -> Vec<String> {
        let layout = Layout::load(self.0.layout_path.as_deref()).await;
        let mut names = vec![moli_i18n::assistant()];
        for room in &layout.rooms {
            names.push(room.name.clone());
            names.extend(room.aliases.iter().cloned());
        }
        names.extend(layout.cards().into_iter().map(|(_, title)| title));
        if self.0.config.transcribe_people
            && let Some(people) = self.directory()
        {
            names.extend(people.names());
        }
        let snapshot = self.0.hub.snapshot();
        let (acted_on, read): (Vec<_>, Vec<_>) = snapshot
            .devices
            .iter()
            .filter(|v| !layout.hides(v.device.id.as_str()))
            .partition(|v| v.device.points.iter().any(|p| p.access.write));
        names.extend(
            acted_on
                .into_iter()
                .chain(read)
                .map(|v| house::name_of(v).to_owned()),
        );
        terms(names)
    }

    /// An order to another device than the one the person named. « Close the south shutter » closed the
    /// west one, whose id differs by a few signs, and the reply said « south »
    /// (30 Dec. 2026); given the right points, the model wrote the west one
    /// again. So the order is turned to the named device when there is one and
    /// it takes the same order; else nothing leaves and the model is told.
    /// What opens the house is never turned. Only when the words say the whole name of a device of
    /// the same kind, and nothing of the ordered one beyond that name.
    pub(crate) fn misaimed(
        &self,
        tool: &str,
        args: &Json,
        layout: &Layout,
        run: &mut Run,
    ) -> Option<Astray> {
        if run.named.is_empty() {
            return None;
        }
        let snapshot = self.0.hub.snapshot();
        let mut ordered_key = None;
        let aimed = match tool {
            "set" => {
                let point = house::resolve_point(args["point"].as_str()?, &snapshot.devices);
                let (device, key) = point.split()?;
                ordered_key = Some(key.to_owned());
                device
            }
            // One light only: several are a room, not a name.
            "ambiance" => match args["lights"].as_array()?.as_slice() {
                [one] => DeviceId::from(one.as_str()?),
                _ => return None,
            },
            _ => return None,
        };
        let aimed = self.0.hub.device(&aimed)?;
        let family = family_of(&aimed);
        let said = |v: &DeviceView| -> BTreeSet<String> {
            let room = layout.room_of(v);
            let mut words = telling(house::name_of(v));
            words.extend(telling(&room));
            if let Some(room) = layout.rooms.iter().find(|r| r.name == room) {
                words.extend(room.aliases.iter().flat_map(|a| telling(a)));
            }
            words.intersection(&run.named).cloned().collect()
        };
        let of_aimed = said(&aimed);
        let meant: Vec<&DeviceView> = snapshot
            .devices
            .iter()
            .filter(|v| v.device.id != aimed.device.id && !layout.hides(v.device.id.as_str()))
            .filter(|v| v.device.points.iter().any(|p| p.access.write) && family_of(v) == family)
            .filter(|v| {
                let name = telling(house::name_of(v));
                !name.is_empty() && name.is_subset(&run.named)
            })
            .filter(|v| {
                let of_named = said(v);
                of_aimed.len() < of_named.len() && of_aimed.is_subset(&of_named)
            })
            .collect();
        // The named one has its order: this is another part of the request.
        if meant.is_empty() || meant.iter().any(|v| ordered(run, &v.device.id)) {
            return None;
        }
        if let [named] = meant.as_slice()
            && family != Family::Other
        {
            let id = &named.device.id;
            let mut turned = args.clone();
            let same = if let Some(key) = &ordered_key {
                let spec = |v: &DeviceView| {
                    v.device
                        .points
                        .iter()
                        .find(|p| p.access.write && *p.key == **key)
                        .map(|p| (p.kind.clone(), p.semantic))
                };
                turned["point"] = json!(format!("{id}/{key}"));
                spec(named).is_some() && spec(named) == spec(&aimed)
            } else {
                turned["lights"] = json!([id]);
                true
            };
            if same {
                tracing::warn!(aimed = %aimed.device.id, named = %id, "an order turned to the device named");
                return Some(Astray::Turned(turned));
            }
        }
        tracing::warn!(aimed = %aimed.device.id, "an order to another device than the one named");
        let names: Vec<&str> = meant.iter().map(|v| house::name_of(v)).collect();
        let told = json!({
            "status": "not_done",
            "note": moli_i18n::tr!(
                "assistant.tools.set.misaimed",
                device = house::name_of(&aimed),
                named = names.join(", ")
            ),
            "named": meant.iter().map(|v| json!({
                "name": house::name_of(v),
                "can_be_set": self.writable_points(&v.device.id),
            })).collect::<Vec<_>>(),
        });
        run.astray.extend(
            meant
                .iter()
                .map(|v| (v.device.id.clone(), house::name_of(v).to_owned())),
        );
        Some(Astray::KeptBack(told))
    }

    /// The name of what was really ordered, in a spoken reply to an order
    /// done: heard at once when it is not the device that was meant. A reply
    /// that names another device is not kept.
    pub(crate) fn names_done(&self, reply: String, run: &Run) -> String {
        const LONGEST: usize = 80;
        if !run.spoken || !run.tools.iter().any(|t| t == "set") {
            return reply;
        }
        let mut done: Vec<(DeviceId, &str)> = Vec::new();
        for action in &run.actions {
            let Some((id, _)) = action.point.split() else {
                return reply;
            };
            if action.status != "done" {
                return reply;
            }
            if !done.iter().any(|(d, _)| *d == id) {
                done.push((id, &action.device));
            }
        }
        // A long reply is an answer, a question is about what comes next.
        if done.is_empty() || reply.chars().count() > LONGEST || reply.trim_end().ends_with('?') {
            return reply;
        }
        let told = telling(&reply);
        let says = |name: &str| {
            let name = telling(name);
            !name.is_empty() && name.is_subset(&told)
        };
        if done.iter().any(|(_, name)| says(name)) {
            return reply;
        }
        let families: Vec<Family> = done
            .iter()
            .filter_map(|(id, _)| self.0.hub.device(id))
            .map(|v| family_of(&v))
            .collect();
        let another = self.0.hub.snapshot().devices.iter().any(|v| {
            says(house::name_of(v))
                && families.contains(&family_of(v))
                && v.device.points.iter().any(|p| p.access.write)
        });
        let names: Vec<&str> = done.iter().map(|(_, name)| *name).collect();
        if another || reply == moli_i18n::tr!("assistant.reply.done") {
            return moli_i18n::tr!("assistant.reply.done_for", devices = names.join(", "));
        }
        match names.as_slice() {
            [name] => moli_i18n::tr!("assistant.reply.done_named", device = name, reply = reply),
            _ => reply,
        }
    }

    /// What the model is told instead of the tool's result. With the lights it
    /// may have meant, its question names one: the « yes » that follows is then
    /// about a device, not about « the light » of a room.
    pub(crate) fn not_asked(&self, args: &Json, layout: &Layout) -> Json {
        json!({
            "status": "not_done",
            "note": moli_i18n::tr!("assistant.asks.not_asked"),
            "lights_here": self.lights_beside(args, layout),
        })
    }

    /// The lights in the room of the device an on/off order named, each with
    /// the point that switches it. « Yes » to « shall I turn on the living
    /// room light? » went to a shutter, on a point it does not have, and the
    /// model said the light was unreachable (22 Dec. 2026).
    pub(crate) fn lights_beside(&self, args: &Json, layout: &Layout) -> Json {
        const MOST: usize = 12;
        let named = args["point"]
            .as_str()
            .filter(|_| args["value"].is_boolean())
            .and_then(|p| PointId::from(p.trim()).split().map(|(d, _)| d))
            .and_then(|d| self.0.hub.device(&d));
        let Some(named) = named else {
            return json!([]);
        };
        let room = layout.room_of(&named);
        self.0
            .hub
            .snapshot()
            .devices
            .iter()
            .filter(|v| !layout.hides(v.device.id.as_str()))
            .filter(|v| family_of(v) == Family::Light && layout.room_of(v) == room)
            .filter_map(|v| {
                let on = v
                    .device
                    .points
                    .iter()
                    .find(|p| p.access.write && p.semantic == Semantic::OnOff)?;
                Some(json!({
                    "name": house::name_of(v),
                    "point": format!("{}/{}", v.device.id, on.key),
                    "online": v.online,
                }))
            })
            .take(MOST)
            .collect()
    }

    /// Beside an order that failed, what the model may have meant: the points
    /// of the device it named (never a hidden one), and the lights of the room
    /// when the point does not exist.
    pub(crate) fn what_instead(
        &self,
        told: &mut Json,
        args: &Json,
        layout: &Layout,
        run: &mut Run,
    ) {
        let Some(action) = run.actions.last() else {
            return;
        };
        told["can_be_set"] = action
            .point
            .split()
            .map(|(d, _)| d)
            .filter(|d| !layout.hides(d.as_str()))
            .map(|d| self.writable_points(&d))
            .unwrap_or_default()
            .into();
        if let Some(missed) = run.missed.last_mut().filter(|m| m.point == action.point) {
            let lights = self.lights_beside(args, layout);
            missed.offered = lights
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|l| l["point"].as_str().map(str::to_owned))
                .collect();
            told["lights_here"] = lights;
        }
    }

    /// What can be changed on a device, for a model that named another point.
    pub(crate) fn writable_points(&self, device: &DeviceId) -> Vec<String> {
        self.0
            .hub
            .device(device)
            .map(|v| {
                v.device
                    .points
                    .iter()
                    .filter(|p| p.access.write)
                    .map(|p| format!("{device}/{}", p.key))
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// Each name once, on one line, without the signs the provider refuses.
fn terms(names: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    names
        .into_iter()
        .map(|name| {
            house::one_line(&name)
                .replace(['<', '>'], " ")
                .trim()
                .to_owned()
        })
        .filter(|name| !name.is_empty() && name.chars().count() <= MAX_TERM_CHARS)
        .filter(|name| seen.insert(house::norm(name)))
        .take(MAX_TERMS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conversation(lines: &[&str]) -> Vec<Message> {
        // The person speaks first and last.
        lines
            .iter()
            .enumerate()
            .map(|(i, text)| Message {
                role: if i % 2 == 0 {
                    Role::User
                } else {
                    Role::Assistant
                },
                content: (*text).to_owned(),
            })
            .collect()
    }

    fn last(lines: &[&str]) -> Asked {
        asked(&conversation(lines))
    }

    #[test]
    fn an_order_is_asked_in_words() {
        for said in [
            "Allume le salon.",
            "Rouvre le volet salon sud.",
            "Referme la porte",
            "Tu peux éteindre la cuisine ?",
            "Est-ce que tu peux fermer les volets ?",
            "Éteint la lumière.",
            "Mets la télé sur la une",
            "Desactive l'alarme",
            "Demarre l'aspirateur",
            "Plus fort !",
            "Je voudrais de la musique",
            "Quelle température il fait, et allume la lampe",
        ] {
            assert!(last(&[said]).act, "{said}");
        }
        for said in [
            "Montre la carte et ses agents.",
            "Fais voir le salon",
            "Quelle température il fait dans la cuisine ?",
            "La lumière du salon est allumée ?",
            "Le portail est fermé ?",
            "Oui, bon bah sinon on va continuer, quoi.",
            "Pourquoi la lampe s'allume toute seule ?",
        ] {
            assert!(!last(&[said]).act, "{said}");
        }
    }

    #[test]
    fn an_automation_needs_a_moment_or_a_cause() {
        for said in [
            "Chaque soir, ferme les volets",
            "Préviens-moi si la porte s'ouvre",
            "Allume la lampe à 18h30",
            "Quand je rentre, allume l'entrée",
        ] {
            assert!(last(&[said]).automate, "{said}");
        }
        for said in [
            "Montre la carte et ses agents.",
            "Fait une carte montrant les zonages des personnes.",
        ] {
            assert!(!last(&[said]).automate, "{said}");
        }
    }

    #[test]
    fn the_conversation_carries_the_request() {
        assert!(last(&["Il fait sombre", "Tu veux que j'allume le salon ?", "Oui"]).act);
        let which = "Tu veux que j'allume le lampadaire ou la lampe du buffet ?";
        assert!(last(&["Il fait sombre", which, "Le lampadaire."]).act);
        for said in ["Non, aucune", "Quelle lampe ?"] {
            assert!(!last(&["Il fait sombre", which, said]).act, "{said}");
        }
        assert!(!last(&["Montre la carte", "Tu veux voir quelle carte ?", "Le salon"]).act);
        assert!(last(&["Allume la lampe", "Laquelle ?", "Celle du salon"]).act);
        assert!(last(&["Allume le salon", "C'est allumé.", "Et la cuisine aussi"]).act);
        assert!(
            !last(&[
                "Il fait sombre",
                "Tu veux que j'allume le salon ?",
                "Non merci"
            ])
            .act
        );
        assert!(!last(&["Allume le salon", "C'est allumé.", "Oui"]).act);
        assert!(
            !last(&[
                "Allume le salon",
                "C'est allumé.",
                "Et quelle température il fait ?"
            ])
            .act
        );
        assert!(!last(&["Allume le salon", "C'est allumé.", "Il fait bon ici"]).act);
    }

    #[test]
    fn the_screen_is_asked_for() {
        for said in [
            "Montre la carte Entrées",
            "Affiche la météo",
            "Fais voir le jardin",
        ] {
            assert!(last(&[said]).show, "{said}");
        }
        assert!(!last(&["Allume le salon"]).show);
    }

    fn action(device: &str, status: &'static str) -> Action {
        Action {
            point: moli_core::PointId::from("fake:x/on"),
            device: device.into(),
            value: json!(true),
            status,
            request: None,
            reason: None,
            error: None,
            before: None,
        }
    }

    #[test]
    fn a_failure_is_never_told_as_done() {
        let claimed = || "Les détections sont déjà actives.".to_owned();
        let told = truthful(claimed(), &[action("Serveur", "failed")]);
        assert!(
            told.contains("Serveur") && !told.contains("actives"),
            "{told}"
        );
        let admitted = "Je n'ai pas réussi à joindre la lampe.".to_owned();
        assert_eq!(
            truthful(admitted.clone(), &[action("Lampe", "failed")]),
            admitted
        );
        // The second try, on the right point, worked.
        assert_eq!(
            truthful(
                claimed(),
                &[action("Caméra", "failed"), action("Caméra", "done")]
            ),
            claimed()
        );
        let both = truthful(
            claimed(),
            &[action("Lampe", "done"), action("Volet", "failed")],
        );
        assert!(both.contains("Lampe") && both.contains("Volet"), "{both}");
        assert!(!truthful(claimed(), &[action("?", "failed")]).contains("actives"));
        assert_eq!(truthful(claimed(), &[]), claimed());
        // It may have gone through: neither done nor failed.
        let mixed = truthful(
            claimed(),
            &[action("Lampe", "done"), action("Portail", "unsure")],
        );
        assert!(
            mixed.contains("Lampe") && mixed.contains("Portail") && mixed.contains("vérifie"),
            "{mixed}"
        );
        let doubted = "Je n'ai pas eu de retour du portail, vérifie.".to_owned();
        assert_eq!(
            truthful(doubted.clone(), &[action("Portail", "unsure")]),
            doubted
        );
    }

    #[test]
    fn another_alphabet_is_not_the_house_speaking() {
        for heard in ["Семакия пишет.", "你都好食", "Ащё! Ащё! Ламезика!", "بويي"]
        {
            assert!(foreign_script(heard), "{heard}");
        }
        for heard in [
            "Allume en bas.",
            "Ja, dit is Tommie, ik antwoord.",
            "Ça a été éteint à 20 h ?",
            "",
            "1 2 3",
        ] {
            assert!(!foreign_script(heard), "{heard}");
        }
    }

    #[test]
    fn names_are_given_once_and_their_echo_is_not_speech() {
        let given = terms(
            ["Salon", "salon", " ", "Lampe\n<b>", "Cuisine", "Volet Est"]
                .map(str::to_owned)
                .to_vec(),
        );
        assert_eq!(given[0], "Salon");
        assert_eq!(given.len(), 4, "{given:?}");
        assert!(given.iter().all(|t| !t.contains(['<', '>', '\n'])));
        assert!(echoes("Cuisine, Volet, Est,", &given));
        assert!(!echoes("Allume la cuisine, le salon, et le volet", &given));
        assert!(!echoes("Salon", &given));
    }
}
