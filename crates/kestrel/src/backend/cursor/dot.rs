use super::Picture;

const NOMINAL: f64 = 24.0;
const CANVAS: f64 = 32.0;
const CENTRE: f64 = 16.0;
const SHADOW_RADIUS: f64 = 3.5;
const SHADOW_DROP: f64 = 0.5;
const SHADOW_SOFTNESS: f64 = 2.4;
const SHADOW_OPACITY: f64 = 0.35;
const RING_RADIUS: f64 = 3.25;
const INK_RADIUS: f64 = 2.25;

pub(super) fn dot(size: u32, scale: f64, fits: (u32, u32)) -> Option<Picture> {
    let unit = f64::from(size) / NOMINAL * scale;
    let side = (CANVAS * unit).round() as u32;
    if side > fits.0 || side > fits.1 {
        return None;
    }
    let centre = CENTRE * unit;
    let mut pixels = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let (px, py) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
            let from = |dy: f64| (px - centre).hypot(py - centre - dy * unit);
            let cover = |radius: f64, distance: f64, softness: f64| {
                ((radius * unit - distance) / softness + 0.5).clamp(0.0, 1.0)
            };
            let shadow =
                SHADOW_OPACITY * cover(SHADOW_RADIUS, from(SHADOW_DROP), SHADOW_SOFTNESS * unit);
            let ring = cover(RING_RADIUS, from(0.0), 1.0);
            let ink = cover(INK_RADIUS, from(0.0), 1.0);
            let alpha = ring + shadow * (1.0 - ring);
            let white = ring * (1.0 - ink);
            let value = (white * 255.0).round() as u8;
            pixels.extend_from_slice(&[value, value, value, (alpha * 255.0).round() as u8]);
        }
    }
    let hotspot = centre.floor() as u32;
    Some(Picture {
        nominal: size,
        size: (side, side),
        hotspot: (hotspot, hotspot),
        pixels,
    })
}
