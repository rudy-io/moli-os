//! The ESPHome API messages Moli uses (identifiers and field numbers of
//! `api.proto`, ESPHome 2026.3). Plain functions: a message is built or read
//! where it is needed.

use moli_net::proto::{Writer, parse};

pub const HELLO_REQUEST: u16 = 1;
pub const HELLO_RESPONSE: u16 = 2;
pub const DISCONNECT_REQUEST: u16 = 5;
pub const DISCONNECT_RESPONSE: u16 = 6;
pub const PING_REQUEST: u16 = 7;
pub const PING_RESPONSE: u16 = 8;
pub const DEVICE_INFO_REQUEST: u16 = 9;
pub const DEVICE_INFO_RESPONSE: u16 = 10;
pub const LIST_ENTITIES_REQUEST: u16 = 11;
pub const LIST_BINARY_SENSOR: u16 = 12;
pub const LIST_SENSOR: u16 = 16;
pub const LIST_SWITCH: u16 = 17;
pub const LIST_TEXT_SENSOR: u16 = 18;
pub const LIST_ENTITIES_DONE: u16 = 19;
pub const SUBSCRIBE_STATES: u16 = 20;
pub const BINARY_SENSOR_STATE: u16 = 21;
pub const SENSOR_STATE: u16 = 25;
pub const SWITCH_STATE: u16 = 26;
pub const TEXT_SENSOR_STATE: u16 = 27;
pub const SUBSCRIBE_LOGS: u16 = 28;
pub const LOG: u16 = 29;
pub const SWITCH_COMMAND: u16 = 33;
pub const LIST_NUMBER: u16 = 49;
pub const NUMBER_STATE: u16 = 50;
pub const NUMBER_COMMAND: u16 = 51;
pub const LIST_SELECT: u16 = 52;
pub const SELECT_STATE: u16 = 53;
pub const SELECT_COMMAND: u16 = 54;
pub const LIST_MEDIA_PLAYER: u16 = 63;
pub const MEDIA_PLAYER_STATE: u16 = 64;
pub const MEDIA_PLAYER_COMMAND: u16 = 65;
pub const LIST_EVENT: u16 = 107;
pub const EVENT: u16 = 108;
pub const SUBSCRIBE_VOICE_ASSISTANT: u16 = 89;
pub const VOICE_REQUEST: u16 = 90;
pub const VOICE_RESPONSE: u16 = 91;
pub const VOICE_EVENT: u16 = 92;
pub const VOICE_AUDIO: u16 = 106;
pub const VOICE_ANNOUNCE_FINISHED: u16 = 120;
pub const VOICE_CONFIGURATION_REQUEST: u16 = 121;
pub const VOICE_CONFIGURATION_RESPONSE: u16 = 122;
pub const VOICE_SET_CONFIGURATION: u16 = 123;
pub const NOISE_SET_KEY_REQUEST: u16 = 124;
pub const NOISE_SET_KEY_RESPONSE: u16 = 125;

/// The voice pipeline's events, as the device reacts to them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceEvent {
    Error = 0,
    RunStart = 1,
    RunEnd = 2,
    SttStart = 3,
    SttEnd = 4,
    IntentStart = 5,
    IntentEnd = 6,
    TtsStart = 7,
    TtsEnd = 8,
    SttVadStart = 11,
    SttVadEnd = 12,
}

/// The API version Moli speaks (the device warns below 1.14).
const API_MAJOR: u64 = 1;
const API_MINOR: u64 = 14;

#[must_use]
pub fn hello() -> Vec<u8> {
    Writer::new()
        .str(1, "Moli OS")
        .uint(2, API_MAJOR)
        .uint(3, API_MINOR)
        .finish()
}

/// What the device says of itself (`DeviceInfoResponse`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeviceInfo {
    pub name: String,
    pub friendly_name: String,
    pub mac: String,
    pub esphome_version: String,
    pub model: String,
    pub manufacturer: String,
    pub project: String,
    pub project_version: String,
    pub voice_flags: u32,
    /// It can take an encryption key from a client (pi: encryption: without a key).
    pub encryption_supported: bool,
}

