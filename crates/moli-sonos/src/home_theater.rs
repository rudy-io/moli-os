//! Home-theater tuning through the soundbar, never the bonded satellites.

use anyhow::{Context as _, bail};
use moli_core::{Kind, PointSpec, Semantic, Value};
use moli_net::upnp::{tag, unescape};

use super::{RENDERING, point, soap};

const PROPERTIES: (&str, &str) = (
    "/DeviceProperties/Control",
    "urn:schemas-upnp-org:service:DeviceProperties:1",
);
const TOPOLOGY: (&str, &str) = (
    "/ZoneGroupTopology/Control",
    "urn:schemas-upnp-org:service:ZoneGroupTopology:1",
);

#[derive(Clone, Copy, Debug)]
enum Shape {
    Toggle,
    Level(i32),
    MusicMode,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Setting {
    pub key: &'static str,
    label: &'static str,
    eq: Option<&'static str>,
    shape: Shape,
    action: &'static str,
    result: &'static str,
}

const SETTINGS: [Setting; 9] = [
    Setting {
        key: "surround_enabled",
        label: "pilotes.sonos.surround_enabled",
        eq: Some("SurroundEnable"),
        shape: Shape::Toggle,
        action: "GetEQ",
        result: "CurrentValue",
    },
    Setting {
        key: "surround_tv",
        label: "pilotes.sonos.surround_tv",
        eq: Some("SurroundLevel"),
        shape: Shape::Level(15),
        action: "GetEQ",
        result: "CurrentValue",
    },
    Setting {
        key: "surround_music",
        label: "pilotes.sonos.surround_music",
        eq: Some("MusicSurroundLevel"),
        shape: Shape::Level(15),
        action: "GetEQ",
        result: "CurrentValue",
    },
    Setting {
        key: "surround_music_mode",
        label: "pilotes.sonos.surround_music_mode",
        eq: Some("SurroundMode"),
        shape: Shape::MusicMode,
        action: "GetEQ",
        result: "CurrentValue",
    },
    Setting {
        key: "night_mode",
        label: "pilotes.sonos.night_mode",
        eq: Some("NightMode"),
        shape: Shape::Toggle,
        action: "GetEQ",
        result: "CurrentValue",
    },
    Setting {
        key: "speech_enhancement",
        label: "pilotes.sonos.speech_enhancement",
        eq: Some("DialogLevel"),
        shape: Shape::Toggle,
        action: "GetEQ",
        result: "CurrentValue",
    },
    Setting {
        key: "bass",
        label: "pilotes.sonos.bass",
        eq: None,
        shape: Shape::Level(10),
        action: "GetBass",
        result: "CurrentBass",
    },
    Setting {
        key: "treble",
        label: "pilotes.sonos.treble",
        eq: None,
        shape: Shape::Level(10),
        action: "GetTreble",
        result: "CurrentTreble",
    },
    Setting {
        key: "loudness",
        label: "pilotes.sonos.loudness",
        eq: None,
        shape: Shape::Toggle,
        action: "GetLoudness",
        result: "CurrentLoudness",
    },
];

pub(super) fn setting(key: &str) -> Option<&'static Setting> {
    SETTINGS.iter().find(|s| s.key == key)
}

impl Setting {
    fn kind(self) -> Kind {
        match self.shape {
            Shape::Toggle => Kind::Binary,
            Shape::MusicMode => Kind::Enum {
                values: vec!["ambient".into(), "full".into()],
            },
            Shape::Level(limit) => Kind::Numeric {
                min: Some(f64::from(-limit)),
                max: Some(f64::from(limit)),
                step: Some(1.0),
            },
        }
    }

    fn spec(self) -> PointSpec {
        point(
            self.key,
            &moli_i18n::tr(self.label),
            self.kind(),
            true,
            None,
            Semantic::Other,
        )
    }

    fn decode(self, xml: &str) -> Value {
        let Some(raw) = tag(xml, self.result).and_then(|s| s.trim().parse::<i64>().ok()) else {
            return Value::Null;
        };
        match (self.shape, raw) {
            (Shape::Toggle, 0 | 1) => Value::Bool(raw == 1),
            (Shape::MusicMode, 0) => Value::from("ambient"),
            (Shape::MusicMode, 1) => Value::from("full"),
            (Shape::Level(limit), n) if (-i64::from(limit)..=i64::from(limit)).contains(&n) => {
                Value::Int(n)
            }
            _ => Value::Null,
        }
    }

