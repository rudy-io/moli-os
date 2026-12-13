//! Reading a flyer: a photo of a school note, a poster, an invitation or a
//! screenshot of a message goes to a model that sees images, and comes back
//! as the events it announces, for a person to check before they are kept.
//! Like a receipt, it says where the household goes (tier 1): only a
//! provider allowed to see the house's own data reads one.

use std::time::Instant;

use serde_json::{Value as Json, json};

use crate::exchanges::{Cost, Exchange, Kind};
use crate::receipt::{base64, mime, scrub};
use crate::{Assistant, AssistantError, is_reasoning, pricing, takes_temperature};

/// Photos of one flyer.
pub const MAX_FLYER_PHOTOS: usize = 3;
/// The most events kept from one flyer (a school year's dates).
const MAX_EVENTS: usize = 40;
const WORDS: u32 = 4_000;
const THINKING_WORDS: u32 = 10_000;

const RULES: &str = "\
You read the photos of one document (a school or nursery note, a poster, an invitation, a screenshot of a message, a timetable) and list the events it announces, in the JSON schema. Keep the document's language.
Rules:
- One event per date. A repeated activity with several dates gives one event per date.
- name: short, as a family writes it on its calendar (\"Spectacle de Noël de la crèche\", \"Anniversaire de Léa\").
- day: YYYY-MM-DD. A date without a year is the next one from today.
- start and end: HH:MM, or null when the document gives no hour (the event is then for the whole day). end null when only the start is given.
- location: the place as written, or null. note: what to bring or remember, in a few words, or null.
- people: among the household's people given, those the event is for when the document says so (a child's name, a class), otherwise an empty list.
- If the document announces no event: an empty list.";

impl Assistant {
    /// The events a flyer announces, for a person to check: `people` are the
    /// household's names (to say whom an event is for).
    pub async fn read_flyer(
        &self,
        photos: &[Vec<u8>],
        people: &[String],
    ) -> Result<Json, AssistantError> {
        if photos.is_empty() || photos.len() > MAX_FLYER_PHOTOS || photos.iter().any(Vec::is_empty)
        {
            return Err(AssistantError::Invalid(format!(
                "1 to {MAX_FLYER_PHOTOS} photos of one document"
            )));
        }
        let route = self.receipt_route();
        if let Some(why) = route.refused {
            return Err(AssistantError::NotConfigured(why));
        }
        let _permit = self.admit()?;
        let started = Instant::now();
        let now = jiff::Timestamp::now().to_zoned(self.0.tz.clone());
        let today = format!("{} ({})", crate::house_date(&now), now.date());
        let body = request(&route.model, &today, photos, people);
        let answer = route
            .provider
            .endpoint
            .chat(route.key.as_deref(), &body)
            .await
            .map_err(|e| AssistantError::Upstream(e.to_string()))?;
        let think = pricing::chat(&route.model, &answer["usage"]);
        let content = answer["choices"][0]["message"]["content"]
            .as_str()
            .unwrap_or_default();
        let events = tidy(content, people);
        let count = events.as_ref().map_or(0, Vec::len);
        self.0.exchanges.add(Exchange {
            at: jiff::Timestamp::now().as_millisecond(),
            kind: Kind::Receipt,
            surface: "famille".into(),
            spoken: false,
            asker: None,
            question: moli_i18n::tr!("assistant.flyer.question"),
            reply: moli_i18n::tr!("assistant.flyer.events", count = count),
            tools: Vec::new(),
            orders: Vec::new(),
            ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            audio: None,
            cost: Cost::new(think, 0.0, 0.0, 0.0),
        });
        let events = events.map_err(AssistantError::Upstream)?;
        tracing::info!(events = events.len(), "flyer read");
        Ok(json!({ "events": events }))
    }
}

