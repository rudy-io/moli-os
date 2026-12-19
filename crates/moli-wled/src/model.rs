//! What a WLED controller says (`/json/si`, `/json/eff`) and the orders it
//! takes (`/json/state`): no network here.

use std::collections::HashSet;
use std::sync::Arc;

use moli_core::{Access, Device, DeviceId, InstanceId, Kind, PointSpec, Semantic, Unit, Value};
use moli_net::lan;
use serde_json::{Value as Json, json};

/// The effect that shows the segment's colour, still.
const SOLID: u64 = 0;

// The API has no authentication: any machine of the home network may answer
// in the controller's place. What is kept of an answer is bounded.
/// Effects read, at most (a real build has about 190).
const MAX_EFFECTS: usize = 512;
/// Characters in an effect's name, at most: a longer one is left out.
const MAX_EFFECT_NAME: usize = 64;
/// Segments read, at most: WLED's own limit on its largest boards.
const MAX_SEGMENTS: usize = 64;

/// Who the controller is and what it drives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    /// Its MAC, lower-case hex: the device's identity.
    pub mac: String,
    pub name: String,
    pub version: String,
    pub arch: String,
    /// How many effects this build has (they change with an update).
    pub effects: u64,
    /// Whether its LEDs take a colour.
    pub color: bool,
    pub rssi: Option<i64>,
}

impl Info {
    pub fn read(info: &Json) -> Option<Self> {
        let text = |key: &str| info[key].as_str().unwrap_or_default().trim().to_owned();
        let leds = &info["leds"];
        Some(Self {
            mac: info["mac"].as_str().and_then(lan::mac_hex)?,
            name: text("name"),
            version: text("ver"),
            arch: text("arch"),
            effects: info["fxcount"].as_u64().unwrap_or(0),
            // Bit 0 of `lc`: RGB. Before WLED 0.13.1 there is no `lc`.
            color: leds["lc"].as_u64().is_none_or(|lc| lc & 1 == 1),
            rssi: info["wifi"]["rssi"].as_i64().filter(|rssi| *rssi < 0),
        })
    }

    /// Whether the device must be published again (the signal alone moves
    /// at each reading).
    pub fn same_device(&self, other: &Self) -> bool {
        Self {
            rssi: None,
            ..self.clone()
        } == Self {
            rssi: None,
            ..other.clone()
        }
    }
}

/// Where the light stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    pub on: bool,
    /// 1-255, kept by the controller while it is off.
    pub brightness: u64,
    /// The main segment's first colour.
    pub color: Option<[u8; 3]>,
    /// The main segment's effect, by number.
    pub effect: Option<u64>,
    /// Every segment in use: a colour or an effect goes to all of them.
    pub segments: Vec<u64>,
}

impl State {
    pub fn read(state: &Json) -> Option<Self> {
        let segments: Vec<(u64, &Json)> = state["seg"]
            .as_array()
            .into_iter()
            .flatten()
            .take(MAX_SEGMENTS)
            .enumerate()
            // An unused segment ends at 0.
            .filter(|(_, seg)| seg["stop"].as_u64() != Some(0))
            .map(|(i, seg)| (seg["id"].as_u64().unwrap_or(i as u64), seg))
            .collect();
        let main = state["mainseg"].as_u64();
        let main = segments
            .iter()
            .find(|(id, _)| Some(*id) == main)
            .or_else(|| segments.first())
            .map(|(_, seg)| *seg);
        Some(Self {
            on: state["on"].as_bool()?,
            brightness: state["bri"].as_u64()?,
            color: main.and_then(|seg| rgb(&seg["col"][0])),
            effect: main.and_then(|seg| seg["fx"].as_u64()),
            segments: segments.iter().map(|(id, _)| *id).collect(),
        })
    }
}

/// `[r, g, b]`, or `[r, g, b, w]` on a strip with a white channel.
fn rgb(color: &Json) -> Option<[u8; 3]> {
    let part = |i: usize| color[i].as_u64().and_then(|v| u8::try_from(v).ok());
    Some([part(0)?, part(1)?, part(2)?])
}

/// WLED's effects that Moli's lights share, under the word they all use:
/// the moods and the scenes ask for these, whatever the maker.
const SHARED: [(&str, &str); 4] = [
    ("Solid", "no_effect"),
    ("Candle", "candle"),
    ("Fire 2012", "fire"),
    ("Fire Flicker", "flame"),
];

