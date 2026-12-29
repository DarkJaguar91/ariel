//! A dark colour scheme from a picture. The picture decides the hues and
//! how strong they are; lightness is fixed, so text stays readable
//! whatever the wallpaper.

use super::oklch::{Oklch, hue_distance};
use serde::{Deserialize, Serialize};

pub type Rgb = [u8; 3];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scheme {
    /// Darker than `background`, for what lies behind everything.
    pub base: Rgb,
    pub background: Rgb,
    pub surface: Rgb,
    pub foreground: Rgb,
    pub muted: Rgb,
    pub accent: Rgb,
    /// The picture's other colour, or a neighbour of the first.
    pub accent2: Rgb,
    pub warning: Rgb,
    pub urgent: Rgb,
}

/// Hue circle in 10° steps.
const BINS: usize = 36;
const STEP: f32 = 360.0 / BINS as f32;
/// Weaker than this is grey, and has no hue worth using.
const GREY: f32 = 0.025;
/// Colour needed for a coloured scheme: the picture's average chroma.
const COLOURFUL: f32 = 0.004;
/// In a grey picture, colour this strong can still be a detail that stands
/// out (red hair on a black and white drawing)…
const VIVID: f32 = 0.07;
/// …if it covers this much of the picture…
const DETAIL: f32 = 0.002;
/// …and this much of it is one hue. Otherwise it's a scatter of colours.
const ONE_HUE: f32 = 0.85;
/// A second colour must be this far from the first and have this share of
/// its weight.
const APART: f32 = 50.0;
const SHARE: f32 = 0.12;

/// The hues in a picture that stand out.
#[derive(Debug, PartialEq)]
struct Hues {
    main: f32,
    chroma: f32,
    second: Option<f32>,
}

fn hues(pixels: impl Iterator<Item = Rgb>) -> Option<Hues> {
    // Per bin: weight, and weighted sums for the average hue and chroma.
    let mut bins = [[0.0f32; 4]; BINS];
    let mut count = 0.0;
    for p in pixels.map(Oklch::from_rgb) {
        count += 1.0;
        // Hues in near black and near white are mostly noise.
        if p.c < GREY || !(0.12..0.97).contains(&p.l) {
            continue;
        }
        // Strong colours count for more than their area, up to a point.
        let weight = p.c.min(0.2) * (0.5 + p.c.min(0.2) * 5.0);
        let (sin, cos) = p.h.to_radians().sin_cos();
        let bin = &mut bins[(p.h / STEP) as usize % BINS];
        for (sum, v) in bin.iter_mut().zip([1.0, cos, sin, p.c]) {
            *sum += weight * v;
        }
    }
    let total: f32 = bins.iter().map(|b| b[0]).sum();
    if count == 0.0 || total / count < COLOURFUL {
        return None;
    }

    // Each bin with its neighbours, so a hue on an edge isn't split.
    let around: Vec<[f32; 4]> = (0..BINS)
        .map(|i| {
            let mut sum = [0.0; 4];
            for (offset, share) in [(BINS - 1, 0.6), (0, 1.0), (1, 0.6)] {
                for (s, v) in sum.iter_mut().zip(bins[(i + offset) % BINS]) {
                    *s += v * share;
                }
            }
            sum
        })
        .collect();
    let hue = |b: &[f32; 4]| b[2].atan2(b[1]).to_degrees().rem_euclid(360.0);
    let strongest = |b: &&[f32; 4], other: &&[f32; 4]| b[0].total_cmp(&other[0]);

    let main = around.iter().max_by(strongest)?;
    let second = around
        .iter()
        .filter(|b| b[0] >= main[0] * SHARE && hue_distance(hue(b), hue(main)) >= APART)
        .max_by(strongest);
    Some(Hues {
        main: hue(main),
        chroma: main[3] / main[0],
        second: second.map(hue),
    })
}

/// Hue and chroma of the one strong colour in an otherwise grey picture.
fn detail(pixels: impl Iterator<Item = Rgb>) -> Option<(f32, f32)> {
    // Per bin: count, and sums for the average hue and chroma.
    let mut bins = [[0.0f32; 4]; BINS];
    let mut count = 0.0;
    for p in pixels.map(Oklch::from_rgb) {
        count += 1.0;
        if p.c < VIVID || !(0.2..0.97).contains(&p.l) {
            continue;
        }
        let (sin, cos) = p.h.to_radians().sin_cos();
        let bin = &mut bins[(p.h / STEP) as usize % BINS];
        for (sum, v) in bin.iter_mut().zip([1.0, cos, sin, p.c]) {
            *sum += v;
        }
    }
    let vivid: f32 = bins.iter().map(|b| b[0]).sum();
    let around = |i: usize| {
        let near = [BINS - 1, 0, 1].map(|offset| bins[(i + offset) % BINS]);
        std::array::from_fn::<f32, 4, _>(|k| near.iter().map(|b| b[k]).sum())
    };
    let [n, cos, sin, chroma] = (0..BINS).map(around).max_by(|a, b| a[0].total_cmp(&b[0]))?;
    (vivid > 0.0 && n >= count * DETAIL && n >= vivid * ONE_HUE)
        .then(|| (sin.atan2(cos).to_degrees().rem_euclid(360.0), chroma / n))
}

