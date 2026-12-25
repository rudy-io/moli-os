//! Matter attributes → Moli points, following the conventions of the other
//! light drivers: `brightness` in percent, `color` as « #rrggbb », `color_temp`
//! in mireds with the lamp's real range. One table for the plain attributes;
//! the colour (two attributes, x and y) is the one special case.

use std::collections::{HashMap, HashSet};

use moli_core::color::{srgb_to_xy, xy_to_srgb};
use moli_core::{Access, Device, DeviceId, InstanceId, Kind, PointSpec, Semantic, Unit, Value};
use moli_i18n::tr;
use serde_json::{Value as Json, json};

type Read = fn(&Json) -> Option<Value>;

#[derive(Debug)]
struct Row {
    cluster: u32,
    attribute: u32,
    key: &'static str,
    label: &'static str,
    /// `None`: a boolean point.
    range: Option<(f64, f64)>,
    unit: Option<Unit>,
    semantic: Semantic,
    read: Read,
}

fn boolean(v: &Json) -> Option<Value> {
    v.as_bool().map(Value::Bool)
}
fn int(v: &Json) -> Option<Value> {
    v.as_i64().map(Value::Int)
}
/// Level 0..=254 → percent, one decimal.
fn percent(v: &Json) -> Option<Value> {
    v.as_f64()
        .map(|x| Value::Float((x / 254.0 * 1000.0).round() / 10.0))
}
/// Hundredths (temperature in °C, humidity in %).
fn hundredths(v: &Json) -> Option<Value> {
    v.as_f64().map(|x| Value::Float(x / 100.0))
}
/// Measured value = 10000·log10(lux) + 1; 0 means "below the range".
fn lux(v: &Json) -> Option<Value> {
    let x = v.as_f64()?;
    Some(Value::Float(if x < 1.0 {
        0.0
    } else {
        ((10f64.powf((x - 1.0) / 10000.0)) * 10.0).round() / 10.0
    }))
}
/// Occupancy is a bitmap; bit 0 is "occupied".
fn occupied(v: &Json) -> Option<Value> {
    v.as_u64().map(|x| Value::Bool(x & 1 == 1))
}

#[allow(clippy::too_many_arguments)]
const fn row(
    cluster: u32,
    attribute: u32,
    key: &'static str,
    label: &'static str,
    range: Option<(f64, f64)>,
    unit: Option<Unit>,
    semantic: Semantic,
    read: Read,
) -> Row {
    Row {
        cluster,
        attribute,
        key,
        label,
        range,
        unit,
        semantic,
        read,
    }
}

static ROWS: [Row; 7] = [
    row(6, 0, "state", "etat", None, None, Semantic::OnOff, boolean),
    row(
        8,
        0,
        "brightness",
        "luminosite",
        Some((0.0, 100.0)),
        Some(Unit::Percent),
        Semantic::Brightness,
        percent,
    ),
    row(
        768,
        7,
        "color_temp",
        "temperature_couleur",
        None,
        None,
        Semantic::ColorTemp,
        int,
    ),
    row(
        1026,
        0,
        "temperature",
        "temperature",
        Some((-50.0, 100.0)),
        Some(Unit::Celsius),
        Semantic::Temperature,
        hundredths,
    ),
    row(
        1029,
        0,
        "humidity",
        "humidite",
        Some((0.0, 100.0)),
        Some(Unit::Percent),
        Semantic::Humidity,
        hundredths,
    ),
    row(
        1024,
        0,
        "illuminance",
        "eclairement",
        Some((0.0, 200_000.0)),
        Some(Unit::Lux),
        Semantic::Illuminance,
        lux,
    ),
    row(
        1030,
        0,
        "occupancy",
        "presence",
        None,
        None,
        Semantic::Occupancy,
        occupied,
    ),
];

/// Cluster 69 (BooleanState) means what the endpoint's device type says.
const BOOLEAN_STATE: u32 = 69;
static CONTACT: Row = row(
    BOOLEAN_STATE,
    0,
    "contact",
    "contact",
    None,
    None,
    Semantic::Contact,
    boolean,
);
static LEAK: Row = row(
    BOOLEAN_STATE,
    0,
    "leak",
    "fuite",
    None,
    None,
    Semantic::WaterLeak,
    boolean,
);

/// Descriptor (cluster 29) attribute 0: the endpoint's device types.
const DEVICE_TYPES: (u32, u32) = (29, 0);
const DEVICE_CONTACT_SENSOR: u64 = 0x0015;
const DEVICE_WATER_LEAK_DETECTOR: u64 = 0x0043;
/// BridgedDeviceBasicInformation: the endpoint is a device behind a bridge.
const BRIDGED_INFORMATION: u32 = 57;

