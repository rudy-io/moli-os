//! Plugs that measure their draw, counted without being declared.
//!
//! Each becomes an `appliance` meter integrated from its power: never added
//! to a total nor taken from what circuits leave over, so no figure of the
//! house changes, a line is added. Only what is plainly a plug: a device
//! that switches (a writable on/off) and says exactly one power, in W (a
//! clamp with several channels, an inverter, a battery are left alone).
//! A device `[energy]` reads already, in any way, keeps its declaration.

use std::collections::HashSet;

use moli_core::{Device, Kind, Label, Semantic, Unit};

use crate::config::{Config, MeterConfig, Reset, Role};

/// The meters to add to `config` for these devices (with their labels),
/// sorted by id. None with `auto_plugs = false`.
#[must_use]
pub fn meters(config: &Config, devices: &[(&Device, &Label)]) -> Vec<MeterConfig> {
    if !config.auto_plugs {
        return Vec::new();
    }
    let read = declared(config);
    // Ids already taken, by a declared meter or one added here: a second
    // meter under the same id would stop the energy module from starting.
    let mut taken: HashSet<String> = config.meters.iter().map(|m| m.id.clone()).collect();
    let mut found: Vec<MeterConfig> = devices
        .iter()
        .filter(|(d, _)| !read.contains(d.id.as_str()))
        .filter_map(|(d, label)| {
            let key = power_of(d)?;
            let id = id_of(d.id.as_str());
            if !taken.insert(id.clone()) {
                return None;
            }
            let name = label
                .name
                .as_deref()
                .filter(|n| !n.trim().is_empty())
                .unwrap_or(&d.native_name);
            Some(meter(id, name, format!("{}/{key}", d.id.as_str())))
        })
        .collect();
    found.sort_by(|a, b| a.id.cmp(&b.id));
    found
}

/// The storage key of a plug's meter: never changes while its device id
/// does not, and two device ids never share one. Letters and digits stay,
/// `:` becomes `-`, any other byte is written `_` and its two hex digits
/// (`tuya:bf00…` → `auto-tuya-bf00…`, `foo:bar-baz` → `auto-foo-bar_2dbaz`,
/// `foo-bar:baz` → `auto-foo_2dbar-baz`).
#[must_use]
pub fn id_of(device: &str) -> String {
    use std::fmt::Write as _;
    let mut id = String::from("auto-");
    for b in device.bytes() {
        match b {
            b':' => id.push('-'),
            b if b.is_ascii_alphanumeric() => id.push(char::from(b)),
            b => {
                let _ = write!(id, "_{b:02x}");
            }
        }
    }
    id
}

/// The devices any part of `[energy]` reads: meters (their point, power,
/// price, `share.while` and the devices they feed), the live gauge, the
/// battery.
fn declared(config: &Config) -> HashSet<String> {
    let mut points: Vec<&str> = Vec::new();
    for m in &config.meters {
        points.push(&m.point);
        points.extend(m.power.as_deref());
        points.extend(m.price_point.as_deref());
        points.extend(m.share.as_ref().map(|s| s.when.as_str()));
    }
    points.extend(config.live.as_ref().map(|l| l.power.as_str()));
    if let Some(b) = &config.battery {
        points.extend(b.soc.as_deref());
        points.extend(b.power.as_deref());
    }
    let mut devices: HashSet<String> = points
        .into_iter()
        .filter_map(|p| p.split_once('/').map(|(d, _)| d.to_owned()))
        .collect();
    devices.extend(config.meters.iter().flat_map(|m| m.feeds.iter().cloned()));
    devices
}

/// The key of a plug's only power point: a writable on/off and one numeric
/// power in W, nothing else counts.
fn power_of(device: &Device) -> Option<&str> {
    let switches = device
        .points
        .iter()
        .any(|p| p.semantic == Semantic::OnOff && p.access.write && matches!(p.kind, Kind::Binary));
    let mut powers = device.points.iter().filter(|p| {
        p.semantic == Semantic::Power
            && p.unit == Some(Unit::Watt)
            && matches!(p.kind, Kind::Numeric { .. })
    });
    let power = powers.next()?;
    (switches && powers.next().is_none()).then_some(&*power.key)
}

