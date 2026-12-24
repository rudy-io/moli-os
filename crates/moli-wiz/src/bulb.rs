//! One device: what it can do, its points, and the orders it takes.

use std::net::SocketAddrV4;
use std::time::Duration;

use moli_core::{Access, Device, DeviceId, Kind, PointSpec, Semantic, Unit, Value};
use moli_runtime::DriverCtx;
use serde_json::json;
use tokio::time::Instant;

use crate::link::{self, Answer, Link, Patience};
use crate::proto::{self, Class, Mac, Order, Pilot, Rgb};

/// Lamps fade for half a second by default; what they say meanwhile is not
/// read.
const SETTLE: Duration = Duration::from_millis(700);
/// How often the Wi-Fi signal is published: it moves at every reading.
const SIGNAL_EVERY: Duration = Duration::from_secs(300);

/// What a device can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    pub dimming: bool,
    /// The whites it takes, in kelvins.
    pub kelvin: Option<(u16, u16)>,
    pub color: bool,
}

impl Caps {
    /// By its class. A device of an unknown class keeps what its reading
    /// shows for sure: on and off, and a level if it has one.
    fn new(class: Class, kelvin: Option<(u16, u16)>, reading: &Pilot) -> Self {
        let whites = Some(kelvin.unwrap_or(proto::KELVIN));
        match class {
            Class::Colour => Self {
                dimming: true,
                kelvin: whites,
                color: true,
            },
            Class::Tunable => Self {
                dimming: true,
                kelvin: whites,
                color: false,
            },
            Class::Dimmable => Self {
                dimming: true,
                kelvin: None,
                color: false,
            },
            Class::Plug => Self {
                dimming: false,
                kelvin: None,
                color: false,
            },
            Class::Unknown => Self {
                dimming: reading.dimming.is_some(),
                kelvin: None,
                color: false,
            },
        }
    }

    /// The order a command asks, if this device takes it.
    pub fn order(self, key: &str, value: &Value) -> Result<Order, String> {
        let refuse = || moli_i18n::tr!("pilotes.wiz.ne_se_regle_pas", point = key);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let within = |min: u16, max: u16| {
            value
                .as_f64()
                .filter(|n| n.is_finite())
                .map(|n| n.round().clamp(f64::from(min), f64::from(max)) as u16)
                .ok_or_else(refuse)
        };
        match key {
            "on" => match *value {
                Value::Bool(on) => Ok(Order::Power(on)),
                _ => Err(refuse()),
            },
            // Lamps go no lower than their lowest level.
            "brightness" if self.dimming => {
                let percent = within(u16::from(proto::MIN_DIMMING), 100)?;
                Ok(Order::Brightness(u8::try_from(percent).unwrap_or(100)))
            }
            "color_temp" => {
                let (min, max) = self.kelvin.ok_or_else(refuse)?;
                Ok(Order::White(within(min, max)?))
            }
            "color" if self.color => {
                let text = match value {
                    Value::Text(text) => Some(&**text),
                    _ => None,
                };
                text.and_then(Rgb::parse)
                    .map(Order::Color)
                    .ok_or_else(|| moli_i18n::tr!("pilotes.wiz.couleur_invalide"))
            }
            _ => Err(refuse()),
        }
    }
}

/// The values an order leaves, once the device took it.
pub fn after(order: Order) -> Vec<(&'static str, Value)> {
    match order {
        Order::Power(on) => vec![("on", Value::Bool(on))],
        Order::Brightness(percent) => vec![
            ("on", Value::Bool(true)),
            ("brightness", Value::Int(i64::from(percent))),
        ],
        Order::White(kelvin) => vec![
            ("on", Value::Bool(true)),
            ("color_temp", Value::Int(i64::from(kelvin))),
        ],
        Order::Color(color) => vec![
            ("on", Value::Bool(true)),
            ("color", Value::from(color.hex().as_str())),
            ("color_temp", Value::Null),
        ],
    }
}

/// Why an order was not carried out.
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// The device or the driver said no: sending it again later would only
    /// surprise people.
    Refused(String),
    /// No answer: the hub may send it again.
    Silent(String),
}

