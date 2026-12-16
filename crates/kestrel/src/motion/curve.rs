use std::f32::consts::TAU;

const SMOOTH_SECONDS: f32 = 0.35;
const SETTLED: f32 = 0.998;

pub(crate) fn smooth(seconds: f32) -> f32 {
    let omega = TAU / SMOOTH_SECONDS;
    let t = omega * seconds;
    1.0 - (1.0 + t) * (-t).exp()
}

pub(crate) fn settled(progress: f32) -> bool {
    progress >= SETTLED
}

pub(crate) fn fade(seconds: f32, duration: f32) -> f32 {
    let linear = (seconds / duration).clamp(0.0, 1.0);
    1.0 - (1.0 - linear).powi(3)
}

pub(crate) fn window(progress: f32, from: f32, to: f32) -> f32 {
    ((progress - from) / (to - from)).clamp(0.0, 1.0)
}

pub(crate) fn bezier([x1, y1, x2, y2]: [f32; 4], x: f32) -> f32 {
    let at = |a: f32, b: f32, t: f32| {
        let u = 1.0 - t;
        3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
    };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..24 {
        let middle = (low + high) / 2.0;
        if at(x1, x2, middle) < x {
            low = middle;
        } else {
            high = middle;
        }
    }
    at(y1, y2, (low + high) / 2.0)
}

pub(crate) const GLIDE: [f32; 4] = [0.3333, 1.0, 0.6667, 1.0];
pub(crate) const GENTLE: [f32; 4] = [0.3333, 0.6667, 0.6667, 1.0];