fn meter(id: String, name: &str, point: String) -> MeterConfig {
    MeterConfig {
        id,
        name: name.to_owned(),
        point,
        role: Role::Appliance,
        price: None,
        price_point: None,
        price_extra: None,
        kwh_per_unit: None,
        power: None,
        reset: Reset::Auto,
        period: None,
        integrate: true,
        within: None,
        feeds: Vec::new(),
        estimate: false,
        history: false,
        share: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moli_core::{Access, DeviceId, InstanceId, PointSpec};

    fn point(
        key: &str,
        kind: Kind,
        unit: Option<Unit>,
        semantic: Semantic,
        write: bool,
    ) -> PointSpec {
        PointSpec {
            key: key.into(),
            label: key.into(),
            kind,
            access: Access { read: true, write },
            unit,
            semantic,
        }
    }

    fn numeric() -> Kind {
        Kind::Numeric {
            min: Some(0.0),
            max: None,
            step: None,
        }
    }

    fn switch() -> PointSpec {
        point("switch_1", Kind::Binary, None, Semantic::OnOff, true)
    }

    fn watts(key: &str) -> PointSpec {
        point(key, numeric(), Some(Unit::Watt), Semantic::Power, false)
    }

    fn device(id: &str, points: Vec<PointSpec>) -> Device {
        Device {
            id: DeviceId::from(id),
            instance: InstanceId::from("tuya"),
            native_name: "Smart Plug".into(),
            manufacturer: None,
            model: None,
            description: None,
            native_room: None,
            members: Vec::new(),
            points,
        }
    }

    fn config(meters: &str) -> Config {
        toml::from_str(&format!("{meters}\n")).unwrap()
    }

    fn found(config: &Config, devices: &[Device]) -> Vec<MeterConfig> {
        let label = Label::default();
        let list: Vec<(&Device, &Label)> = devices.iter().map(|d| (d, &label)).collect();
        meters(config, &list)
    }

    #[test]
    fn a_measured_plug_is_counted_as_an_appliance() {
        let plug = device(
            "tuya:bf0000000000000000plug",
            vec![switch(), watts("cur_power")],
        );
        let named = Label {
            name: Some("Télé".into()),
            ..Label::default()
        };
        let m = meters(&config(""), &[(&plug, &named)]);
        assert_eq!(m.len(), 1);
        let m = &m[0];
        assert_eq!(m.id, "auto-tuya-bf0000000000000000plug");
        assert_eq!(m.name, "Télé");
        assert_eq!(m.point, "tuya:bf0000000000000000plug/cur_power");
        assert_eq!(m.role, Role::Appliance);
        assert!(m.integrate && m.within.is_none() && m.power.is_none());
        // Without a label, the device's own name.
        assert_eq!(found(&config(""), &[plug])[0].name, "Smart Plug");
    }

    #[test]
    fn what_is_not_plainly_a_plug_is_left_alone() {
        let clamp = device(
            "z2m:clamp",
            vec![switch(), watts("power_a"), watts("power_b")],
        );
        let sensor = device("z2m:meter", vec![watts("power")]);
        let read_only = device(
            "z2m:ro",
            vec![
                point("state", Kind::Binary, None, Semantic::OnOff, false),
                watts("power"),
            ],
        );
        let in_va = device(
            "z2m:va",
            vec![
                switch(),
                point(
                    "power",
                    numeric(),
                    Some(Unit::VoltAmpere),
                    Semantic::ApparentPower,
                    false,
                ),
            ],
        );
        assert!(found(&config(""), &[clamp, sensor, read_only, in_va]).is_empty());
    }

    #[test]
    fn a_declared_device_keeps_its_declaration() {
        let config = config(
            r#"
[[meter]]
id = "prise-7ankwn"
name = "Serveurs"
point = "tuya:bf00000000000000ankwn/cur_power"
role = "circuit"
integrate = true

[[meter]]
id = "clim"
name = "Clim"
point = "shelly:em/energy"
role = "circuit"
power = "shelly:em2/power"
feeds = ["airzone:salon"]

[[meter]]
id = "bureau"
name = "Bureau"
point = "tuya:bf00000000000000ankwn/cur_power"
role = "appliance"
integrate = true

[[meter]]
id = "imprimante"
name = "Imprimante"
point = "tuya:bf00000000000000ankwn/cur_power"
role = "appliance"
integrate = true
share = { of = "bureau", while = "klipper:k2/printing" }

[live]
power = "z2m:linky/apparent_power"
max = 9000
"#,
        );
        let devices = [
            device(
                "tuya:bf00000000000000ankwn",
                vec![switch(), watts("cur_power")],
            ),
            device("shelly:em2", vec![switch(), watts("power")]),
            device("airzone:salon", vec![switch(), watts("power")]),
            device("z2m:linky", vec![switch(), watts("power")]),
            device("klipper:k2", vec![switch(), watts("power")]),
            device(
                "tuya:bf000000000000000new",
                vec![switch(), watts("cur_power")],
            ),
        ];
        let m = found(&config, &devices);
        assert_eq!(
            m.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["auto-tuya-bf000000000000000new"]
        );
    }

    #[test]
    fn a_meter_already_under_its_id_or_switched_off_adds_nothing() {
        let plug = device(
            "tuya:bf0000000000000000plug",
            vec![switch(), watts("cur_power")],
        );
        let kept = config(
            r#"
[[meter]]
id = "auto-tuya-bf0000000000000000plug"
name = "Télé"
point = "tuya:bf0000000000000000plug/add_ele"
role = "appliance"
"#,
        );
        assert!(found(&kept, std::slice::from_ref(&plug)).is_empty());
        assert!(found(&config("auto_plugs = false"), &[plug]).is_empty());
    }

    #[test]
    fn the_added_meters_pass_the_checks() {
        let mut c = config("");
        c.meters = found(
            &c,
            &[
                device(
                    "tuya:bf0000000000000000plug",
                    vec![switch(), watts("cur_power")],
                ),
                device("meross:1.2.x", vec![switch(), watts("power")]),
            ],
        );
        assert_eq!(c.meters[0].id, "auto-meross-1_2e2_2ex");
        c.check().unwrap();
    }

    #[test]
    fn two_devices_never_share_an_id() {
        let plug = |id: &str| device(id, vec![switch(), watts("power")]);
        let devices = [
            plug("foo:bar-baz"),
            plug("foo-bar:baz"),
            plug("meross:a.b"),
            plug("meross:a-b"),
            plug("meross:a_b"),
            plug("z2m:prise:1"),
            plug("z2m:prise-1"),
        ];
        let mut c = config("");
        c.meters = found(&c, &devices);
        assert_eq!(
            c.meters.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            [
                "auto-foo-bar_2dbaz",
                "auto-foo_2dbar-baz",
                "auto-meross-a_2db",
                "auto-meross-a_2eb",
                "auto-meross-a_5fb",
                "auto-z2m-prise-1",
                "auto-z2m-prise_2d1",
            ]
        );
        c.check().unwrap();
    }

    #[test]
    fn the_same_device_twice_or_a_declared_id_adds_one_meter_at_most() {
        let plug = |id: &str| device(id, vec![switch(), watts("power")]);
        // The id another device would get, taken by a declared meter.
        let c = config(
            r#"
[[meter]]
id = "auto-shelly-plug"
name = "Prise"
point = "shelly:other/energy"
role = "circuit"
"#,
        );
        let mut all = c.clone();
        all.meters.extend(found(
            &c,
            &[plug("shelly:plug"), plug("tuya:x"), plug("tuya:x")],
        ));
        assert_eq!(
            all.meters.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["auto-shelly-plug", "auto-tuya-x"]
        );
        all.check().unwrap();
    }
}
