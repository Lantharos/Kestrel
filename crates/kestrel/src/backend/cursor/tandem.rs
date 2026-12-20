use super::Picture;

pub(crate) const SHAPE: u32 = 0x101;

fn triangle(x: f32, y: f32) -> f32 {
    let x = x - 4.;
    let y = y - 4.;
    let side = (0.33 * y - x).max(0.33 * x - y) * 0.95;
    let notch = (x.min(y) + 0.26 * x.max(y) - 10.8) * 0.968;
    side.max(notch)
}

fn sparkle(x: f32, y: f32) -> f32 {
    let dx = (x - 26.).abs();
    let dy = (y - 5.5).abs();
    (dx.min(dy) + 0.33 * dx.max(dy) - 1.25) * 0.95
}

fn coverage(distance: f32, unit: f32) -> f32 {
    (0.5 - distance * unit).clamp(0., 1.)
}

pub(super) fn picture(size: u32, scale: f64, fits: (u32, u32)) -> Option<Picture> {
    let unit = (f64::from(size) * scale / 24.) as f32;
    let side = (32. * unit).round() as u32;
    if side > fits.0 || side > fits.1 {
        return None;
    }
    let mut pixels = Vec::with_capacity((side * side * 4) as usize);
    for row in 0..side {
        for col in 0..side {
            let x = (col as f32 + 0.5) / unit;
            let y = (row as f32 + 0.5) / unit;
            let arrow = triangle(x, y);
            let star = sparkle(x, y);
            let ink = coverage(arrow.min(star), unit);
            let rim = coverage((arrow - 1.45).min(star - 1.), unit);
            let shadow = 0.48
                * (1. - (triangle(x, y - 1.).min(sparkle(x, y - 1.)) - 1.).max(0.) / 3.).max(0.);
            let color = if star < arrow {
                [255., 194., 75.]
            } else {
                [255., 101., 76.]
            };
            pixels.extend(color.map(|c| (c * ink + 255. * (rim - ink)).round() as u8));
            pixels.push((255. * (rim + shadow * (1. - rim))).round() as u8);
        }
    }
    let hot = (4. * unit).round() as u32;
    Some(Picture {
        nominal: size,
        size: (side, side),
        hotspot: (hot, hot),
        pixels,
    })
}
