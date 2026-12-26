//! What a Hue lamp says and takes over Bluetooth. No connection here.
//!
//! One characteristic, [`STATE`], holds the whole state as a list of (tag,
//! length, value): read, written in part, and reported at each change.

use moli_core::color::{hex_to_xy, xy_to_hex};

/// The service every Hue lamp announces.
pub const HUE: &str = "0000fe0f-0000-1000-8000-00805f9b34fb";
pub const STATE: &str = "932c32bd-0007-47a2-835a-a8d455b859dd";
/// What the lamp can do, the same kind of list: the whites it takes.
pub const ABILITIES: &str = "932c32bd-0001-47a2-835a-a8d455b859dd";
/// Not read: a lamp that has one can be dimmed, take a white, a colour.
pub const BRIGHTNESS: &str = "932c32bd-0003-47a2-835a-a8d455b859dd";
pub const WHITE: &str = "932c32bd-0004-47a2-835a-a8d455b859dd";
pub const COLOR: &str = "932c32bd-0005-47a2-835a-a8d455b859dd";
pub const MODEL: &str = "00002a24-0000-1000-8000-00805f9b34fb";

/// The whites of a lamp that does not say its own, in mireds.
const MIREDS: (u16, u16) = (153, 500);

/// The (tag, value) of a list; `None` if it is cut short.
fn entries(mut bytes: &[u8]) -> Option<Vec<(u8, &[u8])>> {
    let mut out = Vec::new();
    while let [tag, length, rest @ ..] = bytes {
        let (value, next) = rest.split_at_checked(usize::from(*length))?;
        out.push((*tag, value));
        bytes = next;
    }
    bytes.is_empty().then_some(out)
}

/// The light a lamp gives, on or not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tint {
    /// In mireds.
    White(u16),
    /// CIE x and y, each out of 65535.
    Color(u16, u16),
}

impl Tint {
    pub fn kelvin(self) -> Option<u16> {
        match self {
            Self::White(mireds) => Some(flip(mireds)),
            Self::Color(..) => None,
        }
    }

    pub fn hex(self) -> Option<String> {
        match self {
            Self::White(_) => None,
            Self::Color(x, y) => xy_to_hex(f64::from(x) / 65535.0, f64::from(y) / 65535.0),
        }
    }
}

/// Mireds to kelvins, and back.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn flip(n: u16) -> u16 {
    (1_000_000.0 / f64::from(n.max(1))).round().min(65535.0) as u16
}

/// What is known of a lamp, or what a report says of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub on: Option<bool>,
    /// 1 to 254.
    pub level: Option<u8>,
    pub tint: Option<Tint>,
}

impl State {
    pub fn read(bytes: &[u8]) -> Option<Self> {
        let mut state = Self::default();
        for (tag, value) in entries(bytes)? {
            match (tag, value) {
                (1, [on]) => state.on = Some(*on != 0),
                (2, [level]) => state.level = Some(*level),
                // All ones, or zeros: not in this mode.
                (3, [a, b]) => match u16::from_le_bytes([*a, *b]) {
                    0 | u16::MAX => {}
                    mireds => state.tint = Some(Tint::White(mireds)),
                },
                (4, [x0, x1, y0, y1]) => {
                    match (
                        u16::from_le_bytes([*x0, *x1]),
                        u16::from_le_bytes([*y0, *y1]),
                    ) {
                        (0, 0) | (u16::MAX, u16::MAX) => {}
                        (x, y) => state.tint = Some(Tint::Color(x, y)),
                    }
                }
                _ => {}
            }
        }
        Some(state)
    }

    /// Takes what `new` says and keeps the rest.
    pub fn update(&mut self, new: Self) {
        self.on = new.on.or(self.on);
        self.level = new.level.or(self.level);
        self.tint = new.tint.or(self.tint);
    }

    /// As the lamp takes it.
    pub fn bytes(self) -> Vec<u8> {
        let mut out = Vec::new();
        if let Some(on) = self.on {
            out.extend([1, 1, u8::from(on)]);
        }
        if let Some(level) = self.level {
            out.extend([2, 1, level]);
        }
        match self.tint {
            Some(Tint::White(mireds)) => {
                out.extend([3, 2]);
                out.extend(mireds.to_le_bytes());
            }
            Some(Tint::Color(x, y)) => {
                out.extend([4, 4]);
                out.extend(x.to_le_bytes());
                out.extend(y.to_le_bytes());
            }
            None => {}
        }
        out
    }