    fn encode(self, value: &Value) -> anyhow::Result<String> {
        match (self.shape, value) {
            (Shape::Toggle, Value::Bool(on)) => Ok(if *on { "1" } else { "0" }.to_owned()),
            (Shape::MusicMode, Value::Text(mode)) if &**mode == "ambient" => Ok("0".to_owned()),
            (Shape::MusicMode, Value::Text(mode)) if &**mode == "full" => Ok("1".to_owned()),
            (Shape::Level(limit), value) => {
                let n = value.as_f64().context("numeric tuning value required")?;
                if !n.is_finite()
                    || n.fract() != 0.0
                    || n < f64::from(-limit)
                    || n > f64::from(limit)
                {
                    bail!(moli_i18n::tr!("pilotes.sonos.reglage_invalide"));
                }
                Ok(format!("{n:.0}"))
            }
            _ => bail!(moli_i18n::tr!("pilotes.sonos.reglage_invalide")),
        }
    }

    async fn read(self, host: &str) -> Value {
        let mut args = vec![("InstanceID", "0")];
        if let Some(eq) = self.eq {
            args.push(("EQType", eq));
        }
        if self.key == "loudness" {
            args.push(("Channel", "Master"));
        }
        match soap(host, RENDERING, self.action, &args).await {
            Ok(xml) => self.decode(&xml),
            Err(_) => Value::Null,
        }
    }

    pub(super) async fn write(self, host: &str, value: &Value) -> anyhow::Result<()> {
        let encoded = self.encode(value)?;
        let mut args = vec![("InstanceID", "0")];
        let (action, desired) = match self.key {
            "bass" => ("SetBass", "DesiredBass"),
            "treble" => ("SetTreble", "DesiredTreble"),
            "loudness" => {
                args.push(("Channel", "Master"));
                ("SetLoudness", "DesiredLoudness")
            }
            _ => {
                args.push(("EQType", self.eq.context("not an EQ setting")?));
                ("SetEQ", "DesiredValue")
            }
        };
        args.push((desired, &encoded));
        soap(host, RENDERING, action, &args).await?;
        Ok(())
    }
}

/// Discover capabilities from successful readings. A timeout remains retryable,
/// and losing a reading never removes a previously discovered control.
pub(super) fn discover_controls(values: &[(&str, Value)], supported: &mut Vec<Setting>) -> bool {
    let mut changed = false;
    for (key, value) in values {
        if *value != Value::Null
            && !supported.iter().any(|s| s.key == *key)
            && let Some(s) = setting(key)
        {
            supported.push(*s);
            changed = true;
        }
    }
    changed
}

pub(super) fn specs(supported: &[Setting]) -> Vec<PointSpec> {
    let mut specs: Vec<_> = supported.iter().map(|s| s.spec()).collect();
    for (key, label, kind) in [
        (
            "audio_format",
            moli_i18n::tr!("pilotes.sonos.audio_format"),
            Kind::Text,
        ),
        (
            "surround_left",
            moli_i18n::tr!("pilotes.sonos.surround_left"),
            Kind::Binary,
        ),
        (
            "surround_right",
            moli_i18n::tr!("pilotes.sonos.surround_right"),
            Kind::Binary,
        ),
        (
            "trueplay_available",
            moli_i18n::tr!("pilotes.sonos.trueplay_available"),
            Kind::Binary,
        ),
        (
            "trueplay_enabled",
            moli_i18n::tr!("pilotes.sonos.trueplay_enabled"),
            Kind::Binary,
        ),
    ] {
        specs.push(point(key, &label, kind, false, None, Semantic::Other));
    }
    specs
}

pub(super) async fn poll(host: &str, udn: &str) -> Vec<(&'static str, Value)> {
    let mut values = Vec::new();
    for s in SETTINGS {
        values.push((s.key, s.read(host).await));
    }
    let zone = soap(host, PROPERTIES, "GetZoneInfo", &[]).await.ok();
    let format = zone
        .as_deref()
        .and_then(|xml| tag(xml, "HTAudioIn"))
        .map_or(Value::Null, |code| Value::from(audio_format(code)));
    values.push(("audio_format", format));
    let calibration = soap(
        host,
        RENDERING,
        "GetRoomCalibrationStatus",
        &[("InstanceID", "0")],
    )
    .await
    .ok();
    for (key, field) in [
        ("trueplay_available", "RoomCalibrationAvailable"),
        ("trueplay_enabled", "RoomCalibrationEnabled"),
    ] {
        let value = match calibration.as_deref().and_then(|xml| tag(xml, field)) {
            Some("0") => Value::Bool(false),
            Some("1") => Value::Bool(true),
            _ => Value::Null,
        };
        values.push((key, value));
    }
    let topology = soap(host, TOPOLOGY, "GetZoneGroupState", &[]).await.ok();
    let bonded = topology
        .as_deref()
        .and_then(|xml| tag(xml, "ZoneGroupState"))
        .and_then(|xml| surrounds(&unescape(xml), udn));
    values.push((
        "surround_left",
        bonded.map_or(Value::Null, |(left, _)| Value::Bool(left)),
    ));
    values.push((
        "surround_right",
        bonded.map_or(Value::Null, |(_, right)| Value::Bool(right)),
    ));
    values
}

