//! Zigbee2MQTT groups (`bridge/groups`): one order the Zigbee network
//! carries once (groupcast) to every bulb of a group, instead of one order
//! per bulb. A light fixture (`[[fixture]]`, `moli-lights`) sends its orders
//! through its `group` when its members are exactly its bulbs (#396).
//!
//! Each usable group becomes a device `z2m:group-<id>`, so that its orders
//! take the hub's path like any other (guard, quiet hours, journal) and the
//! guard sees the rooms of its members ([`Device::members`]). Its points are
//! the light points every member has and can be written (on/off, level,
//! white, colour), encoded as its first member's are, their ranges narrowed
//! to what every member takes. Its state is the one
//! Zigbee2MQTT publishes for the group.
//!
//! The topic of a group is the name found in `bridge/groups`, never a text
//! of the configuration; a name Zigbee2MQTT would take for a path or a
//! wildcard (`/`, `+`, `#`) is not used, nor a group with a member Moli does
//! not know (the guard could not see where it is).

use std::collections::HashSet;

use moli_core::{Device, DeviceId, InstanceId, Kind, PointSpec};
use serde::Deserialize;

use crate::catalog::{Catalog, Entry};

/// The points a group carries, when every member can be given them.
const LOOKS: [&str; 4] = ["state", "brightness", "color_temp", "color"];

#[derive(Deserialize)]
struct RawGroup {
    id: u32,
    friendly_name: String,
    #[serde(default)]
    members: Vec<RawMember>,
}

#[derive(Deserialize)]
struct RawMember {
    ieee_address: String,
}

/// One group, ready to take orders.
#[derive(Clone, Debug)]
pub struct Group {
    /// Its topic, as `bridge/groups` names it.
    pub name: String,
    pub device: Device,
    /// The member whose encoding the group's orders follow.
    first: Entry,
}

impl Group {
    /// Encodes a validated write as the `{name}/set` payload.
    #[must_use]
    pub fn encode(&self, key: &str, value: &moli_core::Value) -> serde_json::Value {
        self.first.encode(key, value)
    }

    /// The group's own state message, as its points.
    #[must_use]
    pub fn decode(
        &self,
        payload: &serde_json::Map<String, serde_json::Value>,
    ) -> Vec<(std::sync::Arc<str>, moli_core::Value)> {
        self.first
            .decode(payload)
            .into_iter()
            .filter(|(key, _)| self.device.point(key).is_some())
            .collect()
    }
}

/// The point every member takes, as the first member's, its range narrowed
/// to what they all take (a white too warm or too cold for one of them is
/// not offered). `None`: their ranges do not meet.
fn common(specs: &[&PointSpec]) -> Option<PointSpec> {
    let mut point = (*specs.first()?).clone();
    if let Kind::Numeric { min, max, .. } = &mut point.kind {
        for spec in &specs[1..] {
            if let Kind::Numeric {
                min: other_min,
                max: other_max,
                ..
            } = &spec.kind
            {
                *min = match (*min, *other_min) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (a, b) => a.or(b),
                };
                *max = match (*max, *other_max) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                };
            }
        }
        if let (Some(min), Some(max)) = (*min, *max)
            && min > max
        {
            return None;
        }
    }
    Some(point)
}

/// A name Zigbee2MQTT routes as one plain topic level.
fn plain(name: &str) -> bool {
    !name.trim().is_empty()
        && name.len() <= 128
        && !name.contains(['/', '+', '#'])
        && !name.chars().any(char::is_control)
}

/// The usable groups of a `bridge/groups` payload, given the devices known.
pub fn from_bridge_groups(
    instance: &InstanceId,
    payload: &[u8],
    catalog: &Catalog,
) -> serde_json::Result<Vec<Group>> {
    let raw: Vec<RawGroup> = serde_json::from_slice(payload)?;
    let mut groups = Vec::new();
    for g in raw {
        if !plain(&g.friendly_name) {
            tracing::warn!(group = g.id, name = %g.friendly_name, "zigbee group ignored: its name is not a plain topic");
            continue;
        }
        let mut seen = HashSet::new();
        let mut members: Vec<&Entry> = Vec::new();
        let mut unknown = false;
        for m in &g.members {
            if !seen.insert(m.ieee_address.as_str()) {
                continue;
            }
            match catalog.entries().find(|e| e.ieee == m.ieee_address) {
                Some(entry) => members.push(entry),
                None => unknown = true,
            }
        }
        if unknown || members.is_empty() {
            tracing::warn!(group = g.id, name = %g.friendly_name, "zigbee group ignored: empty, or a member unknown to Moli");
            continue;
        }
        let first = members[0];
        let points: Vec<_> = LOOKS
            .iter()
            .filter_map(|key| {
                let specs: Option<Vec<&PointSpec>> = members
                    .iter()
                    .map(|m| m.device.point(key).filter(|p| p.access.write))
                    .collect();
                common(&specs?)
            })
            .collect();
        if points.is_empty() {
            tracing::debug!(group = g.id, "zigbee group without a common light point");
            continue;
        }
        let device = Device {
            id: DeviceId::new(instance, &format!("group-{}", g.id)),
            instance: instance.clone(),
            native_name: g.friendly_name.as_str().into(),
            manufacturer: None,
            model: Some("Zigbee2MQTT group".into()),
            description: None,
            native_room: None,
            members: members.iter().map(|m| m.device.id.clone()).collect(),
            points,
        };
        groups.push(Group {
            name: g.friendly_name,
            device,
            first: first.clone(),
        });
    }
    Ok(groups)
}