/// What is kept between the last answer to an order and the end of the
/// hub's wait, for the answer to arrive in time.
const MARGIN: Duration = Duration::from_millis(200);

/// A device this run talks to.
pub struct Bulb {
    pub mac: Mac,
    pub id: DeviceId,
    pub at: SocketAddrV4,
    /// Its module, if it said it.
    pub module: Option<String>,
    /// The whites it said it has.
    range: Option<(u16, u16)>,
    /// It was asked its whites and answered, with or without them.
    range_known: bool,
    /// Ask for the whites the older way first: the newer one met silence.
    older_first: bool,
    pub caps: Caps,
    pub misses: u32,
    pub online: bool,
    pub polls: u32,
    /// No reading before this: a fade is under way.
    pub settle_until: Instant,
    /// When its signal is published next.
    signal_at: Instant,
}

impl Bulb {
    pub fn new(ctx: &DriverCtx, mac: Mac, at: SocketAddrV4, reading: &Pilot) -> Self {
        Self {
            mac,
            id: ctx.device_id(&mac.hex()),
            at,
            module: None,
            range: None,
            range_known: false,
            older_first: false,
            caps: Caps::new(Class::Unknown, None, reading),
            misses: 0,
            online: true,
            polls: 0,
            settle_until: Instant::now(),
            signal_at: Instant::now(),
        }
    }

    fn class(&self) -> Class {
        self.module.as_deref().map_or(Class::Unknown, Class::of)
    }

    fn has_whites(&self) -> bool {
        matches!(self.class(), Class::Colour | Class::Tunable)
    }

    /// Something is still to ask: its module, its whites.
    pub fn incomplete(&self) -> bool {
        self.module.is_none() || (self.has_whites() && !self.range_known)
    }

    /// Asks what is still missing, within `patience` in all. Whether what
    /// it can do changed.
    pub async fn complete(&mut self, link: &mut Link, reading: &Pilot, patience: Patience) -> bool {
        let before = (self.module.clone(), self.caps);
        if self.module.is_none() {
            self.module = self
                .ask(link, proto::GET_SYSTEM, patience)
                .await
                .result()
                .as_ref()
                .and_then(proto::module);
        }
        if self.has_whites() && !self.range_known {
            // Older firmwares do not know the first message, or answer it
            // without the range.
            let mut methods = [proto::GET_MODEL, proto::GET_USER];
            if self.older_first {
                methods.reverse();
            }
            for method in methods {
                match self.ask(link, method, patience).await {
                    Answer::Got(result) => {
                        self.range_known = true;
                        self.range = proto::kelvin_range(&result);
                    }
                    Answer::Refused(_) => self.range_known = true,
                    // Asked again at the next search, the other one first:
                    // a firmware may ignore what it does not know.
                    Answer::Silent => {
                        self.range_known = false;
                        self.older_first = method == proto::GET_MODEL;
                        break;
                    }
                }
                if self.range.is_some() {
                    break;
                }
            }
        }
        self.caps = Caps::new(self.class(), self.range, reading);
        before != (self.module.clone(), self.caps)
    }

    /// One question to this device.
    pub async fn ask(&self, link: &mut Link, method: &str, patience: Patience) -> Answer {
        link.ask(self.at, self.mac, method, &json!({}), patience)
            .await
    }

