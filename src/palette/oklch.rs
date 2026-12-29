//! OKLCH: colour as lightness, chroma (strength) and hue, where equal
//! steps look equal. Lets a scheme keep its contrast whatever its hue.

use std::f32::consts::TAU;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Oklch {
    /// 0 black – 1 white.
    pub l: f32,
    /// 0 grey – about 0.3 for the strongest colours.
    pub c: f32,
    /// Degrees.
    pub h: f32,
}

fn to_linear(v: u8) -> f32 {
    let v = f32::from(v) / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn from_linear(v: f32) -> u8 {
    let v = if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

impl Oklch {
    pub fn from_rgb(rgb: [u8; 3]) -> Self {
        let [r, g, b] = rgb.map(to_linear);
        let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
        let bb = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
        Self {
            l: 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
            c: a.hypot(bb),
            h: bb.atan2(a).to_degrees().rem_euclid(360.0),
        }
    }

    fn linear(self) -> [f32; 3] {
        let (sin, cos) = (self.h / 360.0 * TAU).sin_cos();
        let (a, b) = (self.c * cos, self.c * sin);
        let l = (self.l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
        let m = (self.l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
        let s = (self.l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
        [
            4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
            -1.268_438 * l + 2.609_757_4 * m - 0.341_319_4 * s,
            -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
        ]
    }

    /// As sRGB. A colour screens can't show gets weaker, not a different
    /// lightness or hue.
    pub fn to_rgb(mut self) -> [u8; 3] {
        let shown = |c: [f32; 3]| c.iter().all(|v| (-0.0005..=1.0005).contains(v));
        while self.c > 0.0 && !shown(self.linear()) {
            self.c = (self.c - 0.004).max(0.0);
        }
        self.linear().map(from_linear)
    }
}

/// Degrees between two hues, 0–180.
pub fn hue_distance(a: f32, b: f32) -> f32 {
    let d = (a - b).rem_euclid(360.0);
    d.min(360.0 - d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        for rgb in [[0, 0, 0], [255, 255, 255], [122, 162, 247], [255, 0, 0], [3, 200, 90]] {
            let back = Oklch::from_rgb(rgb).to_rgb();
            assert!(
                rgb.iter().zip(back).all(|(a, b)| a.abs_diff(b) <= 1),
                "{rgb:?} -> {back:?}"
            );
        }
    }

    #[test]
    fn known_values() {
        let red = Oklch::from_rgb([255, 0, 0]);
        assert!((red.l - 0.628).abs() < 0.002 && (red.c - 0.2577).abs() < 0.002 && (red.h - 29.2).abs() < 0.3);
        assert!(Oklch::from_rgb([128, 128, 128]).c < 0.001);
    }

    #[test]
    fn impossible_colours_keep_lightness() {
        let c = Oklch {
            l: 0.8,
            c: 0.4,
            h: 260.0,
        };
        let shown = Oklch::from_rgb(c.to_rgb());
        assert!((shown.l - 0.8).abs() < 0.01 && hue_distance(shown.h, 260.0) < 3.0);
    }

    #[test]
    fn hues_wrap() {
        assert_eq!(hue_distance(350.0, 20.0), 30.0);
        assert_eq!(hue_distance(90.0, 270.0), 180.0);
    }
}
