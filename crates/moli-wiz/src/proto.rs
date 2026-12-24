//! The messages of WiZ's local protocol, and nothing else: no socket here.
//!
//! Each message is one UDP datagram to port 38899 holding one JSON object,
//! `{"method":…,"id":…,"params":{…}}`. The device answers to the port that
//! asked with the same `method` and `id`, and a `result` or an `error`.

use serde::Deserialize;
use serde_json::{Map, Value, json};

/// Where devices listen.
pub const PORT: u16 = 38899;
/// The lowest level a WiZ lamp takes, in percent.
pub const MIN_DIMMING: u8 = 10;
/// The whites of a model that does not say its own range: every tunable
/// WiZ lamp has these.
pub const KELVIN: (u16, u16) = (2700, 6500);

pub const GET_PILOT: &str = "getPilot";
pub const SET_PILOT: &str = "setPilot";
pub const GET_SYSTEM: &str = "getSystemConfig";
pub const GET_MODEL: &str = "getModelConfig";
pub const GET_USER: &str = "getUserConfig";

/// `error.code` of a message whose parameters are refused.
pub const INVALID_PARAMS: i64 = -32602;

/// A device's MAC address: its identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Mac([u8; 6]);

impl Mac {
    /// From the twelve hexadecimal digits devices send.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        if text.len() != 12 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let mut out = [0u8; 6];
        for (i, byte) in out.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
        }
        (out != [0; 6]).then_some(Self(out))
    }

    #[must_use]
    pub fn hex(self) -> String {
        self.0.iter().fold(String::with_capacity(12), |mut out, b| {
            use std::fmt::Write as _;
            let _ = write!(out, "{b:02x}");
            out
        })
    }
}

/// A colour at full level: the level is the brightness, a value of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    /// `#rrggbb`, brought to full level (`#400000` is the same red as
    /// `#ff0000`, dimmer). Black is no colour.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let digits = text.trim().strip_prefix('#')?;
        if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let channel = |i: usize| u8::from_str_radix(&digits[i..i + 2], 16).ok();
        Self::full(channel(0)?, channel(2)?, channel(4)?)
    }

    fn full(r: u8, g: u8, b: u8) -> Option<Self> {
        let max = u16::from(r.max(g).max(b));
        if max == 0 {
            return None;
        }
        let scale = |c: u8| u8::try_from((u16::from(c) * 255 + max / 2) / max).unwrap_or(u8::MAX);
        Some(Self {
            r: scale(r),
            g: scale(g),
            b: scale(b),
        })
    }

    #[must_use]
    pub fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

/// What a device says of its light (`getPilot`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pilot {
    pub on: bool,
    /// Percent; a plug has none.
    pub dimming: Option<u8>,
    /// Kelvins, when it shows a white.
    pub kelvin: Option<u16>,
    /// When it shows a colour.
    pub color: Option<Rgb>,
    /// When it plays one of WiZ's own scenes.
    pub scene: bool,
    /// Wi-Fi signal, dBm.
    pub rssi: Option<i64>,
}

impl Pilot {
    /// `None` for an answer that does not say whether the light is on.
    #[must_use]
    pub fn read(result: &Map<String, Value>) -> Option<Self> {
        let number = |key: &str| result.get(key).and_then(Value::as_u64);
        let channel = |key: &str| number(key).and_then(|n| u8::try_from(n).ok());
        Some(Self {
            on: result.get("state")?.as_bool()?,
            dimming: number("dimming").and_then(|n| u8::try_from(n.clamp(1, 100)).ok()),
            kelvin: number("temp")
                .and_then(|n| u16::try_from(n).ok())
                .filter(|k| *k > 0),
            color: match (channel("r"), channel("g"), channel("b")) {
                (Some(r), Some(g), Some(b)) => Rgb::full(r, g, b),
                _ => None,
            },
            scene: number("sceneId").is_some_and(|id| id > 0),
            rssi: result
                .get("rssi")
                .and_then(Value::as_i64)
                .filter(|dbm| (-127..0).contains(dbm)),
        })
    }
}

/// An order to a device. Setting the level, the white or the colour also
/// switches the light on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Power(bool),
    /// Percent.
    Brightness(u8),
    /// Kelvins.
    White(u16),
    Color(Rgb),
}

impl Order {
    /// The parameters of the `setPilot` that carries it.
    #[must_use]
    pub fn params(self) -> Value {
        match self {
            Self::Power(on) => json!({ "state": on }),
            Self::Brightness(percent) => json!({ "state": true, "dimming": percent }),
            Self::White(kelvin) => json!({ "state": true, "temp": kelvin }),
            // The white LEDs off: they would wash the colour out.
            Self::Color(Rgb { r, g, b }) => {
                json!({ "state": true, "r": r, "g": g, "b": b, "c": 0, "w": 0 })
            }
        }
    }
}