fn audio_format(code: &str) -> &'static str {
    match code.trim() {
        "0" | "21" => "none",
        "22" | "33554454" => "silent",
        "2" | "33554434" => "PCM 2.0",
        "7" | "33554488" => "Dolby Digital 2.0",
        "18" | "84934713" => "Dolby Digital 5.1",
        "33554490" => "Dolby Digital Plus 2.0",
        "84934714" => "Dolby Digital Plus 5.1",
        "118489146" => "Dolby Digital Plus 7.1",
        "33554492" => "Dolby TrueHD 2.0",
        "84934716" => "Dolby TrueHD 5.1",
        "118489148" => "Dolby TrueHD 7.1",
        "33554494" => "Dolby Multichannel PCM 2.0",
        "84934718" => "Dolby Multichannel PCM 5.1",
        "84934721" => "DTS 5.1",
        "84934658" => "Multichannel PCM 5.1",
        "118489090" => "Multichannel PCM 7.1",
        "59" => "Dolby Atmos (DD+)",
        "61" => "Dolby Atmos (TrueHD)",
        "63" => "Dolby Atmos (MAT)",
        _ => "unknown",
    }
}

/// The local UPnP topology's attributes, not arbitrary HTML. Quotes may be
/// either kind. Require an attribute boundary so UUID never matches another key.
fn attribute<'a>(element: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!(" {name}=");
    let tail = element.get(element.find(&needle)? + needle.len()..)?;
    let quote = tail.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    tail.get(1..)?.split(quote).next()
}

/// Association, not reachability: a satellite listed here may still be unplugged.
fn surrounds(xml: &str, udn: &str) -> Option<(bool, bool)> {
    let mut in_bar = false;
    let mut result = (false, false);
    let mut parent_map = false;
    let mut incomplete = false;
    for element in xml
        .split('<')
        .skip(1)
        .filter_map(|part| part.split_once('>').map(|(tag, _)| tag))
    {
        if element.starts_with("ZoneGroupMember ") {
            in_bar = attribute(element, "UUID") == Some(udn);
            if in_bar && let Some(map) = attribute(element, "HTSatChanMapSet") {
                result = channel_map(map, None)?;
                parent_map = true;
            }
            if in_bar && element.ends_with('/') {
                return Some(result);
            }
        } else if in_bar && element == "/ZoneGroupMember" {
            return (!incomplete || parent_map).then_some(result);
        } else if in_bar && element.starts_with("Satellite ") {
            let Some(uuid) = attribute(element, "UUID") else {
                incomplete = true;
                continue;
            };
            let Some(map) = attribute(element, "HTSatChanMapSet") else {
                incomplete = true;
                continue;
            };
            let (left, right) = channel_map(map, Some(uuid))?;
            result.0 |= left;
            result.1 |= right;
        }
    }
    None
}

