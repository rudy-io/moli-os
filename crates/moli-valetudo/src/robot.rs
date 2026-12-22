//! What one Valetudo robot says on MQTT, and what Moli makes of it.
//!
//! Valetudo follows the Homie convention: `{prefix}/{identifier}/$state`,
//! `$name`, `$nodes` (its capabilities), then one topic per property
//! (`StatusStateAttribute/status`, `BatteryStateAttribute/level`…). A point
//! exists only when the robot announces the node behind it.
//!
//! The keys are those of the Tuya robots (`crates/moli-tuya/src/vacuum.rs`):
//! the dashboard's robot card reads `clean`, `pause`, `dock`, `state`,
//! `battery`, `fan_speed`, `clean_area`, `clean_time`, `fault` and `detail`,
//! whatever the brand. Anything that moves the robot is a `Control`: an
//! agent asking gets a human's approval first.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use moli_core::{Access, Device, DeviceId, InstanceId, Kind, PointSpec, Semantic, Unit, Value};

/// Nodes (Homie) the driver reads.
const BASIC: &str = "BasicControlCapability";
const LOCATE: &str = "LocateCapability";
const FAN: &str = "FanSpeedControlCapability";
const STATUS: &str = "StatusStateAttribute";
const BATTERY: &str = "BatteryStateAttribute";
const STATS: &str = "CurrentStatisticsCapability";

/// The most robots one instance follows: a house has one or two.
pub const MAX_ROBOTS: usize = 16;

/// The most fan presets kept: Valetudo knows seven.
const MAX_PRESETS: usize = 16;

/// The longest identifier, name or preset kept.
const MAX_TEXT: usize = 64;

/// A robot status that belongs to a cleaning session (started, maybe paused).
const IN_SESSION: [&str; 2] = ["cleaning", "paused"];

/// One Valetudo robot, as far as its retained topics have told.
#[derive(Clone, Debug, Default)]
pub struct Robot {
    name: Option<String>,
    /// `$nodes`: `None` until announced (no device before).
    nodes: Option<BTreeSet<String>>,
    /// `FanSpeedControlCapability/preset/$format`.
    presets: Vec<String>,
    /// `$state`: `ready` is online, anything else is not.
    online: Option<bool>,
    status: Option<String>,
    /// `StatusStateAttribute/error` → `severity.level` (`none` when well).
    error_level: Option<String>,
    /// The last value of each point, kept until the device exists.
    values: BTreeMap<&'static str, Value>,
    /// The points the device was last published with.
    published: Option<Vec<PointSpec>>,
}

/// What one message changes.
#[derive(Debug, Default, PartialEq)]
pub struct Update {
    /// The device these values are for, once it exists.
    pub id: Option<DeviceId>,
    /// The device to publish (new, or its points changed).
    pub device: Option<Device>,
    /// Values to publish.
    pub values: Vec<(&'static str, Value)>,
    /// Availability to publish.
    pub online: Option<bool>,
}

/// Every robot of one instance, by Valetudo identifier.
#[derive(Debug, Default)]
pub struct Robots {
    robots: BTreeMap<String, Robot>,
}

impl Robots {
    #[must_use]
    pub fn get(&self, identifier: &str) -> Option<&Robot> {
        self.robots.get(identifier)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.robots.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.robots.is_empty()
    }

