//! Light colours: « #rrggbb » (what people and pages pick) and CIE xy (what
//! Hue and Zigbee lamps take). Wide-gamut D65 conversion, as Philips
//! documents it; each lamp clamps to its own gamut.

/// `#rrggbb` → CIE xy (four decimals). `None` for anything else, black
/// included (it has no colour).
#[must_use]
pub fn hex_to_xy(hex: &str) -> Option<(f64, f64)> {
    let [red, green, blue] = parse_hex(hex)?.map(|c| linear(f64::from(c) / 255.0));
    let cx = red * 0.664_511 + green * 0.154_324 + blue * 0.162_028;
    let cy = red * 0.283_881 + green * 0.668_433 + blue * 0.047_685;
    let cz = red * 0.000_088 + green * 0.072_310 + blue * 0.986_039;
    let sum = cx + cy + cz;
    (sum > 0.0).then(|| (round4(cx / sum), round4(cy / sum)))
}

/// CIE xy → `#rrggbb`, at full brightness. `None` outside the diagram.
#[must_use]
pub fn xy_to_hex(x: f64, y: f64) -> Option<String> {
    if !(x.is_finite() && y.is_finite()) || x < 0.0 || y <= 0.0 || x + y > 1.0 {
        return None;
    }
    let (cx, cz) = (x / y, (1.0 - x - y) / y);
    let red = cx * 1.656_492 - 0.354_851 - cz * 0.255_038;
    let green = -cx * 0.707_196 + 1.655_397 + cz * 0.036_152;
    let blue = cx * 0.051_713 - 0.121_364 + cz * 1.011_530;
    let [red, green, blue] = [red, green, blue].map(|c| c.max(0.0));
    let top = red.max(green).max(blue);
    if top <= 0.0 {
        return None;
    }
    let [red, green, blue] = [red, green, blue].map(|c| byte(gamma(c / top)));
    Some(format!("#{red:02x}{green:02x}{blue:02x}"))
}

/// `#rrggbb` → (hue in degrees, saturation 0 to 1), brightness left
/// aside (lamps that take hue and saturation set it on their own). `None`
/// for anything else, black included.
#[must_use]
pub fn hex_to_hs(hex: &str) -> Option<(f64, f64)> {
    let [r, g, b] = parse_hex(hex)?.map(|c| f64::from(c) / 255.0);
    let max = r.max(g).max(b);
    if max <= 0.0 {
        return None;
    }
    let delta = max - r.min(g).min(b);
    let hue = if delta <= 0.0 {
        0.0
    } else if (max - r).abs() < f64::EPSILON {
        60.0 * ((g - b) / delta).rem_euclid(6.0)
    } else if (max - g).abs() < f64::EPSILON {
        60.0 * ((b - r) / delta + 2.0)
    } else {
        60.0 * ((r - g) / delta + 4.0)
    };
    let round = |v: f64, places: f64| (v * places).round() / places;
    Some((round(hue, 10.0), round(delta / max, 1000.0)))
}

