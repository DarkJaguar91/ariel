//! `"#rrggbb"` / `"#rrggbbaa"` colours in the config.

use iced::Color;
use serde::{Deserialize, Deserializer, de};

pub fn optional<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Color>, D::Error> {
    let s = String::deserialize(d)?;
    parse(&s)
        .map(Some)
        .ok_or_else(|| de::Error::custom(format!("invalid colour {s:?}, expected #rrggbb or #rrggbbaa")))
}

fn parse(s: &str) -> Option<Color> {
    let hex = s.strip_prefix('#')?;
    if !hex.is_ascii() || !(hex.len() == 6 || hex.len() == 8) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    let alpha = if hex.len() == 8 { byte(6)? as f32 / 255.0 } else { 1.0 };
    Some(Color::from_rgba8(byte(0)?, byte(2)?, byte(4)?, alpha))
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn parses_rgb_and_rgba() {
        let c = parse("#ff8000").unwrap();
        assert_eq!((c.r, c.g, c.a), (1.0, 128.0 / 255.0, 1.0));
        assert_eq!(parse("#00000080").unwrap().a, 128.0 / 255.0);
    }

    #[test]
    fn rejects_bad_input() {
        for bad in ["ff8000", "#ff80", "#gg0000", "#ff8000ff00", "#ffé000"] {
            assert!(parse(bad).is_none(), "{bad}");
        }
    }
}