    /// One message, `rest` being its topic under `{prefix}/`.
    pub fn apply(&mut self, instance: &InstanceId, rest: &str, payload: &[u8]) -> Update {
        let Some((identifier, property)) = rest.split_once('/') else {
            return Update::default();
        };
        if !valid_identifier(identifier) {
            return Update::default();
        }
        if !self.robots.contains_key(identifier) && self.robots.len() >= MAX_ROBOTS {
            return Update::default();
        }
        let Ok(text) = std::str::from_utf8(payload) else {
            return Update::default();
        };
        let robot = self.robots.entry(identifier.to_owned()).or_default();
        let mut update = Update::default();
        robot.read(property, text.trim(), &mut update);
        robot.publish(instance, identifier, &mut update);
        update
    }
}

/// A Valetudo identifier as it may become a device id.
fn valid_identifier(identifier: &str) -> bool {
    !identifier.is_empty()
        && identifier.len() <= MAX_TEXT
        && identifier
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn bounded(text: &str) -> String {
    text.chars().take(MAX_TEXT).collect()
}

impl Robot {
    #[must_use]
    pub fn online(&self) -> Option<bool> {
        self.online
    }

    #[must_use]
    pub fn has(&self, node: &str) -> bool {
        self.nodes
            .as_ref()
            .is_some_and(|nodes| nodes.contains(node))
    }

    #[must_use]
    pub fn presets(&self) -> &[String] {
        &self.presets
    }

    fn set(&mut self, key: &'static str, value: Value, update: &mut Update) {
        self.values.insert(key, value.clone());
        update.values.push((key, value));
    }

    fn read(&mut self, property: &str, text: &str, update: &mut Update) {
        match property {
            "$state" => {
                // An emptied `$state`: the robot is gone from this broker.
                let online = text == "ready";
                self.online = Some(online);
                update.online = Some(online);
            }
            "$name" if !text.is_empty() => self.name = Some(bounded(text)),
            "$nodes" => {
                self.nodes = Some(
                    text.split(',')
                        .map(str::trim)
                        .filter(|node| !node.is_empty())
                        .map(bounded)
                        .collect(),
                );
            }
            "FanSpeedControlCapability/preset/$format" => {
                self.presets = text
                    .split(',')
                    .map(str::trim)
                    .filter(|preset| !preset.is_empty())
                    .map(bounded)
                    .take(MAX_PRESETS)
                    .collect();
            }
            _ if text.is_empty() => {}
            "FanSpeedControlCapability/preset" => {
                self.set("fan_speed", Value::from(bounded(text).as_str()), update);
            }
            "StatusStateAttribute/status" => {
                let status = bounded(text);
                self.set("state", Value::from(status.as_str()), update);
                let session = IN_SESSION.contains(&status.as_str());
                self.set("clean", Value::Bool(session), update);
                self.set("pause", Value::Bool(status == "paused"), update);
                self.set("dock", Value::Bool(status == "returning"), update);
                self.status = Some(status);
                self.fault(update);
            }
            "StatusStateAttribute/error" => {
                let level = serde_json::from_str::<serde_json::Value>(text)
                    .ok()
                    .and_then(|error| {
                        error
                            .pointer("/severity/level")
                            .and_then(serde_json::Value::as_str)
                            .map(bounded)
                    });
                self.error_level = level;
                self.fault(update);
            }
            "StatusStateAttribute/error_description" => {
                let detail: String = text.chars().take(256).collect();
                self.set("detail", Value::from(detail.as_str()), update);
            }
            "BatteryStateAttribute/level" => {
                if let Ok(level) = text.parse::<i64>()
                    && (0..=100).contains(&level)
                {
                    self.set("battery", Value::Int(level), update);
                }
            }
            "CurrentStatisticsCapability/area" => {
                // Square centimetres, shown in square metres to a tenth.
                if let Ok(area) = text.parse::<u32>() {
                    let square_metres = (f64::from(area) / 1000.0).round() / 10.0;
                    self.set("clean_area", Value::Float(square_metres), update);
                }
            }
            "CurrentStatisticsCapability/time" => {
                if let Ok(seconds) = text.parse::<u32>() {
                    self.set("clean_time", Value::Int(i64::from(seconds)), update);
                }
            }
            _ => {}
        }
    }

    /// `fault`: the robot says `error`, or its error has a severity.
    fn fault(&mut self, update: &mut Update) {
        if self.status.is_none() && self.error_level.is_none() {
            return;
        }
        let error = self.status.as_deref() == Some("error")
            || self
                .error_level
                .as_deref()
                .is_some_and(|level| level != "none");
        self.set("fault", Value::Bool(error), update);
    }

    /// The device, once its nodes are known; again when its points change.
    fn publish(&mut self, instance: &InstanceId, identifier: &str, update: &mut Update) {
        if self.nodes.is_none() {
            // Nothing exists yet: the values wait in `values`.
            update.values.clear();
            update.online = None;
            return;
        }
        update.id = Some(DeviceId::new(instance, identifier));
        let points = self.points();
        if self.published.as_ref() == Some(&points) {
            update
                .values
                .retain(|(key, _)| points.iter().any(|p| &*p.key == *key));
            return;
        }
        self.published = Some(points.clone());
        update.device = Some(Device {
            id: DeviceId::new(instance, identifier),
            instance: instance.clone(),
            native_name: Arc::from(self.name.as_deref().unwrap_or(identifier)),
            manufacturer: None,
            model: Some(Arc::from("Valetudo")),
            description: None,
            native_room: None,
            members: Vec::new(),
            points: points.clone(),
        });
        // A new device starts from everything already known.
        update.values = self
            .values
            .iter()
            .filter(|(key, _)| points.iter().any(|p| &*p.key == **key))
            .map(|(key, value)| (*key, value.clone()))
            .collect();
        update.online = self.online;
    }

    /// The points the announced nodes allow, in a fixed order.
    #[must_use]
    pub fn points(&self) -> Vec<PointSpec> {
        let mut points = Vec::new();
        if self.has(BASIC) {
            points.push(point(
                "clean",
                "nettoyage",
                Kind::Binary,
                Semantic::Control,
                true,
            ));
            points.push(point(
                "pause",
                "pause",
                Kind::Binary,
                Semantic::Control,
                true,
            ));
            points.push(point(
                "dock",
                "retour",
                Kind::Binary,
                Semantic::Control,
                true,
            ));
        }
        if self.has(LOCATE) {
            points.push(point(
                "locate",
                "localiser",
                Kind::Binary,
                Semantic::Other,
                true,
            ));
        }
        if self.has(STATUS) {
            points.push(point("state", "etat", Kind::Text, Semantic::Other, false));
        }
        if self.has(BATTERY) {
            let mut battery = point(
                "battery",
                "batterie",
                numeric(Some(100.0)),
                Semantic::Battery,
                false,
            );
            battery.unit = Some(Unit::Percent);
            points.push(battery);
        }
        if self.has(FAN) && !self.presets.is_empty() {
            let values = self.presets.iter().map(|p| Arc::from(p.as_str())).collect();
            points.push(point(
                "fan_speed",
                "aspiration",
                Kind::Enum { values },
                Semantic::Config,
                true,
            ));
        }
        if self.has(STATS) {
            let mut time = point("clean_time", "duree", numeric(None), Semantic::Other, false);
            time.unit = Some(Unit::Second);
            points.push(time);
            let mut area = point(
                "clean_area",
                "surface",
                numeric(None),
                Semantic::Other,
                false,
            );
            area.unit = Some(Unit::Other(Arc::from("m²")));
            points.push(area);
        }
        if self.has(STATUS) {
            points.push(point(
                "fault",
                "probleme",
                Kind::Binary,
                Semantic::Alert,
                false,
            ));
            points.push(point(
                "detail",
                "detail",
                Kind::Text,
                Semantic::Other,
                false,
            ));
        }
        points
    }
}

fn numeric(max: Option<f64>) -> Kind {
    Kind::Numeric {
        min: Some(0.0),
        max,
        step: None,
    }
}

fn point(key: &str, label: &str, kind: Kind, semantic: Semantic, write: bool) -> PointSpec {
    PointSpec {
        key: key.into(),
        label: moli_i18n::tr(&format!("pilotes.valetudo.{label}")).into(),
        kind,
        access: Access { read: true, write },
        unit: None,
        semantic,
    }
}

/// An order: the topic under `{prefix}/{identifier}/` and its payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Order {
    pub topic: &'static str,
    pub payload: String,
}

const OPERATION: &str = "BasicControlCapability/operation/set";

fn operation(word: &str) -> Order {
    Order {
        topic: OPERATION,
        payload: word.to_owned(),
    }
}

/// The order for a point set to `value` (already validated by the hub).
/// `None`: not something this robot takes.
#[must_use]
pub fn order(robot: &Robot, key: &str, value: &Value) -> Option<Order> {
    let basic = robot.has(BASIC);
    match (key, value) {
        // Valetudo resumes a paused session on START.
        ("clean", Value::Bool(true)) | ("pause", Value::Bool(false)) if basic => {
            Some(operation("START"))
        }
        ("clean" | "dock", Value::Bool(false)) if basic => Some(operation("STOP")),
        ("pause", Value::Bool(true)) if basic => Some(operation("PAUSE")),
        ("dock", Value::Bool(true)) if basic => Some(operation("HOME")),
        // A beep cannot be taken back.
        ("locate", Value::Bool(true)) if robot.has(LOCATE) => Some(Order {
            topic: "LocateCapability/locate/set",
            payload: "PERFORM".to_owned(),
        }),
        ("fan_speed", Value::Text(preset))
            if robot.has(FAN) && robot.presets.iter().any(|p| p == preset.as_ref()) =>
        {
            Some(Order {
                topic: "FanSpeedControlCapability/preset/set",
                payload: preset.to_string(),
            })
        }
        _ => None,
    }
}