/// (hue in degrees, saturation 0 to 1) → `#rrggbb`, at full brightness.
/// `None` if either is not a number.
#[must_use]
#[allow(clippy::many_single_char_names)]
pub fn hs_to_hex(hue: f64, saturation: f64) -> Option<String> {
    if !(hue.is_finite() && saturation.is_finite()) {
        return None;
    }
    let h = hue.rem_euclid(360.0) / 60.0;
    let c = saturation.clamp(0.0, 1.0);
    let x = c * (1.0 - (h.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match h {
        h if h < 1.0 => (c, x, 0.0),
        h if h < 2.0 => (x, c, 0.0),
        h if h < 3.0 => (0.0, c, x),
        h if h < 4.0 => (0.0, x, c),
        h if h < 5.0 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = 1.0 - c;
    let [r, g, b] = [r, g, b].map(|v| byte(v + m));
    Some(format!("#{r:02x}{g:02x}{b:02x}"))
}

/// `#rrggbb` → CIE xy with the standard sRGB primaries (red 0.64 / 0.33), four decimals: what lamps that are
/// not Philips Hue read (Matter). Hue's wide gamut ([`hex_to_xy`]) puts red at x 0.70, outside what a plain
/// RGB lamp can show: a Govee ribbon answered with green.
#[must_use]
pub fn srgb_to_xy(hex: &str) -> Option<(f64, f64)> {
    let [red, green, blue] = parse_hex(hex)?.map(|c| linear(f64::from(c) / 255.0));
    let cx = red * 0.412_456 + green * 0.357_576 + blue * 0.180_437;
    let cy = red * 0.212_673 + green * 0.715_152 + blue * 0.072_175;
    let cz = red * 0.019_334 + green * 0.119_192 + blue * 0.950_304;
    let sum = cx + cy + cz;
    (sum > 0.0).then(|| (round4(cx / sum), round4(cy / sum)))
}

/// CIE xy → `#rrggbb` (standard sRGB), at full brightness. `None` outside the diagram.
#[must_use]
pub fn xy_to_srgb(x: f64, y: f64) -> Option<String> {
    if !(x.is_finite() && y.is_finite()) || x < 0.0 || y <= 0.0 || x + y > 1.0 {
        return None;
    }
    let (cx, cz) = (x / y, (1.0 - x - y) / y);
    let red = cx * 3.240_454 - 1.537_139 - cz * 0.498_531;
    let green = -cx * 0.969_266 + 1.876_011 + cz * 0.041_556;
    let blue = cx * 0.055_643 - 0.204_026 + cz * 1.057_225;
    let [red, green, blue] = [red, green, blue].map(|c| c.max(0.0));
    let top = red.max(green).max(blue);
    if top <= 0.0 {
        return None;
    }
    let [red, green, blue] = [red, green, blue].map(|c| byte(gamma(c / top)));
    Some(format!("#{red:02x}{green:02x}{blue:02x}"))
}

fn parse_hex(hex: &str) -> Option<[u8; 3]> {
    let digits = hex.strip_prefix('#')?;
    if digits.len() != 6 || !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let at = |i: usize| u8::from_str_radix(&digits[i..i + 2], 16).ok();
    Some([at(0)?, at(2)?, at(4)?])
}

fn linear(c: f64) -> f64 {
    if c > 0.040_45 {
        ((c + 0.055) / 1.055).powf(2.4)
    } else {
        c / 12.92
    }
}

fn gamma(c: f64) -> f64 {
    if c <= 0.003_130_8 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn byte(c: f64) -> u8 {
    // Clamped to [0, 255] first: the cast cannot truncate.
    (c * 255.0).round().clamp(0.0, 255.0) as u8
}

fn round4(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hue_and_saturation_go_both_ways() {
        assert_eq!(hex_to_hs("#ff0000"), Some((0.0, 1.0)));
        assert_eq!(hex_to_hs("#00ff00"), Some((120.0, 1.0)));
        assert_eq!(hex_to_hs("#ffffff"), Some((0.0, 0.0)));
        assert_eq!(hex_to_hs("#000000"), None);
        assert_eq!(hex_to_hs("rouge"), None);
        assert_eq!(hs_to_hex(240.0, 1.0).as_deref(), Some("#0000ff"));
        assert_eq!(hs_to_hex(0.0, 0.0).as_deref(), Some("#ffffff"));
        assert_eq!(hs_to_hex(f64::NAN, 1.0), None);
        for hex in ["#ff8000", "#ffc768", "#3366cc", "#ff00ff"] {
            let (h, s) = hex_to_hs(hex).unwrap();
            let back = hs_to_hex(h, s).unwrap();
            // Brightness is set aside: compare at full brightness.
            let (h2, s2) = hex_to_hs(&back).unwrap();
            assert!(
                (h - h2).abs() < 1.0 && (s - s2).abs() < 0.01,
                "{hex} → {back}"
            );
        }
    }

    #[test]
    fn primaries_and_white_go_both_ways() {
        assert_eq!(hex_to_xy("#ff0000"), Some((0.7006, 0.2993)));
        assert_eq!(hex_to_xy("#ffffff"), Some((0.3227, 0.329)));
        for hex in ["#ff0000", "#00ff00", "#0000ff", "#ffffff", "#ff8000"] {
            let (x, y) = hex_to_xy(hex).unwrap();
            let back = xy_to_hex(x, y).unwrap();
            let delta = parse_hex(&back)
                .unwrap()
                .iter()
                .zip(parse_hex(hex).unwrap())
                .map(|(a, b)| a.abs_diff(b))
                .max()
                .unwrap();
            assert!(delta <= 3, "{hex} → ({x}, {y}) → {back}");
        }
    }

    #[test]
    fn standard_srgb_has_the_textbook_primaries_and_comes_back() {
        assert_eq!(srgb_to_xy("#ff0000"), Some((0.64, 0.33)));
        assert_eq!(srgb_to_xy("#00ff00"), Some((0.3, 0.6)));
        assert_eq!(srgb_to_xy("#0000ff"), Some((0.15, 0.06)));
        assert_eq!(srgb_to_xy("#ffffff"), Some((0.3127, 0.329)));
        for hex in [
            "#ff0000", "#00ff00", "#0000ff", "#ffffff", "#ff8000", "#ffa758",
        ] {
            let (x, y) = srgb_to_xy(hex).unwrap();
            let back = xy_to_srgb(x, y).unwrap();
            let delta = parse_hex(&back)
                .unwrap()
                .iter()
                .zip(parse_hex(hex).unwrap())
                .map(|(a, b)| a.abs_diff(b))
                .max()
                .unwrap();
            assert!(delta <= 3, "{hex} → ({x}, {y}) → {back}");
        }
        assert_eq!(srgb_to_xy("#000000"), None);
        assert_eq!(xy_to_srgb(0.8, 0.5), None);
    }

    #[test]
    fn nonsense_is_refused() {
        for bad in ["ff0000", "#ff00", "#gg0000", "#000000", "", "#ff00001"] {
            assert_eq!(hex_to_xy(bad), None, "{bad}");
        }
        assert_eq!(xy_to_hex(0.0, 0.0), None);
        assert_eq!(xy_to_hex(0.8, 0.5), None);
        assert_eq!(xy_to_hex(f64::NAN, 0.3), None);
    }
}