/// What a device can do, by the name of its module (`ESP24_SHRGBC_01`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// Colours and whites.
    Colour,
    /// Whites.
    Tunable,
    /// One white.
    Dimmable,
    /// On and off.
    Plug,
    /// Not said, or not known here.
    Unknown,
}

impl Class {
    #[must_use]
    pub fn of(module: &str) -> Self {
        // <chip>_<kind>_<version>
        let kind = module
            .split('_')
            .nth(1)
            .unwrap_or_default()
            .to_ascii_uppercase();
        if kind.contains("SOCKET") {
            Self::Plug
        } else if kind.contains("RGB") {
            Self::Colour
        } else if kind.contains("TW") {
            Self::Tunable
        } else if kind.contains("DW") {
            Self::Dimmable
        } else {
            Self::Unknown
        }
    }
}

/// The module's name in a `getSystemConfig`, kept short and plain: it is
/// shown to people.
#[must_use]
pub fn module(result: &Map<String, Value>) -> Option<String> {
    let name: String = result
        .get("moduleName")?
        .as_str()?
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .take(40)
        .collect();
    (!name.is_empty()).then_some(name)
}

/// The whites a lamp says it has: `cctRange` (`getModelConfig`), or in
/// older firmwares `extRange`, else `whiteRange` (`getUserConfig`). The
/// first and last values are its bounds.
#[must_use]
pub fn kelvin_range(result: &Map<String, Value>) -> Option<(u16, u16)> {
    ["cctRange", "extRange", "whiteRange"]
        .iter()
        .find_map(|key| {
            let range = result.get(*key)?.as_array()?;
            let bound = |v: Option<&Value>| v?.as_u64().and_then(|n| u16::try_from(n).ok());
            let (min, max) = (bound(range.first())?, bound(range.last())?);
            (1000 <= min && min < max && max <= 10_000).then_some((min, max))
        })
}

/// A device's answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub method: String,
    pub id: u32,
    /// The `result`, or the code of the `error`.
    pub outcome: Result<Map<String, Value>, i64>,
}

impl Reply {
    /// Whether it may come from `device`: `getModelConfig`, `getUserConfig`
    /// and errors do not say who answers, but a MAC given must be its own.
    #[must_use]
    pub fn may_be(&self, device: Mac) -> bool {
        match self.outcome.as_ref().ok().and_then(|r| r.get("mac")) {
            Some(_) => self.mac() == Some(device),
            None => true,
        }
    }

    /// Who answers, if it says so.
    #[must_use]
    pub fn mac(&self) -> Option<Mac> {
        self.outcome
            .as_ref()
            .ok()?
            .get("mac")?
            .as_str()
            .and_then(Mac::parse)
    }
}

#[derive(Deserialize)]
struct Raw {
    method: String,
    id: u32,
    result: Option<Map<String, Value>>,
    error: Option<RawError>,
}

#[derive(Deserialize)]
struct RawError {
    code: i64,
}

#[must_use]
pub fn encode(method: &str, id: u32, params: &Value) -> Vec<u8> {
    json!({ "method": method, "id": id, "params": params })
        .to_string()
        .into_bytes()
}

