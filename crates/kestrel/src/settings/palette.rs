use std::collections::HashMap;

use crate::follow::{Bus, Properties, Service};
use crate::settings::Scheme;

pub(crate) const APPEARANCE: Service = Service {
    bus: Bus::Session,
    name: "com.lantharos.Roof.Appearance",
    path: "/com/lantharos/Roof/Appearance",
    interface: "com.lantharos.Roof.Appearance",
};

const BLEND_LUMA: [f32; 3] = [0.3, 0.59, 0.11];
const DARK_LIGHTNESS: f32 = 0x2c as f32 / 255.0;
const LIGHT_SURFACE: [f32; 3] = [0.965, 0.965, 0.953];
const NEUTRAL_SURFACE: [f32; 3] = [0.08, 0.08, 0.08];
const LUMINOSITY: (f32, f32) = (0.85, 0.96);
const HUE: (f32, f32) = (0.0, 0.15);
const KNEE: f32 = 0.035;
const CEILING: f32 = 0.04;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Palette {
    light: [f32; 3],
    dark: [f32; 3],
    chroma: f32,
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            light: LIGHT_SURFACE,
            dark: NEUTRAL_SURFACE,
            chroma: 0.0,
        }
    }
}

impl Palette {
    pub(crate) fn read(properties: &Properties) -> Self {
        let surface = |key: &str, otherwise: [f32; 3]| {
            properties
                .get(key)
                .and_then(|value| HashMap::<String, String>::try_from(value.clone()).ok())
                .and_then(|colors| colors.get("surface").and_then(|hex| from_hex(hex)))
                .unwrap_or(otherwise)
        };
        Self {
            light: surface("LightColors", LIGHT_SURFACE),
            dark: surface("DarkColors", NEUTRAL_SURFACE),
            chroma: properties
                .get("WallpaperChroma")
                .and_then(|value| f64::try_from(value).ok())
                .unwrap_or(0.0) as f32,
        }
    }

    pub(crate) fn maris(self, scheme: Scheme) -> ([f32; 3], [f32; 2]) {
        let cast = cast_scale(self.chroma);
        let (tint, luminosity, hue) = match scheme {
            Scheme::Light => (self.light, LUMINOSITY.0, HUE.0),
            Scheme::Dark => (
                with_luminosity(self.dark, DARK_LIGHTNESS),
                LUMINOSITY.1,
                HUE.1,
            ),
        };
        (tint, [luminosity, 1.0 - (1.0 - hue) * cast])
    }
}

fn cast_scale(chroma: f32) -> f32 {
    if chroma <= KNEE {
        return 1.0;
    }
    let room = CEILING - KNEE;
    (KNEE + room * (1.0 - ((KNEE - chroma) / room).exp())) / chroma
}

fn luma(color: [f32; 3]) -> f32 {
    color
        .iter()
        .zip(BLEND_LUMA)
        .map(|(channel, weight)| channel * weight)
        .sum()
}

fn with_luminosity(color: [f32; 3], goal: f32) -> [f32; 3] {
    let moved = color.map(|channel| channel + goal - luma(color));
    let low = moved.iter().copied().fold(f32::MAX, f32::min);
    let high = moved.iter().copied().fold(f32::MIN, f32::max);
    let floored = if low < 0.0 {
        moved.map(|channel| goal + (channel - goal) * goal / (goal - low))
    } else {
        moved
    };
    if high > 1.0 {
        floored.map(|channel| goal + (channel - goal) * (1.0 - goal) / (high - goal))
    } else {
        floored
    }
}

fn from_hex(hex: &str) -> Option<[f32; 3]> {
    let digits = hex.strip_prefix('#').filter(|digits| digits.len() == 6)?;
    let channel = |at: usize| {
        u8::from_str_radix(digits.get(at..at + 2)?, 16)
            .ok()
            .map(|value| f32::from(value) / 255.0)
    };
    Some([channel(0)?, channel(2)?, channel(4)?])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn muted_wallpapers_keep_the_shares() {
        let palette = Palette {
            chroma: 0.02,
            ..Palette::default()
        };
        let close = |[a, b]: [f32; 2], [c, d]: [f32; 2]| (a - c).abs() + (b - d).abs() < 1e-5;
        assert!(close(palette.maris(Scheme::Dark).1, [0.96, 0.15]));
        assert!(close(palette.maris(Scheme::Light).1, [0.85, 0.0]));
    }

    #[test]
    fn vivid_wallpapers_push_the_colour_blend_further() {
        let palette = Palette {
            chroma: 0.12,
            ..Palette::default()
        };
        assert!(palette.maris(Scheme::Dark).1[1] > 0.7);
        assert!(palette.maris(Scheme::Light).1[1] > 0.6);
    }

    #[test]
    fn the_dark_tint_takes_the_lightness_of_2c2c2c() {
        let palette = Palette {
            dark: [0.10, 0.12, 0.20],
            ..Palette::default()
        };
        let (tint, _) = palette.maris(Scheme::Dark);
        assert!((luma(tint) - DARK_LIGHTNESS).abs() < 1e-5);
        assert!(tint[2] > tint[0]);
    }
}