    /// The brightness, 1 to 100 %.
    pub fn percent(self) -> Option<u8> {
        let level = u16::from(self.level?.min(254));
        u8::try_from((level * 100 + 127) / 254)
            .ok()
            .map(|p| p.max(1))
    }
}

/// The level of a brightness in percent.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn level(percent: f64) -> u8 {
    (percent.clamp(1.0, 100.0) * 2.54).round() as u8
}

/// The colour of `#rrggbb`, if it is one.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn color(hex: &str) -> Option<Tint> {
    let (x, y) = hex_to_xy(hex)?;
    let share = |n: f64| (n * 65535.0).round() as u16;
    Some(Tint::Color(share(x), share(y)))
}

/// The whites a lamp takes, in mireds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Whites(u16, u16);

impl Whites {
    /// From [`ABILITIES`].
    pub fn read(bytes: &[u8]) -> Self {
        let list = entries(bytes).unwrap_or_default();
        let said = |wanted| {
            list.iter().find_map(|(tag, value)| match value {
                [a, b] if *tag == wanted => Some(u16::from_le_bytes([*a, *b])),
                _ => None,
            })
        };
        match (said(1), said(2)) {
            (Some(min), Some(max)) if 0 < min && min < max => Self(min, max),
            _ => Self(MIREDS.0, MIREDS.1),
        }
    }

    /// In kelvins, the warmest first.
    pub fn kelvins(self) -> (u16, u16) {
        (flip(self.1), flip(self.0))
    }

    /// The nearest one to a white in kelvins.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub fn nearest(self, kelvin: f64) -> Tint {
        let mireds = flip(kelvin.clamp(1.0, 65535.0) as u16);
        Tint::White(mireds.clamp(self.0, self.1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Said by a real lamp (LCA007, firmware 1.163.1), off.
    const OFF: &[u8] = &[1, 1, 0, 2, 1, 180, 3, 2, 114, 1];
    const SAID: &[u8] = &[
        0, 1, 3, 1, 2, 153, 0, 2, 2, 244, 1, 3, 2, 7, 0, 4, 8, 14, 254, 3, 0, 0, 0, 0, 0, 6, 2, 1,
        0,
    ];

    #[test]
    fn a_real_state_is_read_and_written_back() {
        let state = State::read(OFF).unwrap();
        assert_eq!(state.on, Some(false));
        assert_eq!(state.percent(), Some(71));
        assert_eq!(state.tint.unwrap().kelvin(), Some(2703));
        assert_eq!(state.bytes(), OFF);
        assert_eq!(Whites::read(SAID).kelvins(), (2000, 6536));
    }

    #[test]
    fn a_state_cut_short_is_not_believed() {
        assert_eq!(State::read(&OFF[..9]), None);
        assert_eq!(State::read(&OFF[..4]), None);
        assert_eq!(State::read(&[]), Some(State::default()));
        // An unknown tag is passed over.
        let state = State::read(&[6, 2, 1, 0, 1, 1, 1]).unwrap();
        assert_eq!(state.on, Some(true));
    }

    #[test]
    fn a_colour_takes_the_place_of_a_white() {
        let mut state = State::read(OFF).unwrap();
        state.update(State::read(&[4, 4, 0, 0x80, 0, 0x40]).unwrap());
        assert_eq!(state.tint, Some(Tint::Color(0x8000, 0x4000)));
        assert_eq!(state.tint.unwrap().kelvin(), None);
        assert_eq!(state.percent(), Some(71));
        // The mode the lamp is not in says nothing.
        let other = State::read(&[3, 2, 255, 255, 4, 4, 255, 255, 255, 255]).unwrap();
        assert_eq!(other.tint, None);
    }

    #[test]
    fn each_percent_comes_back_as_it_was_asked() {
        for percent in 1..=100u8 {
            let state = State {
                level: Some(level(f64::from(percent))),
                ..State::default()
            };
            assert_eq!(state.percent(), Some(percent));
        }
        assert_eq!((level(100.0), level(0.0)), (254, 3));
    }

    #[test]
    fn whites_stay_within_what_the_lamp_takes() {
        let whites = Whites::read(SAID);
        assert_eq!(whites.nearest(2700.0), Tint::White(370));
        assert_eq!(whites.nearest(1000.0), Tint::White(500));
        assert_eq!(whites.nearest(9000.0), Tint::White(153));
        assert_eq!(Whites::read(&[1, 2, 0, 0]), Whites(153, 500));
        assert_eq!(color("#ff0000").and_then(Tint::hex).unwrap(), "#ff0000");
        assert_eq!(color("red"), None);
    }
}