#[must_use]
pub fn device_info(payload: &[u8]) -> Option<DeviceInfo> {
    let m = parse(payload)?;
    let text = |n| m.str(n).unwrap_or_default().to_owned();
    Some(DeviceInfo {
        name: text(2),
        mac: text(3),
        esphome_version: text(4),
        model: text(6),
        project: text(8),
        project_version: text(9),
        manufacturer: text(12),
        friendly_name: text(13),
        voice_flags: u32::try_from(m.uint(17).unwrap_or(0)).unwrap_or(0),
        encryption_supported: m.bool(19),
    })
}

/// NoiseEncryptionSetKeyRequest: the key in base64 (the device decodes it).
#[must_use]
pub fn set_key(key_base64: &str) -> Vec<u8> {
    Writer::new().str(1, key_base64).finish()
}

/// An entity of interest: its key (the handle of every later message) and name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entity {
    pub key: u32,
    pub name: String,
}

/// `ListEntitiesMediaPlayerResponse`, `ListEntitiesEventResponse` or
/// `ListEntitiesSwitchResponse`: key 2, name 3.
#[must_use]
pub fn entity(payload: &[u8]) -> Option<Entity> {
    let m = parse(payload)?;
    Some(Entity {
        key: m.fixed32(2)?,
        name: m.str(3).unwrap_or_default().to_owned(),
    })
}

/// `EntityCategory`: the device's own settings (`restart`, `safe_mode`,
/// `factory_reset`…), not what it measures or drives.
pub const CATEGORY_CONFIG: u64 = 1;
/// `EntityCategory`: the device's own diagnostics (Wi-Fi signal, uptime,
/// address…), not what it measures or drives.
pub const CATEGORY_DIAGNOSTIC: u64 = 2;

/// A sensor, binary sensor, text sensor, switch, number or select as the
/// device lists it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listed {
    pub object_id: String,
    pub key: u32,
    pub name: String,
    /// Sensors only: `kW`, `kWh`, `°C`…
    pub unit: String,
    /// Sensors only: decimals the device means (negative: none said).
    pub decimals: i64,
    pub device_class: String,
    pub category: u64,
    pub disabled_by_default: bool,
    /// Numbers only: the range the device accepts and its step.
    pub min: Option<f32>,
    pub max: Option<f32>,
    pub step: Option<f32>,
    /// Selects only: the choices, in the device's order.
    pub options: Vec<String>,
}

/// Field numbers of a `ListEntities…Response`: object_id 1, key 2 and name 3
/// everywhere, the rest moves from one message to the next.
struct Fields {
    unit: Option<u32>,
    decimals: Option<u32>,
    device_class: Option<u32>,
    disabled: u32,
    category: u32,
    /// Numbers: min, max, step.
    range: Option<(u32, u32, u32)>,
    /// Selects: the repeated options.
    options: Option<u32>,
}