/// How much of a picture's chroma accents get.
fn accent_strength(chroma: f32) -> f32 {
    (chroma * 1.2).clamp(0.075, 0.14)
}

impl Scheme {
    pub fn from_pixels(pixels: impl Iterator<Item = Rgb> + Clone) -> Self {
        // A grey picture gets greys with a hint of blue, and its accent from
        // a colourful detail if it has one.
        let (main, strength, second) = match hues(pixels.clone()) {
            Some(h) => (h.main, accent_strength(h.chroma), h.second),
            None => (260.0, 0.02, None),
        };
        let (accent, accent_strength) = match detail(pixels) {
            Some((hue, chroma)) if strength < 0.05 => (hue, accent_strength(chroma)),
            _ => (main, strength),
        };
        // Pale pictures get paler backgrounds.
        let tint = (strength * 0.22).min(0.028);
        let colour = |l, c, h: f32| Oklch { l, c, h }.to_rgb();
        let second = second.unwrap_or((accent + 60.0) % 360.0);
        Self {
            base: colour(0.15, tint * 0.8, main),
            background: colour(0.205, tint, main),
            surface: colour(0.295, tint * 1.4, main),
            foreground: colour(0.90, 0.018_f32.min(strength), main),
            muted: colour(0.68, 0.035_f32.min(strength), main),
            accent: colour(0.78, accent_strength, accent),
            accent2: colour(0.80, accent_strength * 0.9, second),
            warning: colour(0.84, 0.12, 85.0),
            // Always red, and deeper when the accent is reddish too.
            urgent: if hue_distance(accent, 20.0) < 35.0 && accent_strength > 0.05 {
                colour(0.66, 0.21, 22.0)
            } else {
                colour(0.72, 0.15, 17.0)
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(rgb: Rgb) -> f32 {
        let [r, g, b] = rgb.map(|v| {
            let v = f32::from(v) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    /// WCAG contrast ratio.
    fn contrast(a: Rgb, b: Rgb) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    fn flat(l: f32, c: f32, h: f32, n: usize) -> impl Iterator<Item = Rgb> + Clone {
        std::iter::repeat_n(Oklch { l, c, h }.to_rgb(), n)
    }

    fn hue_of(rgb: Rgb) -> f32 {
        Oklch::from_rgb(rgb).h
    }

    #[test]
    fn readable_in_every_hue() {
        for h in (0..360).step_by(15) {
            for c in [0.0, 0.05, 0.25] {
                let s = Scheme::from_pixels(flat(0.5, c, h as f32, 50));
                for (text, back, least) in [
                    (s.foreground, s.background, 10.0),
                    (s.foreground, s.surface, 7.0),
                    (s.muted, s.background, 4.5),
                    (s.muted, s.surface, 4.5),
                    (s.accent, s.background, 7.0),
                    (s.urgent, s.background, 4.5),
                    (s.warning, s.background, 7.0),
                ] {
                    let ratio = contrast(text, back);
                    assert!(ratio >= least, "hue {h} chroma {c}: {text:?} on {back:?} is {ratio}");
                }
            }
        }
    }

    #[test]
    fn follows_the_picture() {
        // Mostly dark blue, some orange, and a lot of grey.
        let pixels = flat(0.3, 0.1, 260.0, 500)
            .chain(flat(0.7, 0.15, 60.0, 120))
            .chain(flat(0.4, 0.0, 0.0, 2000));
        let s = Scheme::from_pixels(pixels);
        assert!(hue_distance(hue_of(s.accent), 260.0) < 8.0);
        assert!(hue_distance(hue_of(s.accent2), 60.0) < 8.0);
        assert!(hue_distance(hue_of(s.background), 260.0) < 20.0);
    }

    #[test]
    fn grey_pictures_stay_grey() {
        for s in [
            Scheme::from_pixels(flat(0.5, 0.0, 0.0, 100)),
            Scheme::from_pixels(std::iter::empty()),
        ] {
            assert!(Oklch::from_rgb(s.accent).c < 0.03);
            assert!(Oklch::from_rgb(s.urgent).c > 0.1);
        }
    }

    #[test]
    fn a_detail_colours_a_grey_picture() {
        let grey = || flat(0.3, 0.0, 0.0, 1000);
        let s = Scheme::from_pixels(grey().chain(flat(0.5, 0.15, 5.0, 4)));
        assert!(hue_distance(hue_of(s.accent), 5.0) < 8.0);
        assert!(Oklch::from_rgb(s.accent).c > 0.07);
        // The rest stays grey.
        assert!(Oklch::from_rgb(s.background).c < 0.01);
        assert!(contrast(s.accent, s.background) >= 7.0);
        // Too little of it, or a scatter of colours.
        let speck = grey().chain(flat(0.5, 0.15, 5.0, 1));
        let scatter = grey().chain((0..6).flat_map(|i| flat(0.5, 0.1, i as f32 * 60.0, 1)));
        for s in [Scheme::from_pixels(speck), Scheme::from_pixels(scatter)] {
            assert!(Oklch::from_rgb(s.accent).c < 0.03);
        }
    }

    #[test]
    fn hue_at_the_wrap() {
        let s = Scheme::from_pixels(flat(0.6, 0.12, 358.0, 50).chain(flat(0.6, 0.12, 3.0, 50)));
        assert!(hue_distance(hue_of(s.accent), 0.0) < 8.0);
    }
}