/// The effects by number, from `/json/eff`. A build keeps the numbers of the
/// effects it does not have under the name `RSVD` (or `-`): `None`, like a
/// name already used or too long.
pub fn effects(list: &Json) -> Vec<Option<Arc<str>>> {
    let mut seen: HashSet<Arc<str>> = HashSet::new();
    let mut out = Vec::new();
    for name in list.as_array().into_iter().flatten().take(MAX_EFFECTS) {
        // Some builds add the effect's settings after an `@`.
        let name = name.as_str().unwrap_or_default();
        let name = name.split('@').next().unwrap_or_default().trim();
        let name = SHARED
            .iter()
            .find(|(theirs, _)| *theirs == name)
            .map_or(name, |(_, ours)| ours);
        let kept = !matches!(name, "" | "-" | "RSVD")
            && name.chars().nth(MAX_EFFECT_NAME).is_none()
            && !seen.contains(name);
        out.push(kept.then(|| {
            let name: Arc<str> = name.into();
            seen.insert(name.clone());
            name
        }));
    }
    out
}

fn percent(level: u64) -> i64 {
    let percent = (level.min(255) * 100 + 127) / 255;
    i64::try_from(percent.max(1)).unwrap_or(100)
}

/// 1 % to 100 % as WLED's 1-255.
fn level(percent: f64) -> u64 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let level = (percent.clamp(1.0, 100.0) * 2.55).round() as u64;
    level.clamp(1, 255)
}

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn parse_hex(text: &str) -> Option<[u8; 3]> {
    let digits = text.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let part = |i: usize| u8::from_str_radix(&digits[i..i + 2], 16).ok();
    Some([part(0)?, part(2)?, part(4)?])
}

/// The body of an order on `key`, or why it is refused.
pub fn order(
    key: &str,
    value: &Value,
    state: &State,
    effects: &[Option<Arc<str>>],
    transition_ms: Option<u32>,
) -> Result<Json, String> {
    let segments = |change: Json| -> Vec<Json> {
        let mut out = Vec::with_capacity(state.segments.len());
        for id in &state.segments {
            let mut segment = change.clone();
            segment["id"] = json!(id);
            out.push(segment);
        }
        out
    };
    let mut body = match (key, value) {
        ("on", Value::Bool(on)) => json!({ "on": on }),
        ("brightness", value) if value.as_f64().is_some() => {
            json!({ "on": true, "bri": level(value.as_f64().unwrap_or(100.0)) })
        }
        ("color", Value::Text(color)) => {
            let color =
                parse_hex(color).ok_or_else(|| moli_i18n::tr!("pilotes.wled.couleur_invalide"))?;
            // Most effects draw with a palette and would hide the colour:
            // the colour asked is the colour shown.
            json!({ "on": true, "seg": segments(json!({ "fx": SOLID, "col": [color] })) })
        }
        ("effect", Value::Text(name)) => {
            let number = effects
                .iter()
                .position(|e| e.as_deref() == Some(&**name))
                .ok_or_else(|| moli_i18n::tr!("pilotes.wled.effet_inconnu", effect = name))?;
            json!({ "on": true, "seg": segments(json!({ "fx": number })) })
        }
        _ => return Err(moli_i18n::tr!("pilotes.wled.ne_se_regle_pas", point = key)),
    };
    // The answer is then the state after the order, not only `success`.
    body["v"] = json!(true);
    if let Some(ms) = transition_ms {
        // For this order only, in tenths of a second.
        body["tt"] = json!(ms / 100);
    }
    Ok(body)
}

/// The points' values in a reading. `effects` as published.
pub fn values(
    info: &Info,
    state: &State,
    effects: &[Option<Arc<str>>],
) -> Vec<(&'static str, Value)> {
    let mut out = vec![("on", Value::Bool(state.on && state.brightness > 0))];
    if state.brightness > 0 {
        out.push(("brightness", Value::Int(percent(state.brightness))));
    }
    if info.color
        && let Some(color) = state.color
    {
        out.push(("color", Value::from(hex(color).as_str())));
    }
    if let Some(name) = state
        .effect
        .and_then(|n| usize::try_from(n).ok())
        .and_then(|n| effects.get(n))
        .and_then(Option::as_deref)
    {
        out.push(("effect", Value::from(name)));
    }
    if let Some(rssi) = info.rssi {
        out.push(("rssi", Value::Int(rssi)));
    }
    out
}