/// What a node's endpoints are, read from its attributes: a boolean state is
/// a contact or a leak by the endpoint's device type (anything else is left
/// out, never guessed), and an endpoint behind a bridge is not the node's own.
#[derive(Clone, Debug, Default)]
pub struct Layout {
    bridged: HashSet<u32>,
    booleans: HashMap<u32, &'static Row>,
}

impl Layout {
    pub fn from_attributes(attributes: &serde_json::Map<String, Json>) -> Self {
        let mut layout = Self::default();
        for (path, raw) in attributes {
            let Some((endpoint, cluster, attribute)) = split(path) else {
                continue;
            };
            if cluster == BRIDGED_INFORMATION && endpoint != 0 {
                layout.bridged.insert(endpoint);
            }
            if (cluster, attribute) == DEVICE_TYPES {
                // `{"0": type, "1": revision}` (python-matter-server) or named.
                let types = raw.as_array().into_iter().flatten().filter_map(|t| {
                    t.get("0")
                        .or_else(|| t.get("deviceType"))
                        .and_then(Json::as_u64)
                });
                for device_type in types {
                    match device_type {
                        DEVICE_CONTACT_SENSOR => {
                            layout.booleans.insert(endpoint, &CONTACT);
                        }
                        DEVICE_WATER_LEAK_DETECTOR => {
                            layout.booleans.insert(endpoint, &LEAK);
                        }
                        _ => {}
                    }
                }
            }
        }
        layout
    }

    /// Whether the endpoint is a device behind a bridge, not the node's own.
    pub fn is_bridged(&self, endpoint: u32) -> bool {
        self.bridged.contains(&endpoint)
    }

    /// The row an attribute is modelled by, if any.
    fn row(&self, endpoint: u32, cluster: u32, attribute: u32) -> Option<&'static Row> {
        if self.bridged.contains(&endpoint) {
            return None;
        }
        if cluster == BOOLEAN_STATE {
            return self
                .booleans
                .get(&endpoint)
                .copied()
                .filter(|_| attribute == 0);
        }
        ROWS.iter()
            .find(|r| r.cluster == cluster && r.attribute == attribute)
    }
}

/// The Moli device of an endpoint: the node's number for endpoint 1, then
/// `<node>-<endpoint>` for the others.
pub fn device_key(node: u64, endpoint: u32) -> String {
    if endpoint == 1 {
        node.to_string()
    } else {
        format!("{node}-{endpoint}")
    }
}

/// The reverse: a device key → (node, endpoint).
pub fn parse_device_key(key: &str) -> Option<(u64, u32)> {
    match key.split_once('-') {
        Some((node, endpoint)) => Some((node.parse().ok()?, endpoint.parse().ok()?)),
        None => Some((key.parse().ok()?, 1)),
    }
}

fn label(name: &str) -> String {
    match name {
        "etat" => tr!("pilotes.matter_server.etat"),
        "luminosite" => tr!("pilotes.matter_server.luminosite"),
        "temperature_couleur" => tr!("pilotes.matter_server.temperature_couleur"),
        "couleur" => tr!("pilotes.matter_server.couleur"),
        "temperature" => tr!("pilotes.matter_server.temperature"),
        "humidite" => tr!("pilotes.matter_server.humidite"),
        "eclairement" => tr!("pilotes.matter_server.eclairement"),
        "presence" => tr!("pilotes.matter_server.presence"),
        "fuite" => tr!("pilotes.matter_server.fuite"),
        _ => tr!("pilotes.matter_server.contact"),
    }
}

/// The endpoint of an attribute path (`"2/6/0"` → 2).
pub fn endpoint_of(path: &str) -> Option<u32> {
    split(path).map(|(endpoint, ..)| endpoint)
}

/// `"1/768/7"` → (1, 768, 7).
fn split(path: &str) -> Option<(u32, u32, u32)> {
    let mut it = path.split('/').map(str::parse::<u32>);
    Some((it.next()?.ok()?, it.next()?.ok()?, it.next()?.ok()?))
}

/// A value, or `Value::Null` for a null (an attribute the device has unset or
/// cannot measure: the old reading must not stay), as `moli-matter` does.
fn read(row: &Row, raw: &Json) -> Option<Value> {
    if raw.is_null() {
        return Some(Value::Null);
    }
    (row.read)(raw)
}

