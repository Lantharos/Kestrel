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