/// The entity a `ListEntities…Response` of this `kind` describes (sensor,
/// binary sensor, text sensor, switch, number or select; `None` for another
/// kind).
#[must_use]
pub fn listed(kind: u16, payload: &[u8]) -> Option<Listed> {
    let f = match kind {
        LIST_SENSOR => Fields {
            unit: Some(6),
            decimals: Some(7),
            device_class: Some(9),
            disabled: 12,
            category: 13,
            range: None,
            options: None,
        },
        LIST_BINARY_SENSOR => Fields {
            unit: None,
            decimals: None,
            device_class: Some(5),
            disabled: 7,
            category: 9,
            range: None,
            options: None,
        },
        LIST_TEXT_SENSOR => Fields {
            unit: None,
            decimals: None,
            device_class: Some(8),
            disabled: 6,
            category: 7,
            range: None,
            options: None,
        },
        LIST_SWITCH => Fields {
            unit: None,
            decimals: None,
            device_class: Some(9),
            disabled: 7,
            category: 8,
            range: None,
            options: None,
        },
        LIST_NUMBER => Fields {
            unit: Some(11),
            decimals: None,
            device_class: Some(13),
            disabled: 9,
            category: 10,
            range: Some((6, 7, 8)),
            options: None,
        },
        LIST_SELECT => Fields {
            unit: None,
            decimals: None,
            device_class: None,
            disabled: 7,
            category: 8,
            range: None,
            options: Some(6),
        },
        _ => return None,
    };
    let m = parse(payload)?;
    let text = |n| m.str(n).unwrap_or_default().to_owned();
    Some(Listed {
        object_id: text(1),
        key: m.fixed32(2)?,
        name: text(3),
        unit: f.unit.map(text).unwrap_or_default(),
        // int32: a negative number arrives as a 64-bit two's complement.
        #[allow(clippy::cast_possible_wrap)]
        decimals: f.decimals.map_or(-1, |n| m.uint(n).map_or(0, |d| d as i64)),
        device_class: f.device_class.map(text).unwrap_or_default(),
        category: m.uint(f.category).unwrap_or(0),
        disabled_by_default: m.bool(f.disabled),
        min: f.range.and_then(|(n, _, _)| m.float(n)),
        max: f.range.and_then(|(_, n, _)| m.float(n)),
        step: f.range.and_then(|(_, _, n)| m.float(n)),
        options: f.options.map_or_else(Vec::new, |n| {
            m.all_bytes(n)
                .filter_map(|b| std::str::from_utf8(b).ok().map(str::to_owned))
                .collect()
        }),
    })
}

/// `SensorStateResponse`: which sensor, and its value (`None`: none yet).
#[must_use]
pub fn sensor_state(payload: &[u8]) -> Option<(u32, Option<f32>)> {
    let m = parse(payload)?;
    let value = m.float(2).unwrap_or(0.0);
    let missing = m.bool(3) || !value.is_finite();
    Some((m.fixed32(1)?, (!missing).then_some(value)))
}

/// `BinarySensorStateResponse`: which one, and its state (`None`: none yet).
#[must_use]
pub fn binary_state(payload: &[u8]) -> Option<(u32, Option<bool>)> {
    let m = parse(payload)?;
    Some((m.fixed32(1)?, (!m.bool(3)).then(|| m.bool(2))))
}

/// `TextSensorStateResponse`: which one, and its text (`None`: none yet).
#[must_use]
pub fn text_state(payload: &[u8]) -> Option<(u32, Option<String>)> {
    let m = parse(payload)?;
    let text = m.str(2).unwrap_or_default().to_owned();
    Some((m.fixed32(1)?, (!m.bool(3)).then_some(text)))
}

/// The media player's state: 0 none, 1 idle, 2 playing, 3 paused, 4 announcing, 5 off, 6 on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediaState {
    pub key: u32,
    pub state: u64,
    pub volume: f32,
    pub muted: bool,
}

#[must_use]
pub fn media_state(payload: &[u8]) -> Option<MediaState> {
    let m = parse(payload)?;
    Some(MediaState {
        key: m.fixed32(1)?,
        state: m.uint(2).unwrap_or(0),
        volume: m.float(3).unwrap_or(0.0),
        muted: m.bool(4),
    })
}

/// `MediaPlayerCommandRequest`: the volume, 0 to 1.
#[must_use]
pub fn set_volume(key: u32, volume: f32) -> Vec<u8> {
    Writer::new()
        .fixed32(1, key)
        .bool(4, true)
        .float(5, volume.clamp(0.0, 1.0))
        .finish()
}

/// `MediaPlayerCommandRequest`: play `url` as an announcement (over what
/// plays, which comes back afterwards).
#[must_use]
pub fn announce(key: u32, url: &str) -> Vec<u8> {
    Writer::new()
        .fixed32(1, key)
        .bool(6, true)
        .str(7, url)
        .bool(8, true)
        .bool(9, true)
        .finish()
}