/// One attribute update → (endpoint, point key, value). `None` for what Moli
/// does not model. The colour is not here: see [`Color`].
pub fn decode(layout: &Layout, path: &str, raw: &Json) -> Option<(u32, String, Value)> {
    let (endpoint, cluster, attribute) = split(path)?;
    let row = layout.row(endpoint, cluster, attribute)?;
    if row.key == "color_temp" {
        return None; // published with the colour, see `Color`
    }
    Some((endpoint, row.key.to_owned(), read(row, raw)?))
}

/// The colour of a light as Matter keeps it: a mode (0 hue/saturation, 1 xy,
/// 2 colour temperature) and the values of each mode. A mode change leaves
/// the other mode's values stale (a lamp back to white keeps its last red x/y),
/// so Moli publishes **one** reading, as Hue does: in white, `color_temp` plus
/// the `color` of that white; in colour, the `color` and no `color_temp`.
/// One per endpoint, as a Moli device is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Color {
    endpoint: u32,
    present: bool,
    mode: Option<u64>,
    mireds: Option<f64>,
    xy: [Option<f64>; 2],
}

impl Color {
    pub fn from_attributes(attributes: &serde_json::Map<String, Json>, endpoint: u32) -> Self {
        let get = |attribute: u32| attributes.get(&format!("{endpoint}/768/{attribute}"));
        Self {
            endpoint,
            present: attributes
                .keys()
                .any(|k| k.starts_with(&format!("{endpoint}/768/"))),
            mode: get(8).and_then(Json::as_u64),
            mireds: get(7).and_then(Json::as_f64),
            xy: [get(3).and_then(Json::as_f64), get(4).and_then(Json::as_f64)],
        }
    }

    /// Applies an attribute update; `false` when it is not a colour attribute
    /// of this endpoint.
    pub fn update(&mut self, path: &str, raw: &Json) -> bool {
        match split(path) {
            Some((e, 768, 3)) if e == self.endpoint => self.xy[0] = raw.as_f64(),
            Some((e, 768, 4)) if e == self.endpoint => self.xy[1] = raw.as_f64(),
            Some((e, 768, 7)) if e == self.endpoint => self.mireds = raw.as_f64(),
            Some((e, 768, 8)) if e == self.endpoint => self.mode = raw.as_u64(),
            _ => return false,
        }
        self.present = true;
        true
    }

    /// The points to publish: `color` and `color_temp` (null in colour mode).
    pub fn states(&self) -> Vec<(&'static str, Value)> {
        if !self.present {
            return Vec::new();
        }
        let mireds = self.mireds.filter(|m| *m > 0.0);
        let white = self.mode == Some(2) || (self.mode.is_none() && mireds.is_some());
        match (white, mireds) {
            (true, Some(m)) => vec![
                ("color", Value::Text(white_hex(m).into())),
                #[allow(clippy::cast_possible_truncation)]
                ("color_temp", Value::Int(m.round() as i64)),
            ],
            (true, None) => Vec::new(),
            (false, _) => {
                let mut states = Vec::new();
                if let Some(hex) = xy_hex(self.xy) {
                    states.push(("color", Value::Text(hex.into())));
                }
                states.push(("color_temp", Value::Null));
                states
            }
        }
    }
}

/// The two raw chromaticity values (0..=65279) → « #rrggbb ».
fn xy_hex(xy: [Option<f64>; 2]) -> Option<String> {
    xy_to_srgb(xy[0]? / 65536.0, xy[1]? / 65536.0)
}

/// « #rrggbb » of a white of `mireds` (blackbody approximation, Tanner Helland).
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn white_hex(mireds: f64) -> String {
    let t = (1e6 / mireds).clamp(1000.0, 40000.0) / 100.0;
    let red = if t <= 66.0 {
        255.0
    } else {
        329.698_727_446 * (t - 60.0).powf(-0.133_204_759_2)
    };
    let green = if t <= 66.0 {
        99.470_802_586_1 * t.ln() - 161.119_568_166_1
    } else {
        288.122_169_528_3 * (t - 60.0).powf(-0.075_514_849_2)
    };
    let blue = if t >= 66.0 {
        255.0
    } else if t <= 19.0 {
        0.0
    } else {
        138.517_731_223_1 * (t - 10.0).ln() - 305.044_792_730_7
    };
    let byte = |c: f64| c.clamp(0.0, 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(red), byte(green), byte(blue))
}

/// A device, the values it holds, whether it answers.
pub type Decoded = (Device, Vec<(String, Value)>, bool);