/// Reads a datagram; `None` for anything that is not an answer (another
/// controller's own broadcast included).
#[must_use]
pub fn decode(datagram: &[u8]) -> Option<Reply> {
    let raw: Raw = serde_json::from_slice(datagram).ok()?;
    let outcome = match (raw.result, raw.error) {
        (Some(result), None) => Ok(result),
        (_, Some(error)) => Err(error.code),
        (None, None) => return None,
    };
    Some(Reply {
        method: raw.method,
        id: raw.id,
        outcome,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(value: Value) -> Map<String, Value> {
        match value {
            Value::Object(map) => map,
            other => panic!("not an object: {other}"),
        }
    }

    #[test]
    fn a_mac_is_twelve_digits() {
        let mac = Mac::parse("02000000000A").unwrap();
        assert_eq!(mac.hex(), "02000000000a");
        for bad in [
            "",
            "02000000000",
            "02000000000g",
            "000000000000",
            "ééé000000",
        ] {
            assert_eq!(Mac::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_colour_is_brought_to_full_level() {
        assert_eq!(Rgb::parse(" #FF8000 ").unwrap().hex(), "#ff8000");
        assert_eq!(Rgb::parse("#400000").unwrap().hex(), "#ff0000");
        assert_eq!(Rgb::parse("#804000").unwrap().hex(), "#ff8000");
        assert_eq!(Rgb::parse("#010101").unwrap().hex(), "#ffffff");
        for bad in ["#000000", "ff0000", "#ff000", "#ff000g", "#ééé", "rouge"] {
            assert_eq!(Rgb::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_white_and_a_colour_are_read() {
        let white = Pilot::read(&object(json!({
            "mac": "020000000001", "rssi": -49, "state": true,
            "sceneId": 0, "temp": 4000, "dimming": 100
        })))
        .unwrap();
        assert_eq!(
            white,
            Pilot {
                on: true,
                dimming: Some(100),
                kelvin: Some(4000),
                color: None,
                scene: false,
                rssi: Some(-49),
            }
        );
        let red = Pilot::read(&object(json!({
            "state": false, "r": 255, "g": 0, "b": 0, "c": 0, "w": 0, "dimming": 84
        })))
        .unwrap();
        assert!(!red.on);
        assert_eq!(red.kelvin, None);
        assert_eq!(red.color, Some(Rgb { r: 255, g: 0, b: 0 }));
        assert_eq!(red.dimming, Some(84));
    }

    #[test]
    fn odd_readings_are_bounded_or_left_out() {
        let odd = Pilot::read(&object(json!({
            "state": true, "dimming": 400, "temp": 0, "r": 300, "g": 1, "b": 1, "rssi": 12
        })))
        .unwrap();
        assert_eq!(odd.dimming, Some(100));
        assert_eq!((odd.kelvin, odd.color, odd.rssi), (None, None, None));
        // The white LEDs alone: no colour to show.
        let warm = Pilot::read(&object(json!({
            "state": true, "r": 0, "g": 0, "b": 0, "c": 0, "w": 255
        })))
        .unwrap();
        assert_eq!(warm.color, None);
        assert_eq!(Pilot::read(&object(json!({ "dimming": 50 }))), None);
        assert_eq!(Pilot::read(&object(json!({ "state": "on" }))), None);
    }

    #[test]
    fn the_module_says_what_a_device_does() {
        for (module, class) in [
            ("ESP24_SHRGBC_01", Class::Colour),
            ("ESP25_SHRGB_01", Class::Colour),
            ("ESP01_SHRGB1C_31", Class::Colour),
            ("ESP01_SHTW1C_31", Class::Tunable),
            ("ESP01_SHDW_01", Class::Dimmable),
            ("ESP10_SOCKET_06", Class::Plug),
            ("ESP03_FANDIMS_31", Class::Unknown),
            ("SHRGB", Class::Unknown),
            ("", Class::Unknown),
        ] {
            assert_eq!(Class::of(module), class, "{module}");
        }
        let named = |name: &str| module(&object(json!({ "moduleName": name })));
        assert_eq!(named("ESP24_<b>SHRGBC_01"), Some("ESP24_bSHRGBC_01".into()));
        assert_eq!(named("<>"), None);
        assert_eq!(module(&Map::new()), None);
    }

    #[test]
    fn the_whites_come_from_either_configuration() {
        let range = |v: Value| kelvin_range(&object(v));
        assert_eq!(
            range(json!({ "cctRange": [2200, 2700, 6500, 6500] })),
            Some((2200, 6500))
        );
        assert_eq!(
            range(json!({ "whiteRange": [2700, 6500], "extRange": [2200, 6500] })),
            Some((2200, 6500))
        );
        assert_eq!(
            range(json!({ "whiteRange": [2700, 6500] })),
            Some((2700, 6500))
        );
        for bad in [
            json!({}),
            json!({ "cctRange": [] }),
            json!({ "cctRange": [6500, 2200] }),
            json!({ "cctRange": [2700, 2700] }),
            json!({ "cctRange": [0, 99_999_999] }),
        ] {
            assert_eq!(kelvin_range(&object(bad.clone())), None, "{bad}");
        }
    }

    #[test]
    fn what_is_not_an_answer_is_ignored() {
        for text in [
            "",
            "not json",
            "{}",
            r#"{"method":"getPilot","id":7,"params":{}}"#,
            r#"{"method":"getPilot","result":{"state":true}}"#,
            r#"{"method":"getPilot","id":-1,"result":{}}"#,
            r#"{"method":"getPilot","id":7,"result":[]}"#,
        ] {
            assert_eq!(decode(text.as_bytes()), None, "{text}");
        }
        let refused = decode(
            br#"{"method":"setPilot","id":7,"env":"pro","error":{"code":-32602,"message":"Invalid params"}}"#,
        )
        .unwrap();
        assert_eq!(refused.outcome, Err(INVALID_PARAMS));
        assert_eq!(refused.mac(), None);
    }

    #[test]
    fn a_mac_given_must_be_the_device_s_own() {
        let mac = Mac::parse("020000000001").unwrap();
        let may_be = |result: &str| {
            decode(format!(r#"{{"method":"getPilot","id":7,"result":{result}}}"#).as_bytes())
                .unwrap()
                .may_be(mac)
        };
        assert!(may_be(r#"{"mac":"020000000001"}"#));
        assert!(may_be(r#"{"cctRange":[2200,6500]}"#));
        for wrong in [
            r#"{"mac":"020000000002"}"#,
            r#"{"mac":null}"#,
            r#"{"mac":"0200"}"#,
            r#"{"mac":2}"#,
        ] {
            assert!(!may_be(wrong), "{wrong}");
        }
    }
}