fn channel_map(map: &str, only: Option<&str>) -> Option<(bool, bool)> {
    let mut result = (false, false);
    for entry in map.split(';').filter(|entry| !entry.is_empty()) {
        let (id, channels) = entry.split_once(':')?;
        if id.is_empty() || channels.is_empty() {
            return None;
        }
        if only.is_some_and(|only| only != id) {
            continue;
        }
        result.0 |= channels.split(',').any(|channel| channel == "LR");
        result.1 |= channels.split(',').any(|channel| channel == "RR");
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use moli_core::Value;

    #[test]
    fn tuning_rejects_bad_values_without_sending_them() {
        let rear = setting("surround_tv").unwrap();
        assert_eq!(rear.encode(&Value::Int(-15)).unwrap(), "-15");
        assert_eq!(rear.encode(&Value::Float(15.0)).unwrap(), "15");
        for value in [
            Value::Int(16),
            Value::Int(-16),
            Value::Float(0.5),
            Value::Float(f64::NAN),
            Value::Bool(true),
        ] {
            assert!(rear.encode(&value).is_err());
        }
        assert_eq!(
            setting("surround_music_mode")
                .unwrap()
                .encode(&Value::from("full"))
                .unwrap(),
            "1"
        );
        assert!(
            setting("surround_music_mode")
                .unwrap()
                .encode(&Value::from("tv_full"))
                .is_err()
        );
        assert!(
            setting("night_mode")
                .unwrap()
                .encode(&Value::Int(1))
                .is_err()
        );
        assert!(setting("bass").unwrap().encode(&Value::Int(11)).is_err());
        assert!(setting("voices_in_rear").is_none());
    }

    #[test]
    fn missing_or_bad_readings_are_unknown_not_off() {
        let enabled = setting("surround_enabled").unwrap();
        assert_eq!(
            enabled.decode("<CurrentValue>0</CurrentValue>"),
            Value::Bool(false)
        );
        assert_eq!(
            enabled.decode("<CurrentValue>1</CurrentValue>"),
            Value::Bool(true)
        );
        assert_eq!(
            enabled.decode("<CurrentValue>3</CurrentValue>"),
            Value::Null
        );
        assert_eq!(enabled.decode("<fault/>"), Value::Null);
        assert_eq!(
            setting("surround_tv")
                .unwrap()
                .decode("<CurrentValue>99</CurrentValue>"),
            Value::Null
        );
        assert_eq!(
            setting("surround_music_mode")
                .unwrap()
                .decode("<CurrentValue>1</CurrentValue>"),
            Value::from("full")
        );
        assert_eq!(audio_format("33554434"), "PCM 2.0");
        assert_eq!(audio_format("84934713"), "Dolby Digital 5.1");
        assert_eq!(audio_format("99999"), "unknown");
    }

    #[test]
    fn topology_only_counts_this_soundbars_surrounds() {
        let xml = r#"<ZoneGroupState><ZoneGroups><ZoneGroup><ZoneGroupMember UUID="OTHER"><Satellite UUID="WRONG" HTSatChanMapSet="WRONG:LR"/></ZoneGroupMember><ZoneGroupMember UUID="BAR"><Satellite UUID="LEFT" HTSatChanMapSet="BAR:LF,RF;LEFT:LR,LTR"/><Satellite UUID="RIGHT" HTSatChanMapSet="BAR:LF,RF;RIGHT:RR,RTR"/></ZoneGroupMember></ZoneGroup></ZoneGroups></ZoneGroupState>"#;
        assert_eq!(surrounds(xml, "BAR"), Some((true, true)));
        assert_eq!(surrounds(xml, "OTHER"), Some((true, false)));
        assert_eq!(surrounds(xml, "ABSENT"), None);
        assert_eq!(
            surrounds("<ZoneGroupMember UUID=\"BAR\"/>", "BAR"),
            Some((false, false))
        );
        assert_eq!(surrounds("garbage", "BAR"), None);
    }

    #[test]
    fn transient_probe_failures_can_recover_on_the_next_poll() {
        let mut supported = Vec::new();
        assert!(!discover_controls(
            &[("surround_tv", Value::Null)],
            &mut supported
        ));
        assert!(supported.is_empty());
        assert!(discover_controls(
            &[("surround_tv", Value::Int(0))],
            &mut supported
        ));
        assert_eq!(supported[0].key, "surround_tv");
        assert!(!discover_controls(
            &[("surround_tv", Value::Null)],
            &mut supported
        ));
        assert_eq!(supported.len(), 1);
        assert!(!discover_controls(
            &[("surround_tv", Value::Int(3))],
            &mut supported
        ));
    }

    #[test]
    fn topology_accepts_parent_channel_maps_and_keeps_missing_data_unknown() {
        let xml = r#"<ZoneGroupMember UUID="BAR" HTSatChanMapSet="BAR:LF,RF;L:LR;R:RR"><Satellite UUID="L"/><Satellite UUID="R"/></ZoneGroupMember>"#;
        assert_eq!(surrounds(xml, "BAR"), Some((true, true)));
        let incomplete = r#"<ZoneGroupMember UUID="BAR"><Satellite UUID="L"/></ZoneGroupMember>"#;
        assert_eq!(surrounds(incomplete, "BAR"), None);
    }
}