fn text(node: &Json, path: &str) -> Option<String> {
    node["attributes"][path]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// Whether a point of this meaning can be commanded.
const fn commandable(semantic: Semantic) -> bool {
    matches!(
        semantic,
        Semantic::OnOff | Semantic::Brightness | Semantic::ColorTemp | Semantic::Color
    )
}

/// What one node is made of, to build a device per endpoint.
struct Node<'a> {
    instance: &'a InstanceId,
    json: &'a Json,
    id: u64,
    attributes: &'a serde_json::Map<String, Json>,
    layout: Layout,
    writable: bool,
    color_temp: [u32; 2],
}

type Path<'a> = ((u32, u32, u32), &'a Json);

impl Node<'_> {
    fn endpoint(&self, endpoint: u32, paths: &[Path]) -> Option<Decoded> {
        if self.layout.is_bridged(endpoint) {
            return None;
        }
        let mut points = Vec::new();
        let mut states = Vec::new();
        for ((_, cluster, attribute), raw) in paths {
            let Some(row) = self.layout.row(endpoint, *cluster, *attribute) else {
                continue;
            };
            let range = if row.key == "color_temp" {
                Some((f64::from(self.color_temp[0]), f64::from(self.color_temp[1])))
            } else {
                row.range
            };
            points.push(PointSpec {
                key: row.key.into(),
                label: label(row.label).into(),
                kind: range.map_or(Kind::Binary, |(min, max)| Kind::Numeric {
                    min: Some(min),
                    max: Some(max),
                    step: None,
                }),
                access: Access {
                    read: true,
                    write: self.writable && commandable(row.semantic),
                },
                unit: row.unit.clone(),
                semantic: row.semantic,
            });
            if row.key == "color_temp" {
                continue; // published with the colour, see `Color`
            }
            if let Some(value) = read(row, raw) {
                states.push((row.key.to_owned(), value));
            }
        }
        {
            let color = Color::from_attributes(self.attributes, endpoint);
            states.extend(color.states().into_iter().map(|(k, v)| (k.to_owned(), v)));
            let has = |a: u32| self.attributes.contains_key(&format!("{endpoint}/768/{a}"));
            if has(3) && has(4) {
                points.push(PointSpec {
                    key: "color".into(),
                    label: label("couleur").into(),
                    kind: Kind::Text,
                    access: Access {
                        read: true,
                        write: self.writable,
                    },
                    unit: None,
                    semantic: Semantic::Color,
                });
            }
        }
        if points.is_empty() {
            return None;
        }
        let product = text(self.json, "0/40/3");
        let name = text(self.json, "0/40/5")
            .unwrap_or_else(|| format!("{} {}", product.as_deref().unwrap_or("Matter"), self.id));
        let name = if endpoint == 1 {
            name
        } else {
            format!("{name} {endpoint}")
        };
        let device = Device {
            id: DeviceId::new(self.instance, &device_key(self.id, endpoint)),
            instance: self.instance.clone(),
            native_name: name.as_str().into(),
            manufacturer: text(self.json, "0/40/1").map(Into::into),
            model: product.map(Into::into),
            description: None,
            native_room: None,
            members: Vec::new(),
            points,
        };
        Some((
            device,
            states,
            self.json["available"].as_bool().unwrap_or(false),
        ))
    }
}

/// A node → one device per endpoint that has something Moli models, each with
/// the values it holds and whether it answers. `color_temp` is the lamp's real
/// range in mireds. Empty when none of its attributes is modelled.
pub fn node(
    instance: &InstanceId,
    node: &Json,
    writable: bool,
    color_temp: [u32; 2],
) -> Vec<Decoded> {
    let (Some(id), Some(attributes)) = (node["node_id"].as_u64(), node["attributes"].as_object())
    else {
        return Vec::new();
    };
    let mut paths: Vec<Path> = attributes
        .iter()
        .filter_map(|(path, raw)| Some((split(path)?, raw)))
        .collect();
    paths.sort_by_key(|(p, _)| *p);
    let this = Node {
        instance,
        json: node,
        id,
        attributes,
        layout: Layout::from_attributes(attributes),
        writable,
        color_temp,
    };
    let mut endpoints: Vec<u32> = paths.iter().map(|((e, ..), _)| *e).collect();
    endpoints.dedup();
    endpoints
        .into_iter()
        .filter_map(|endpoint| {
            let of: Vec<Path> = paths
                .iter()
                .filter(|((e, ..), _)| *e == endpoint)
                .copied()
                .collect();
            this.endpoint(endpoint, &of)
        })
        .collect()
}