fn request(model: &str, today: &str, photos: &[Vec<u8>], people: &[String]) -> Json {
    let text = format!(
        "Today: {today}.\nThe household's people: {}.",
        people.join(", ")
    );
    let mut content = vec![json!({ "type": "text", "text": text })];
    for photo in photos {
        content.push(json!({
            "type": "image_url",
            "image_url": { "url": format!("data:{};base64,{}", mime(photo), base64(photo)), "detail": "high" },
        }));
    }
    let mut body = json!({
        "model": model,
        "messages": [
            { "role": "system", "content": RULES },
            { "role": "user", "content": content },
        ],
        "response_format": { "type": "json_schema", "json_schema": { "name": "flyer", "strict": true, "schema": schema() } },
    });
    if is_reasoning(model) {
        body["max_completion_tokens"] = json!(THINKING_WORDS);
        body["reasoning_effort"] = json!("low");
    } else {
        if takes_temperature(model) {
            body["temperature"] = json!(0.2);
        }
        body["max_tokens"] = json!(WORDS);
    }
    body
}

fn schema() -> Json {
    let maybe = || json!({ "type": ["string", "null"] });
    let event = json!({
        "type": "object",
        "properties": {
            "name": { "type": "string" },
            "day": { "type": "string" },
            "start": maybe(),
            "end": maybe(),
            "location": maybe(),
            "note": maybe(),
            "people": { "type": "array", "items": { "type": "string" } },
        },
        "required": ["name", "day", "start", "end", "location", "note", "people"],
        "additionalProperties": false,
    });
    json!({
        "type": "object",
        "properties": { "events": { "type": "array", "items": event } },
        "required": ["events"],
        "additionalProperties": false,
    })
}

/// `HH:MM` as written, or None.
fn hour(value: &Json) -> Option<String> {
    let text = value.as_str()?.trim();
    let (h, m) = text.split_once(':')?;
    let (h, m) = (h.parse::<u8>().ok()?, m.get(..2)?.parse::<u8>().ok()?);
    (h < 24 && m < 60).then(|| format!("{h:02}:{m:02}"))
}

/// The model's answer as events a page can show: only well-formed dates,
/// hours and known people; long digit runs (a phone, an account) go.
fn tidy(content: &str, people: &[String]) -> Result<Vec<Json>, String> {
    let text = content.trim();
    let text = text
        .strip_prefix("```json")
        .or_else(|| text.strip_prefix("```"))
        .map_or(text, |t| t.strip_suffix("```").unwrap_or(t))
        .trim();
    let read: Json =
        serde_json::from_str(text).map_err(|_| "the reading is not JSON".to_owned())?;
    let Some(events) = read["events"].as_array() else {
        return Err("the reading has no events".into());
    };
    let words = |v: &Json| {
        v.as_str()
            .map(scrub)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    };
    Ok(events
        .iter()
        .filter_map(|e| {
            let name = words(&e["name"])?;
            let day = e["day"].as_str()?.trim();
            day.parse::<jiff::civil::Date>().ok()?;
            let start = hour(&e["start"]);
            let end = start.as_ref().and(hour(&e["end"]));
            let who: Vec<&String> = e["people"]
                .as_array()
                .map(|list| {
                    people
                        .iter()
                        .filter(|p| {
                            list.iter().any(|n| {
                                n.as_str().is_some_and(|n| n.trim().eq_ignore_ascii_case(p))
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            Some(json!({
                "name": name,
                "day": day,
                "start": start,
                "end": end,
                "location": words(&e["location"]),
                "note": words(&e["note"]),
                "people": who,
            }))
        })
        .take(MAX_EVENTS)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reading_keeps_only_what_reads() {
        let people = vec!["Alex".to_owned(), "Sam".to_owned()];
        let got = tidy(
            r#"```json
{"events":[
 {"name":"Spectacle de Noël","day":"2026-12-18","start":"17:00","end":"18:30","location":"Crèche","note":"Apporter un gâteau","people":["alex","Nobody"]},
 {"name":"Sortie","day":"18/12","start":null,"end":null,"location":null,"note":null,"people":[]},
 {"name":"Kermesse","day":"2027-06-20","start":"25:00","end":"10:00","location":"","note":"Tel 0612345678","people":[]}
]}
```"#,
            &people,
        )
        .unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0]["people"], json!(["Alex"]));
        assert_eq!(got[0]["start"], json!("17:00"));
        // A wrong hour: the whole day; no end without a start.
        assert_eq!(got[1]["start"], Json::Null);
        assert_eq!(got[1]["end"], Json::Null);
        assert_eq!(got[1]["location"], Json::Null);
        assert_eq!(got[1]["note"], json!("Tel …"));
    }
}
