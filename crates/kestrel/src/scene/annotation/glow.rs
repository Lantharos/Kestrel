use crate::rect::Rect;

const SIDE: i32 = 256;
const SLICE: i32 = 64;
const PADDING: i32 = 12;

#[derive(Clone, Copy)]
pub(super) enum Glow {
    Desktop,
    Mark,
}

impl Glow {
    pub(super) fn pixels(self, accent: Option<[u8; 3]>) -> Vec<u8> {
        let [r, g, b] = accent.unwrap_or([65, 149, 255]);
        let lift = 140u8.saturating_sub(r.max(g).max(b));
        let color = [b + lift, g + lift, r + lift, 255].map(f32::from);
        let mut pixels = Vec::with_capacity((SIDE * SIDE * 4) as usize);
        for y in 0..SIDE {
            for x in 0..SIDE {
                let dx = x.min(SIDE - 1 - x) as f32 + 0.5;
                let dy = y.min(SIDE - 1 - y) as f32 + 0.5;
                let alpha = match self {
                    Self::Desktop => {
                        let blend = (1. - (dx - dy).abs() / 24.).max(0.);
                        let distance = (dx.min(dy)
                            - 6. * blend * blend * (1. - dx.max(dy) / 64.).max(0.))
                        .max(0.);
                        let slice = SLICE as f32;
                        let t = ((dx.max(dy) - slice) / slice).clamp(0., 1.);
                        let along = t * t * (3. - 2. * t);
                        let strength = 0.48 + 0.28 * along + 0.09 * (along * 9.).sin();
                        let reach = 64. * (0.09 + 0.91 * strength);
                        let glow = (-1.8 * distance / reach).exp();
                        let base = (-distance / 3.84).exp();
                        let fade = ((64. - distance) / 28.8).clamp(0., 1.);
                        ((glow * (0.35 + 0.65 * strength) + 0.3 * base) * 0.82).min(0.9)
                            * fade
                            * fade
                            * (3. - 2. * fade)
                    }
                    Self::Mark => {
                        let a = 24. - dx * 0.5;
                        let b = 24. - dy * 0.5;
                        let distance = a.max(0.).hypot(b.max(0.)) + a.max(b).min(0.) - 12.;
                        let falloff = if distance > 0. { 4.7 } else { 3.1 };
                        let rise = distance.abs();
                        (0.78 * (-rise / falloff).exp() + 0.38 * (-rise / 1.1).exp()).min(1.)
                            * (1. - (rise / 12.).powi(2)).max(0.)
                    }
                };
                let opacity = alpha * (165. / 255.);
                pixels.extend(color.map(|channel| (channel * opacity).round() as u8));
            }
        }
        pixels
    }

    pub(super) fn patches(self, area: Rect, mut push: impl FnMut(Rect, [f32; 4])) {
        if area.is_empty() {
            return;
        }
        let (bounds, depth) = match self {
            Self::Desktop => (area, (area.width().min(area.height()) / 12).clamp(36, 104)),
            Self::Mark => (area.grow(PADDING), 32),
        };
        let d = depth.min(bounds.width() / 2).min(bounds.height() / 2);
        let axis = |start, end| [start, start + d, end - d, end];
        let xs = axis(bounds.x0, bounds.x1);
        let ys = axis(bounds.y0, bounds.y1);
        let q = SLICE as f32 / SIDE as f32;
        let uv = [0., q, 1. - q, 1.];
        for y in 0..3 {
            for x in 0..3 {
                if x == 1 && y == 1 {
                    continue;
                }
                let rect = Rect::new(xs[x], ys[y], xs[x + 1] - xs[x], ys[y + 1] - ys[y]);
                if !rect.is_empty() {
                    push(rect, [uv[x], uv[y], uv[x + 1] - uv[x], uv[y + 1] - uv[y]])
                }
            }
        }
    }
}

pub(super) const SIZE: u32 = SIDE as u32;