/// Stop only the announcement pipeline, preserving ordinary media playback.
#[must_use]
pub fn stop_announcement(key: u32) -> Vec<u8> {
    Writer::new()
        .fixed32(1, key)
        .bool(2, true)
        .uint(3, 2)
        .bool(8, true)
        .bool(9, true)
        .finish()
}

/// `MediaPlayerCommandRequest`: mute (3) or unmute (4).
#[must_use]
pub fn set_muted(key: u32, muted: bool) -> Vec<u8> {
    Writer::new()
        .fixed32(1, key)
        .bool(2, true)
        .uint(3, if muted { 3 } else { 4 })
        .finish()
}

/// `SwitchStateResponse`: which switch, and whether it is on.
#[must_use]
pub fn switch_state(payload: &[u8]) -> Option<(u32, bool)> {
    let m = parse(payload)?;
    Some((m.fixed32(1)?, m.bool(2)))
}

/// `SwitchCommandRequest`: turn a switch on or off.
#[must_use]
pub fn set_switch(key: u32, on: bool) -> Vec<u8> {
    Writer::new().fixed32(1, key).bool(2, on).finish()
}

/// `NumberStateResponse`: which number, and its value (`None`: none yet).
#[must_use]
pub fn number_state(payload: &[u8]) -> Option<(u32, Option<f32>)> {
    let m = parse(payload)?;
    let value = m.float(2).unwrap_or(0.0);
    let missing = m.bool(3) || !value.is_finite();
    Some((m.fixed32(1)?, (!missing).then_some(value)))
}

/// `NumberCommandRequest`: set a number.
#[must_use]
pub fn set_number(key: u32, value: f32) -> Vec<u8> {
    Writer::new().fixed32(1, key).float(2, value).finish()
}

/// `SelectStateResponse`: which select, and its choice (`None`: none yet).
#[must_use]
pub fn select_state(payload: &[u8]) -> Option<(u32, Option<String>)> {
    let m = parse(payload)?;
    let choice = m.str(2).unwrap_or_default().to_owned();
    Some((m.fixed32(1)?, (!m.bool(3)).then_some(choice)))
}

/// `SelectCommandRequest`: choose an option.
#[must_use]
pub fn set_select(key: u32, choice: &str) -> Vec<u8> {
    Writer::new().fixed32(1, key).str(2, choice).finish()
}

/// `EventResponse`: which entity, which event (`double_press`…).
#[must_use]
pub fn event(payload: &[u8]) -> Option<(u32, String)> {
    let m = parse(payload)?;
    Some((m.fixed32(1)?, m.str(2).unwrap_or_default().to_owned()))
}

/// `SubscribeLogsRequest`: the device's own log, from `level` up (1 error,
/// 2 warning, 3 info, 5 debug).
#[must_use]
pub fn subscribe_logs(level: u64) -> Vec<u8> {
    Writer::new().uint(1, level).finish()
}

/// `SubscribeLogsResponse`: one line of the device's log and its level,
/// without the terminal's colours.
#[must_use]
pub fn log_line(payload: &[u8]) -> Option<(u64, String)> {
    let m = parse(payload)?;
    let raw = String::from_utf8_lossy(m.bytes(3)?).into_owned();
    let mut plain = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // An escape sequence: up to its final letter.
            for e in chars.by_ref() {
                if e.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            plain.push(c);
        }
    }
    Some((m.uint(1).unwrap_or(0), plain.trim().to_owned()))
}

/// `SubscribeVoiceAssistantRequest`: Moli is the device's voice assistant.
#[must_use]
pub fn subscribe_voice() -> Vec<u8> {
    Writer::new().bool(1, true).finish()
}

/// The device starts (a wake word, its button, a continued conversation) or stops.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VoiceRequest {
    pub start: bool,
    pub conversation_id: String,
    pub flags: u64,
    pub wake_word: String,
}