fn spec(key: &str, label: String, kind: Kind, unit: Option<Unit>, semantic: Semantic) -> PointSpec {
    PointSpec {
        key: key.into(),
        label: label.into(),
        kind,
        access: Access {
            read: true,
            write: true,
        },
        unit,
        semantic,
    }
}

pub fn device(
    id: DeviceId,
    instance: &InstanceId,
    info: &Info,
    effects: &[Option<Arc<str>>],
) -> Device {
    use moli_i18n::tr;
    let mut points = vec![
        spec(
            "on",
            tr!("pilotes.wled.allumee"),
            Kind::Binary,
            None,
            Semantic::OnOff,
        ),
        spec(
            "brightness",
            tr!("pilotes.wled.luminosite"),
            Kind::Numeric {
                min: Some(1.0),
                max: Some(100.0),
                step: Some(1.0),
            },
            Some(Unit::Percent),
            Semantic::Brightness,
        ),
    ];
    if info.color {
        points.push(spec(
            "color",
            tr!("pilotes.wled.couleur"),
            Kind::Text,
            None,
            Semantic::Color,
        ));
    }
    let names: Vec<Arc<str>> = effects.iter().flatten().cloned().collect();
    if !names.is_empty() {
        points.push(spec(
            "effect",
            tr!("pilotes.wled.effet"),
            Kind::Enum {
                values: names.into_iter().collect(),
            },
            None,
            Semantic::Other,
        ));
    }
    if info.rssi.is_some() {
        let mut signal = spec(
            "rssi",
            tr!("pilotes.wled.signal"),
            Kind::Numeric {
                min: None,
                max: None,
                step: Some(1.0),
            },
            Unit::parse("dBm"),
            Semantic::SignalStrength,
        );
        signal.access.write = false;
        points.push(signal);
    }
    // « WLED » is the name every controller has until a person gives one.
    let name = if info.name.is_empty() || info.name == "WLED" {
        format!("WLED {}", &info.mac[info.mac.len() - 4..])
    } else {
        info.name.clone()
    };
    Device {
        id,
        instance: instance.clone(),
        native_name: name.into(),
        manufacturer: Some("WLED".into()),
        model: Some(format!("WLED {} {}", info.version, info.arch).trim().into()),
        description: None,
        native_room: None,
        members: Vec::new(),
        points,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SI: &str = include_str!("../../../integrations/wled/fixtures/si.json");
    const EFF: &str = include_str!("../../../integrations/wled/fixtures/eff.json");

    fn fixture() -> (Info, State, Vec<Option<Arc<str>>>) {
        let si: Json = serde_json::from_str(SI).unwrap();
        let eff: Json = serde_json::from_str(EFF).unwrap();
        (
            Info::read(&si["info"]).unwrap(),
            State::read(&si["state"]).unwrap(),
            effects(&eff),
        )
    }

    #[test]
    fn a_real_controller_is_read() {
        let (info, state, effects) = fixture();
        assert_eq!(info.mac, "aabbccddeeff");
        assert_eq!((info.version.as_str(), info.color), ("16.0.1", true));
        assert_eq!(state.segments, [0]);
        assert_eq!(
            values(&info, &state, &effects),
            [
                ("on", Value::Bool(true)),
                ("brightness", Value::Int(75)),
                ("color", Value::from("#ffa000")),
                ("effect", Value::from("Colorful")),
                ("rssi", Value::Int(-81)),
            ]
        );
        let device = device("wled:x".into(), &"wled".into(), &info, &effects);
        assert_eq!(&*device.native_name, "WLED eeff");
        let keys: Vec<_> = device
            .points
            .iter()
            .map(|p| (&*p.key, p.semantic, p.access.write))
            .collect();
        assert_eq!(
            keys,
            [
                ("on", Semantic::OnOff, true),
                ("brightness", Semantic::Brightness, true),
                ("color", Semantic::Color, true),
                ("effect", Semantic::Other, true),
                ("rssi", Semantic::SignalStrength, false),
            ]
        );
    }

    #[test]
    fn effects_keep_their_numbers() {
        let list = effects(&json!([
            "Solid",
            "RSVD",
            "Blink@!,!",
            "-",
            "Blink",
            "Candle"
        ]));
        let names: Vec<_> = list.iter().map(Option::as_deref).collect();
        assert_eq!(
            names,
            [
                Some("no_effect"),
                None,
                Some("Blink"),
                None,
                None,
                Some("candle")
            ]
        );
    }

    #[test]
    fn a_swollen_list_of_effects_is_cut() {
        let names: Vec<String> = (0..100_000).map(|n| format!("Effect {n}")).collect();
        let list = effects(&json!(names));
        assert_eq!(list.len(), MAX_EFFECTS);
        assert_eq!(list[511].as_deref(), Some("Effect 511"));
        // A name too long is left out, the numbers after it stay right.
        let (long, longest) = ("é".repeat(65), "é".repeat(64));
        let list = effects(&json!([long, longest, "Blink"]));
        let names: Vec<_> = list.iter().map(Option::as_deref).collect();
        assert_eq!(names, [None, Some(&*longest), Some("Blink")]);
    }

    #[test]
    fn a_swollen_list_of_segments_is_cut() {
        let segments: Vec<Json> = (0..100_000)
            .map(|id| json!({ "id": id, "stop": 10, "fx": 0 }))
            .collect();
        let state = State::read(&json!({ "on": true, "bri": 10, "seg": segments })).unwrap();
        assert_eq!(state.segments.len(), MAX_SEGMENTS);
        let body = order("color", &Value::from("#0a141e"), &state, &[], None).unwrap();
        assert_eq!(body["seg"].as_array().unwrap().len(), MAX_SEGMENTS);
    }

    #[test]
    fn brightness_goes_there_and_back() {
        for p in 1..=100_i32 {
            assert_eq!(percent(level(f64::from(p))), i64::from(p));
        }
        assert_eq!((level(0.0), level(250.0)), (level(1.0), 255));
        assert_eq!((percent(1), percent(255)), (1, 100));
    }

    #[test]
    fn orders_go_to_every_segment() {
        let (_, mut state, effects) = fixture();
        state.segments = vec![0, 2];
        let order = |key: &str, value: Value, tt| order(key, &value, &state, &effects, tt);
        assert_eq!(
            order("on", Value::Bool(false), None),
            Ok(json!({ "on": false, "v": true }))
        );
        assert_eq!(
            order("brightness", Value::Int(100), Some(700)),
            Ok(json!({ "on": true, "bri": 255, "v": true, "tt": 7 }))
        );
        assert_eq!(
            order("color", Value::from("#FF3c0a"), None),
            Ok(json!({ "on": true, "v": true, "seg": [
                { "id": 0, "fx": 0, "col": [[255, 60, 10]] },
                { "id": 2, "fx": 0, "col": [[255, 60, 10]] },
            ] }))
        );
        assert_eq!(
            order("effect", Value::from("Breathe"), None),
            Ok(json!({ "on": true, "v": true, "seg": [
                { "id": 0, "fx": 2 }, { "id": 2, "fx": 2 },
            ] }))
        );
        for (key, value) in [
            ("on", Value::Int(1)),
            ("brightness", Value::from("fort")),
            ("color", Value::from("rouge")),
            ("color", Value::from("#ff00é")),
            ("effect", Value::from("RSVD")),
            ("rssi", Value::Int(-50)),
        ] {
            assert!(order(key, value, None).is_err(), "{key}");
        }
    }

    #[test]
    fn the_main_segment_speaks_and_unused_ones_are_left_out() {
        let state = State::read(&json!({
            "on": true, "bri": 10, "mainseg": 1,
            "seg": [
                { "id": 0, "start": 0, "stop": 5, "fx": 0, "col": [[1, 2, 3]] },
                { "id": 1, "start": 5, "stop": 9, "fx": 9, "col": [[4, 5, 6, 200]] },
                { "id": 2, "start": 0, "stop": 0, "fx": 1, "col": [[7, 8, 9]] },
            ],
        }))
        .unwrap();
        assert_eq!(state.segments, [0, 1]);
        assert_eq!((state.color, state.effect), (Some([4, 5, 6]), Some(9)));
        assert!(State::read(&json!({ "success": true })).is_none());
    }

    #[test]
    fn a_white_strip_has_no_colour_and_an_old_one_is_taken_as_rgb() {
        let info = |leds: Json| {
            Info::read(&json!({ "mac": "aabbccddeeff", "name": "Étagère", "leds": leds })).unwrap()
        };
        assert!(!info(json!({ "lc": 2 })).color);
        assert!(info(json!({ "lc": 3 })).color);
        let old = info(json!({ "count": 30 }));
        assert!(old.color && old.rssi.is_none());
        assert_eq!(
            &*device("wled:x".into(), &"wled".into(), &old, &[]).native_name,
            "Étagère"
        );
        assert!(Info::read(&json!({ "name": "WLED" })).is_none());
    }
}