/// One `device_command`: where, what, with which payload.
#[derive(Debug, PartialEq)]
pub struct Order {
    pub endpoint: u32,
    pub cluster: u32,
    pub name: &'static str,
    pub payload: Json,
}

/// A write on a point → the Matter command that does it. Brightness arrives
/// in percent (what the Moli surfaces send), like the official Govee API
/// (1-100): level = percent × 254 / 100, never below 1 for a lit lamp. Every
/// cast follows a clamp to the target's range.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn encode(
    endpoint: u32,
    key: &str,
    value: &Value,
    color_temp: [u32; 2],
) -> Result<Order, String> {
    let number = || match value {
        #[allow(clippy::cast_precision_loss)]
        Value::Int(i) => Ok(*i as f64),
        Value::Float(f) => Ok(*f),
        _ => Err(format!("{key}: a number is expected")),
    };
    let timing = |mut p: Json| {
        p["transitionTime"] = 0.into();
        p["optionsMask"] = 0.into();
        p["optionsOverride"] = 0.into();
        p
    };
    let (cluster, name, payload) = match key {
        "state" => match value {
            Value::Bool(true) => (6, "On", json!({})),
            Value::Bool(false) => (6, "Off", json!({})),
            _ => return Err("state: a boolean is expected".into()),
        },
        "brightness" => {
            let pct = number()?.clamp(0.0, 100.0);
            let level = (pct * 2.54).round() as u32;
            let level = if pct > 0.0 { level.max(1) } else { 0 };
            (8, "MoveToLevelWithOnOff", timing(json!({ "level": level })))
        }
        "color_temp" => {
            let mireds = number()?
                .round()
                .clamp(f64::from(color_temp[0]), f64::from(color_temp[1]))
                as u32;
            (
                768,
                "MoveToColorTemperature",
                timing(json!({ "colorTemperatureMireds": mireds })),
            )
        }
        "color" => {
            let Value::Text(hex) = value else {
                return Err("color: #rrggbb is expected".into());
            };
            let (x, y) = srgb_to_xy(hex).ok_or("color: #rrggbb is expected")?;
            let raw = |c: f64| (c * 65536.0).round().min(65279.0) as u32;
            (
                768,
                "MoveToColor",
                timing(json!({ "colorX": raw(x), "colorY": raw(y) })),
            )
        }
        _ => return Err(format!("{key}: not commandable")),
    };
    Ok(Order {
        endpoint,
        cluster,
        name,
        payload,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CT: [u32; 2] = [154, 370];

    fn nodes() -> Vec<Json> {
        serde_json::from_slice(include_bytes!(
            "../../../integrations/matter-server/fixtures/nodes.json"
        ))
        .unwrap()
    }

    fn instance() -> InstanceId {
        InstanceId::from("matter")
    }

    /// The device of endpoint 1, the only one of a plain light.
    fn light(n: &Json, writable: bool) -> Option<Decoded> {
        node(&instance(), n, writable, CT).into_iter().next()
    }

    #[test]
    fn real_nodes_are_mapped() {
        let nodes = nodes();
        assert_eq!(nodes.len(), 9);
        for n in &nodes {
            let (device, states, _) = light(n, false).expect("a light");
            let keys: Vec<_> = device.points.iter().map(|p| &*p.key).collect();
            for k in ["state", "brightness", "color_temp", "color"] {
                assert!(keys.contains(&k), "{k} in {keys:?}");
            }
            assert!(device.points.iter().all(|p| !p.access.write), "read-only");
            assert!(states.iter().any(|(k, _)| k == "state"));
        }
    }

    #[test]
    fn a_light_has_its_values() {
        let nodes = nodes();
        let (device, states, available) = light(&nodes[1], true).unwrap();
        assert_eq!(&*device.id.to_string(), "matter:4");
        assert_eq!(device.model.as_deref(), Some("H60C1"));
        assert_eq!(&*device.native_name, "H60C1 4");
        assert!(available);
        let get = |k: &str| {
            states
                .iter()
                .find(|(key, _)| key == k)
                .map(|(_, v)| v.clone())
        };
        assert_eq!(get("state"), Some(Value::Bool(true)));
        assert_eq!(get("brightness"), Some(Value::Float(40.2)), "102/254");
        assert_eq!(get("color_temp"), Some(Value::Int(370)));
        assert!(matches!(get("color"), Some(Value::Text(t)) if t.starts_with('#')));
        let brightness = device.point("brightness").unwrap();
        assert_eq!(brightness.unit, Some(Unit::Percent));
    }

    #[test]
    fn an_unreachable_node_is_flagged() {
        let nodes = nodes();
        let (_, _, available) = light(&nodes[3], true).unwrap();
        assert!(!available);
    }

    #[test]
    fn only_writable_nodes_have_commandable_lights() {
        let nodes = nodes();
        let on = |w| light(&nodes[1], w).unwrap().0;
        assert!(on(true).points.iter().all(|p| p.access.write));
        assert!(on(false).points.iter().all(|p| !p.access.write));
        let range = on(true).point("color_temp").unwrap().kind.clone();
        assert_eq!(
            range,
            Kind::Numeric {
                min: Some(154.0),
                max: Some(370.0),
                step: None
            }
        );
    }

    #[test]
    fn updates_are_decoded() {
        let some = |k: &str, v| Some((1, k.to_owned(), v));
        assert_eq!(
            decode(&Layout::default(), "1/6/0", &json!(false)),
            some("state", Value::Bool(false))
        );
        assert_eq!(
            decode(&Layout::default(), "1/8/0", &json!(254)),
            some("brightness", Value::Float(100.0))
        );
        assert_eq!(
            decode(&Layout::default(), "2/1026/0", &json!(2150)),
            Some((2, "temperature".to_owned(), Value::Float(21.5)))
        );
        assert_eq!(
            decode(&Layout::default(), "1/1030/0", &json!(1)),
            some("occupancy", Value::Bool(true))
        );
        assert_eq!(
            decode(&Layout::default(), "1/768/7", &Json::Null),
            None,
            "colour has its own path"
        );
        assert_eq!(
            decode(&Layout::default(), "1/768/3", &json!(1)),
            None,
            "colour has its own path"
        );
        assert_eq!(decode(&Layout::default(), "0/40/3", &json!("x")), None);
        assert_eq!(decode(&Layout::default(), "bad", &json!(1)), None);
    }

    #[test]
    fn writes_become_matter_commands() {
        let order = |k, v: Value| encode(1, k, &v, CT).unwrap();
        assert_eq!(order("state", Value::Bool(true)).name, "On");
        assert_eq!(order("state", Value::Bool(false)).name, "Off");
        assert_eq!(
            order("brightness", Value::Float(100.0)).payload["level"],
            254
        );
        assert_eq!(order("brightness", Value::Int(50)).payload["level"], 127);
        assert_eq!(
            order("brightness", Value::Float(0.1)).payload["level"],
            1,
            "lit stays lit"
        );
        assert_eq!(order("brightness", Value::Int(0)).payload["level"], 0);
        assert_eq!(
            order("color_temp", Value::Int(500)).payload["colorTemperatureMireds"],
            370
        );
        assert_eq!(
            order("color_temp", Value::Int(100)).payload["colorTemperatureMireds"],
            154
        );
        assert_eq!(
            encode(2, "state", &Value::Bool(true), CT).unwrap().endpoint,
            2
        );
        let red = order("color", Value::Text("#ff0000".into()));
        assert_eq!((red.cluster, red.name), (768, "MoveToColor"));
        assert!(red.payload["colorX"].as_u64().unwrap() > 40_000);
        // Standard sRGB red (x 0.64, y 0.33), not Hue's wide-gamut red (0.70): a lamp that is not a Hue
        // reads these as standard coordinates, and a red outside its gamut came out green on a Govee ribbon.
        assert_eq!(red.payload["colorX"], 41_943);
        assert_eq!(red.payload["colorY"], 21_627);
        assert!(encode(1, "color", &Value::Text("red".into()), CT).is_err());
        assert!(encode(1, "linkquality", &Value::Int(1), CT).is_err());
    }

    fn color(path_values: &[(&str, Json)]) -> Color {
        let mut c = Color {
            endpoint: 1,
            ..Color::default()
        };
        for (path, v) in path_values {
            assert!(c.update(path, v));
        }
        c
    }

    fn get(states: &[(&'static str, Value)], key: &str) -> Option<Value> {
        states
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.clone())
    }

    #[test]
    fn a_white_lamp_shows_its_white_not_its_last_colour() {
        // Last colour was red (x, y stay), then back to white: mode 2, 370 mireds.
        let c = color(&[
            ("1/768/3", json!(45000)),
            ("1/768/4", json!(20000)),
            ("1/768/7", json!(370)),
            ("1/768/8", json!(2)),
        ]);
        let states = c.states();
        assert_eq!(get(&states, "color_temp"), Some(Value::Int(370)));
        let Some(Value::Text(hex)) = get(&states, "color") else {
            panic!("a colour")
        };
        assert_eq!(&*hex, "#ffa758", "2700 K is a warm orange-white, not red");
    }

    #[test]
    fn a_coloured_lamp_has_no_temperature() {
        let c = color(&[
            ("1/768/3", json!(45000)),
            ("1/768/4", json!(20000)),
            ("1/768/7", json!(370)),
            ("1/768/8", json!(1)),
        ]);
        let states = c.states();
        assert_eq!(get(&states, "color_temp"), Some(Value::Null));
        assert!(matches!(get(&states, "color"), Some(Value::Text(t)) if t.starts_with('#')));
    }

    #[test]
    fn colour_waits_for_its_values_and_ignores_other_attributes() {
        let mut c = Color {
            endpoint: 1,
            ..Color::default()
        };
        assert!(c.states().is_empty(), "a lamp without colour cluster");
        assert!(!c.update("1/6/0", &json!(true)));
        assert!(!c.update("2/768/7", &json!(300)), "another endpoint's");
        assert!(c.update("1/768/3", &json!(1)));
        assert_eq!(get(&c.states(), "color"), None, "y is missing");
    }

    #[test]
    fn whites_run_from_orange_to_blue() {
        assert_eq!(white_hex(500.0), "#ff890e", "2000 K");
        assert!(white_hex(154.0).starts_with("#ff"), "6500 K is near white");
        assert!(white_hex(111.0).ends_with("ff"), "9000 K is blue-white");
    }

    #[test]
    fn lux_follows_the_matter_formula() {
        assert_eq!(lux(&json!(1)), Some(Value::Float(1.0)));
        assert_eq!(lux(&json!(30_001)), Some(Value::Float(1000.0)));
        assert_eq!(lux(&json!(0)), Some(Value::Float(0.0)));
    }

    fn sensor(device_type: u64, endpoint: u32, extra: &[(&str, Json)]) -> Json {
        let mut attributes = serde_json::Map::new();
        attributes.insert(
            format!("{endpoint}/29/0"),
            json!([{"0": device_type, "1": 1}]),
        );
        attributes.insert(format!("{endpoint}/69/0"), json!(true));
        for (path, value) in extra {
            attributes.insert((*path).to_owned(), value.clone());
        }
        json!({"node_id": 7, "available": true, "attributes": attributes})
    }

    type Seen = (Vec<String>, Vec<(String, Value)>, Vec<Semantic>);

    fn keys_of(node: &Json) -> Option<Seen> {
        let (device, states, _) = light(node, false)?;
        let keys = device.points.iter().map(|p| p.key.to_string()).collect();
        let semantics = device.points.iter().map(|p| p.semantic).collect();
        Some((keys, states, semantics))
    }

    #[test]
    fn a_boolean_state_is_a_contact_or_a_leak_by_device_type() {
        let (keys, states, semantics) = keys_of(&sensor(0x0015, 1, &[])).unwrap();
        assert_eq!(keys, ["contact"]);
        assert_eq!(semantics, [Semantic::Contact]);
        assert_eq!(states, [("contact".to_owned(), Value::Bool(true))]);
        let (keys, states, semantics) = keys_of(&sensor(0x0043, 1, &[])).unwrap();
        assert_eq!(keys, ["leak"]);
        assert_eq!(semantics, [Semantic::WaterLeak]);
        assert_eq!(states, [("leak".to_owned(), Value::Bool(true))]);
    }

    #[test]
    fn a_boolean_state_of_another_device_type_is_left_out() {
        // 0x0302: a temperature sensor, say; no descriptor at all is the same.
        assert!(keys_of(&sensor(0x0302, 1, &[])).is_none());
        let mut node = sensor(0x0015, 1, &[]);
        node["attributes"].as_object_mut().unwrap().remove("1/29/0");
        assert!(keys_of(&node).is_none());
    }

    #[test]
    fn a_leak_update_is_decoded_by_the_layout() {
        let node = sensor(0x0043, 2, &[]);
        let layout = Layout::from_attributes(node["attributes"].as_object().unwrap());
        assert_eq!(
            decode(&layout, "2/69/0", &json!(false)),
            Some((2, "leak".to_owned(), Value::Bool(false)))
        );
        assert_eq!(decode(&Layout::default(), "2/69/0", &json!(false)), None);
    }

    #[test]
    fn bridged_endpoints_are_not_the_nodes_own() {
        // A bridge: its own sensor on endpoint 1, a device behind it on 3.
        let node = sensor(
            0x0015,
            1,
            &[
                ("3/57/3", json!("Behind")),
                ("3/6/0", json!(true)),
                ("3/1026/0", json!(2150)),
            ],
        );
        let (keys, ..) = keys_of(&node).unwrap();
        assert_eq!(keys, ["contact"], "nothing from endpoint 3");
        let layout = Layout::from_attributes(node["attributes"].as_object().unwrap());
        assert_eq!(decode(&layout, "3/6/0", &json!(false)), None);
        assert!(decode(&layout, "1/69/0", &json!(false)).is_some());
    }

    #[test]
    fn each_endpoint_is_its_own_device() {
        // A multi-sensor: temperature on endpoint 1, humidity and a leak on 2 and 3.
        let mut node = sensor(
            0x0043,
            3,
            &[("1/1026/0", json!(2150)), ("2/1029/0", json!(5000))],
        );
        node["attributes"]["0/40/5"] = json!("Sensor");
        let devices = super::node(&instance(), &node, true, CT);
        let ids: Vec<_> = devices.iter().map(|(d, ..)| d.id.to_string()).collect();
        assert_eq!(ids, ["matter:7", "matter:7-2", "matter:7-3"]);
        let keys = |i: usize| -> Vec<String> {
            devices[i]
                .0
                .points
                .iter()
                .map(|p| p.key.to_string())
                .collect()
        };
        assert_eq!(keys(0), ["temperature"]);
        assert_eq!(keys(1), ["humidity"], "no e2_ prefix");
        assert_eq!(keys(2), ["leak"]);
        assert_eq!(&*devices[1].0.native_name, "Sensor 2");
        assert_eq!(devices[1].1, [("humidity".to_owned(), Value::Float(50.0))]);
    }

    #[test]
    fn a_device_key_is_the_node_and_the_endpoint() {
        assert_eq!(device_key(7, 1), "7");
        assert_eq!(device_key(7, 3), "7-3");
        assert_eq!(parse_device_key("7"), Some((7, 1)));
        assert_eq!(parse_device_key("7-3"), Some((7, 3)));
        assert_eq!(parse_device_key("x"), None);
        assert_eq!(parse_device_key("7-x"), None);
    }

    #[test]
    fn a_bridged_light_is_not_the_nodes_colour() {
        // Endpoint 1 is a device behind a bridge, with a colour cluster.
        let node = json!({"node_id": 9, "available": true, "attributes": {
            "1/57/3": "Behind", "1/6/0": true,
            "1/768/3": 20000, "1/768/4": 20000, "1/768/7": 300, "1/768/8": 1}});
        assert!(super::node(&instance(), &node, true, CT).is_empty());
    }

    #[test]
    fn a_light_on_endpoint_2_has_its_colour_at_load() {
        let node = json!({"node_id": 9, "available": true, "attributes": {
            "2/6/0": true, "2/768/3": 20000, "2/768/4": 20000,
            "2/768/7": 300, "2/768/8": 2}});
        let devices = super::node(&instance(), &node, true, CT);
        assert_eq!(devices.len(), 1);
        let (device, states, _) = &devices[0];
        assert_eq!(&*device.id.to_string(), "matter:9-2");
        assert!(device.point("color").is_some() && device.point("color_temp").is_some());
        assert_eq!(get_owned(states, "color_temp"), Some(Value::Int(300)));
        assert!(matches!(get_owned(states, "color"), Some(Value::Text(_))));
        let mut color = Color::from_attributes(node["attributes"].as_object().unwrap(), 2);
        assert!(color.update("2/768/7", &json!(200)));
        assert_eq!(get(&color.states(), "color_temp"), Some(Value::Int(200)));
    }

    fn get_owned(states: &[(String, Value)], key: &str) -> Option<Value> {
        states
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    }

    #[test]
    fn a_null_empties_the_point() {
        assert_eq!(
            decode(&Layout::default(), "1/1026/0", &Json::Null),
            Some((1, "temperature".to_owned(), Value::Null))
        );
        assert_eq!(
            decode(&Layout::default(), "1/1030/0", &Json::Null),
            Some((1, "occupancy".to_owned(), Value::Null))
        );
        // Not null but not a number: still nothing to publish.
        assert_eq!(decode(&Layout::default(), "1/1026/0", &json!("x")), None);
        let node = json!({"node_id": 3, "available": true, "attributes": {"1/1026/0": null}});
        let devices = super::node(&instance(), &node, false, CT);
        assert_eq!(
            devices[0].1,
            [("temperature".to_owned(), Value::Null)],
            "at load too"
        );
    }
}