#[must_use]
pub fn voice_request(payload: &[u8]) -> Option<VoiceRequest> {
    let m = parse(payload)?;
    Some(VoiceRequest {
        start: m.bool(1),
        conversation_id: m.str(2).unwrap_or_default().to_owned(),
        flags: m.uint(3).unwrap_or(0),
        wake_word: m.str(5).unwrap_or_default().to_owned(),
    })
}

/// `VoiceAssistantResponse`: port 0 = the audio comes through the API; or an error.
#[must_use]
pub fn voice_response(error: bool) -> Vec<u8> {
    if error {
        Writer::new().bool(2, true).finish()
    } else {
        Writer::new().uint(1, 0).finish()
    }
}

/// `VoiceAssistantEventResponse` with its data (always strings).
#[must_use]
pub fn voice_event(event: VoiceEvent, data: &[(&str, &str)]) -> Vec<u8> {
    let mut w = Writer::new().uint(1, event as u64);
    for (name, value) in data {
        w = w.msg(2, Writer::new().str(1, name).str(2, value));
    }
    w.finish()
}

/// The microphone's audio (16 kHz, 16-bit, mono, little-endian).
#[must_use]
pub fn voice_audio(payload: &[u8]) -> Option<Vec<u8>> {
    parse(payload)?.bytes(1).map(<[u8]>::to_vec)
}

/// The wake words the device has, the active ones, and how many may be.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WakeWords {
    pub available: Vec<(String, String)>,
    pub active: Vec<String>,
    pub max_active: u64,
}

#[must_use]
pub fn wake_words(payload: &[u8]) -> Option<WakeWords> {
    let m = parse(payload)?;
    Some(WakeWords {
        available: m
            .all_msgs(1)
            .map(|w| {
                (
                    w.str(1).unwrap_or_default().to_owned(),
                    w.str(2).unwrap_or_default().to_owned(),
                )
            })
            .collect(),
        active: m
            .all_bytes(2)
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .collect(),
        max_active: m.uint(3).unwrap_or(0),
    })
}