#[cfg(test)]
mod tests {
    use super::*;

    const INSTANCE: &str = "z2m";

    fn catalog() -> Catalog {
        let devices = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../integrations/z2m/fixtures/bridge_devices_lights.json"
        ))
        .unwrap();
        Catalog::from_bridge_devices(&InstanceId::from(INSTANCE), &devices).unwrap()
    }

    fn groups(payload: &str) -> Vec<Group> {
        from_bridge_groups(&InstanceId::from(INSTANCE), payload.as_bytes(), &catalog()).unwrap()
    }

    /// The fixture's lamps: the three spots of `bridge_devices_lights.json`.
    fn lamps() -> Vec<String> {
        catalog()
            .entries()
            .filter(|e| e.device.point("brightness").is_some_and(|p| p.access.write))
            .map(|e| e.ieee.clone())
            .collect()
    }

    fn group_of(id: u32, name: &str, members: &[String]) -> String {
        let members: Vec<_> = members
            .iter()
            .map(|m| format!(r#"{{"ieee_address":"{m}","endpoint":1}}"#))
            .collect();
        format!(
            r#"{{"id":{id},"friendly_name":"{name}","members":[{}],"scenes":[]}}"#,
            members.join(",")
        )
    }

    #[test]
    fn the_real_payload_gives_the_light_groups() {
        let lamps = lamps();
        assert!(!lamps.is_empty(), "the fixture has dimmable lamps");
        let text = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../integrations/z2m/fixtures/bridge_groups.json"
        ))
        .unwrap();
        let found = groups(&text);
        let spots = found
            .iter()
            .find(|g| g.name == "Spots cuisine")
            .expect("the kitchen spots group");
        assert_eq!(spots.device.id.as_str(), "z2m:group-1");
        assert_eq!(spots.device.members.len(), 3);
        assert_eq!(found.len(), 1, "only the kitchen spots are usable");
        assert!(spots.device.point("state").is_some());
        assert!(spots.device.point("brightness").is_some());
        // An empty group, one with a member Moli does not know and one whose
        // name is a path: nothing.
        assert!(
            found
                .iter()
                .all(|g| !["Vide", "Inconnu", "salle/spots"].contains(&g.name.as_str()))
        );
    }

    fn white(min: f64, max: f64) -> PointSpec {
        PointSpec {
            key: "color_temp".into(),
            label: "Color temp".into(),
            kind: Kind::Numeric {
                min: Some(min),
                max: Some(max),
                step: None,
            },
            access: moli_core::Access {
                read: true,
                write: true,
            },
            unit: None,
            semantic: moli_core::Semantic::ColorTemp,
        }
    }

    /// The group's whites are those every member takes, not the first's.
    #[test]
    fn the_whites_of_a_group_are_those_of_all_its_members() {
        let (a, b) = (white(153.0, 500.0), white(250.0, 454.0));
        let kind = common(&[&a, &b]).unwrap().kind;
        assert_eq!(
            kind,
            Kind::Numeric {
                min: Some(250.0),
                max: Some(454.0),
                step: None
            }
        );
        // Ranges that do not meet: no white for the group.
        assert!(common(&[&white(153.0, 200.0), &white(300.0, 500.0)]).is_none());
        assert_eq!(common(&[&a]).unwrap(), a);
    }

    #[test]
    fn a_name_that_is_not_a_plain_topic_is_refused() {
        let lamps = lamps();
        for name in ["salon/spots", "spots+", "#", " "] {
            let payload = format!("[{}]", group_of(3, name, &lamps));
            assert!(groups(&payload).is_empty(), "{name:?}");
        }
        let payload = format!("[{}]", group_of(3, "Spots salon", &lamps));
        assert_eq!(groups(&payload).len(), 1);
    }

    #[test]
    fn a_member_unknown_to_moli_drops_the_group() {
        let mut members = lamps();
        members.push("0x00124b0000ffffff".into());
        let payload = format!("[{}]", group_of(4, "Mixte", &members));
        assert!(groups(&payload).is_empty());
    }

    #[test]
    fn an_order_and_a_state_go_through_the_first_member() {
        let lamps = lamps();
        let payload = format!("[{}]", group_of(5, "Spots", &lamps));
        let group = groups(&payload).remove(0);
        let order = group.encode("state", &moli_core::Value::Bool(true));
        assert_eq!(order["state"], "ON");
        let state: serde_json::Map<_, _> =
            serde_json::from_str(r#"{"state":"OFF","linkquality":120}"#).unwrap();
        let points = group.decode(&state);
        assert!(
            points
                .iter()
                .any(|(k, v)| &**k == "state" && *v == moli_core::Value::Bool(false))
        );
        // A point the group does not carry is not set on it.
        assert!(points.iter().all(|(k, _)| group.device.point(k).is_some()));
    }
}