    /// Carries out an order; the values to publish once the device has
    /// acknowledged it. Nothing is sent once the hub, at `deadline`, no
    /// longer waits.
    pub async fn apply(
        &mut self,
        link: &mut Link,
        key: &str,
        value: &Value,
        deadline: Instant,
    ) -> Result<Vec<(&'static str, Value)>, Failure> {
        let order = self.caps.order(key, value).map_err(Failure::Refused)?;
        let mut patience = Patience::insist(link::ORDER);
        patience.until = patience
            .until
            .min(deadline.checked_sub(MARGIN).unwrap_or(deadline));
        let answer = link
            .ask(
                self.at,
                self.mac,
                proto::SET_PILOT,
                &order.params(),
                patience,
            )
            .await;
        if !matches!(answer, Answer::Silent) {
            self.misses = 0;
        }
        match answer {
            Answer::Got(result) if result.get("success") == Some(&json!(true)) => {
                self.settle_until = Instant::now() + SETTLE;
                Ok(after(order))
            }
            // Most likely a home that only accepts « verified controls ».
            Answer::Refused(proto::INVALID_PARAMS) => Err(Failure::Refused(moli_i18n::tr!(
                "pilotes.wiz.controle_local"
            ))),
            Answer::Got(_) | Answer::Refused(_) => {
                Err(Failure::Refused(moli_i18n::tr!("pilotes.wiz.refuse")))
            }
            Answer::Silent => Err(Failure::Silent(moli_i18n::tr!(
                "pilotes.wiz.pas_de_reponse"
            ))),
        }
    }

    /// A reading as the values of its points.
    pub fn values(&mut self, reading: &Pilot) -> Vec<(&'static str, Value)> {
        let mut out = vec![("on", Value::Bool(reading.on))];
        if self.caps.dimming
            && let Some(percent) = reading.dimming
        {
            out.push(("brightness", Value::Int(i64::from(percent))));
        }
        if self.caps.kelvin.is_some() {
            // Null while it shows a colour, as the other lights do, or a
            // scene that says neither white nor colour (Ocean, Party…).
            match (reading.kelvin, reading.color) {
                (Some(kelvin), _) => {
                    out.push(("color_temp", Value::Int(i64::from(kelvin))));
                }
                (None, Some(_)) => out.push(("color_temp", Value::Null)),
                (None, None) if reading.scene => out.push(("color_temp", Value::Null)),
                (None, None) => {}
            }
        }
        if self.caps.color {
            match reading.color {
                Some(color) => out.push(("color", Value::from(color.hex().as_str()))),
                None if reading.scene && reading.kelvin.is_none() => {
                    out.push(("color", Value::Null));
                }
                None => {}
            }
        }
        if let Some(dbm) = reading.rssi
            && Instant::now() >= self.signal_at
        {
            self.signal_at = Instant::now() + SIGNAL_EVERY;
            out.push(("rssi", Value::Int(dbm)));
        }
        out
    }

    pub fn device(&self, ctx: &DriverCtx) -> Device {
        let native = self.mac.hex();
        let mut points = vec![spec(
            "on",
            &moli_i18n::tr!("pilotes.wiz.allumee"),
            Kind::Binary,
            None,
            Semantic::OnOff,
        )];
        if self.caps.dimming {
            points.push(spec(
                "brightness",
                &moli_i18n::tr!("pilotes.wiz.luminosite"),
                range(1.0, 100.0),
                Some(Unit::Percent),
                Semantic::Brightness,
            ));
        }
        if let Some((min, max)) = self.caps.kelvin {
            points.push(spec(
                "color_temp",
                &moli_i18n::tr!("pilotes.wiz.temperature_couleur"),
                range(f64::from(min), f64::from(max)),
                Unit::parse("K"),
                Semantic::ColorTemp,
            ));
        }
        if self.caps.color {
            points.push(spec(
                "color",
                &moli_i18n::tr!("pilotes.wiz.couleur"),
                Kind::Text,
                None,
                Semantic::Color,
            ));
        }
        let mut signal = spec(
            "rssi",
            &moli_i18n::tr!("pilotes.wiz.signal"),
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
        Device {
            id: self.id.clone(),
            instance: ctx.instance().clone(),
            // The local protocol gives no name: the end of the MAC tells
            // two lamps apart.
            native_name: format!("WiZ {}", &native[8..]).into(),
            manufacturer: Some("WiZ".into()),
            model: self.module.as_deref().map(Into::into),
            description: None,
            native_room: None,
            members: Vec::new(),
            points,
        }
    }
}

fn spec(key: &str, label: &str, kind: Kind, unit: Option<Unit>, semantic: Semantic) -> PointSpec {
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

fn range(min: f64, max: f64) -> Kind {
    Kind::Numeric {
        min: Some(min),
        max: Some(max),
        step: Some(1.0),
    }
}