/// `VoiceAssistantSetConfiguration`: these wake words, and only these, active.
#[must_use]
pub fn set_wake_words(ids: &[&str]) -> Vec<u8> {
    ids.iter()
        .fold(Writer::new(), |w, id| w.str(1, id))
        .finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_messages() {
        let request = Writer::new()
            .bool(1, true)
            .str(2, "conv-1")
            .uint(3, 1)
            .str(5, "Okay Nabu")
            .finish();
        assert_eq!(
            voice_request(&request),
            Some(VoiceRequest {
                start: true,
                conversation_id: "conv-1".into(),
                flags: 1,
                wake_word: "Okay Nabu".into()
            })
        );
        let ok = voice_response(false);
        let ok = parse(&ok).unwrap();
        assert_eq!((ok.uint(1), ok.bool(2)), (Some(0), false));
        let event = voice_event(
            VoiceEvent::IntentEnd,
            &[("conversation_id", "c"), ("continue_conversation", "1")],
        );
        let event = parse(&event).unwrap();
        assert_eq!(event.uint(1), Some(6));
        let data: Vec<_> = event
            .all_msgs(2)
            .map(|d| (d.str(1).unwrap().to_owned(), d.str(2).unwrap().to_owned()))
            .collect();
        assert_eq!(data[1], ("continue_conversation".into(), "1".into()));
        let audio = Writer::new().bytes(1, &[1, 2, 3, 4]).finish();
        assert_eq!(voice_audio(&audio), Some(vec![1, 2, 3, 4]));
        let config = Writer::new()
            .msg(1, Writer::new().str(1, "okay_nabu").str(2, "Okay Nabu"))
            .msg(1, Writer::new().str(1, "hey_jarvis").str(2, "Hey Jarvis"))
            .str(2, "okay_nabu")
            .uint(3, 2)
            .finish();
        let words = wake_words(&config).unwrap();
        assert_eq!(words.available.len(), 2);
        assert_eq!(words.active, ["okay_nabu"]);
        assert_eq!(words.max_active, 2);
        let set = set_wake_words(&["hey_moli", "dis_moli"]);
        let set = parse(&set).unwrap();
        assert_eq!(set.all_bytes(1).count(), 2);
    }

    #[test]
    fn numbers_and_selects_are_listed_read_and_set() {
        use moli_net::proto::Writer;
        let number = Writer::new()
            .str(1, "room_temperature_setpoint")
            .fixed32(2, 9)
            .str(3, "Room temperature setpoint")
            .float(6, 10.0)
            .float(7, 30.0)
            .float(8, 0.5)
            .str(11, "°C")
            .str(13, "temperature")
            .finish();
        let n = listed(LIST_NUMBER, &number).unwrap();
        assert_eq!(
            (n.key, n.min, n.max, n.step),
            (9, Some(10.0), Some(30.0), Some(0.5))
        );
        assert_eq!(
            (n.unit.as_str(), n.device_class.as_str()),
            ("°C", "temperature")
        );
        let select = Writer::new()
            .str(1, "mode")
            .fixed32(2, 4)
            .str(3, "Mode")
            .str(6, "Heating")
            .str(6, "Cooling")
            .finish();
        let l = listed(LIST_SELECT, &select).unwrap();
        assert_eq!(l.options, vec!["Heating".to_owned(), "Cooling".to_owned()]);
        let state = Writer::new().fixed32(1, 9).float(2, 18.5).finish();
        assert_eq!(number_state(&state), Some((9, Some(18.5))));
        let missing = Writer::new().fixed32(1, 9).bool(3, true).finish();
        assert_eq!(number_state(&missing), Some((9, None)));
        let chosen = Writer::new().fixed32(1, 4).str(2, "Cooling").finish();
        assert_eq!(select_state(&chosen), Some((4, Some("Cooling".to_owned()))));
        let set_bytes = set_number(9, 20.0);
        let set = parse(&set_bytes).unwrap();
        assert_eq!((set.fixed32(1), set.float(2)), (Some(9), Some(20.0)));
        let pick_bytes = set_select(4, "Heating");
        let pick = parse(&pick_bytes).unwrap();
        assert_eq!(pick.str(2), Some("Heating"));
    }

    #[test]
    fn a_switch_is_read_and_set() {
        let on = Writer::new().fixed32(1, 7).bool(2, true).finish();
        assert_eq!(switch_state(&on), Some((7, true)));
        // A device leaves a false value out.
        let off = Writer::new().fixed32(1, 7).finish();
        assert_eq!(switch_state(&off), Some((7, false)));
        assert_eq!(switch_state(&[]), None);
        let command = set_switch(7, true);
        let m = parse(&command).unwrap();
        assert_eq!((m.fixed32(1), m.bool(2)), (Some(7), true));
        assert!(!parse(&set_switch(7, false)).unwrap().bool(2));
    }

    #[test]
    fn sensors_are_listed_and_read() {
        // The P1 meter's import, as an ESPHome 2026 device lists it.
        let sensor = Writer::new()
            .str(1, "p1_momentary_active_import")
            .fixed32(2, 42)
            .str(3, "P1 Momentary Active Import")
            .str(6, "kW")
            .uint(7, 3)
            .str(9, "power")
            .finish();
        let s = listed(LIST_SENSOR, &sensor).unwrap();
        assert_eq!(s.object_id, "p1_momentary_active_import");
        assert_eq!((s.key, s.unit.as_str(), s.decimals), (42, "kW", 3));
        assert_eq!((s.category, s.disabled_by_default), (0, false));
        // A diagnostic: the Wi-Fi signal (category 2, field 13).
        let wifi = Writer::new()
            .str(1, "signal")
            .fixed32(2, 43)
            .str(3, "Signal")
            .uint(13, 2)
            .finish();
        assert_eq!(
            listed(LIST_SENSOR, &wifi).unwrap().category,
            CATEGORY_DIAGNOSTIC
        );
        // A switch's category is field 8, not 13.
        let led = Writer::new()
            .str(1, "led")
            .fixed32(2, 5)
            .uint(8, 2)
            .finish();
        let led = listed(LIST_SWITCH, &led).unwrap();
        assert_eq!((led.category, led.decimals), (CATEGORY_DIAGNOSTIC, -1));
        assert_eq!(listed(LIST_MEDIA_PLAYER, &led_bytes()), None);

        let value = Writer::new().fixed32(1, 42).float(2, 0.16).finish();
        assert_eq!(sensor_state(&value), Some((42, Some(0.16))));
        let missing = Writer::new().fixed32(1, 42).bool(3, true).finish();
        assert_eq!(sensor_state(&missing), Some((42, None)));
        let nan = Writer::new().fixed32(1, 42).float(2, f32::NAN).finish();
        assert_eq!(sensor_state(&nan), Some((42, None)));
        let open = Writer::new().fixed32(1, 7).bool(2, true).finish();
        assert_eq!(binary_state(&open), Some((7, Some(true))));
        let text = Writer::new().fixed32(1, 9).str(2, "XYZ0000000").finish();
        assert_eq!(text_state(&text), Some((9, Some("XYZ0000000".into()))));
    }

    fn led_bytes() -> Vec<u8> {
        Writer::new().fixed32(2, 1).finish()
    }

    #[test]
    fn hello_announces_moli_and_api_1_14() {
        let bytes = hello();
        let m = parse(&bytes).unwrap();
        assert_eq!(m.str(1), Some("Moli OS"));
        assert_eq!((m.uint(2), m.uint(3)), (Some(1), Some(14)));
    }

    #[test]
    fn device_info_is_read() {
        let payload = Writer::new()
            .str(2, "home-assistant-voice-0a8ccb")
            .str(3, "AA:BB:CC:DD:EE:FF")
            .str(4, "2026.3.2")
            .str(6, "Home Assistant Voice PE")
            .str(13, "Home Assistant Voice 0a8ccb")
            .uint(17, 61)
            .finish();
        let info = device_info(&payload).unwrap();
        assert_eq!(info.friendly_name, "Home Assistant Voice 0a8ccb");
        assert_eq!(info.voice_flags, 61);
        assert_eq!(info.esphome_version, "2026.3.2");
    }

    #[test]
    fn device_log_lines_lose_their_colours() {
        let line = Writer::new()
            .uint(1, 2)
            .bytes(3, b"\x1b[0;33m[W][speaker_media_player:123]: Failed\x1b[0m")
            .finish();
        assert_eq!(
            log_line(&line),
            Some((2, "[W][speaker_media_player:123]: Failed".to_owned()))
        );
        assert_eq!(parse(&subscribe_logs(3)).unwrap().uint(1), Some(3));
    }

    #[test]
    fn an_announcement_is_a_url_marked_as_one() {
        let message = announce(7, "http://moli/api/voice/a.wav");
        let m = parse(&message).unwrap();
        assert_eq!(m.fixed32(1), Some(7));
        assert_eq!(m.str(7), Some("http://moli/api/voice/a.wav"));
    }

    #[test]
    fn media_player_messages() {
        let listed = Writer::new()
            .fixed32(2, 0x1234_5678)
            .str(3, "Media Player")
            .finish();
        assert_eq!(
            entity(&listed),
            Some(Entity {
                key: 0x1234_5678,
                name: "Media Player".into()
            })
        );
        let state = Writer::new()
            .fixed32(1, 7)
            .uint(2, 1)
            .float(3, 0.5)
            .bool(4, false)
            .finish();
        assert_eq!(
            media_state(&state),
            Some(MediaState {
                key: 7,
                state: 1,
                volume: 0.5,
                muted: false
            })
        );
        let bytes = set_volume(7, 1.7);
        let command = parse(&bytes).unwrap();
        assert_eq!(command.fixed32(1), Some(7));
        assert!(command.bool(4));
        assert_eq!(command.float(5), Some(1.0), "clamped");
        let bytes = set_muted(7, true);
        let mute = parse(&bytes).unwrap();
        assert_eq!((mute.bool(2), mute.uint(3)), (true, Some(3)));
    }
}
