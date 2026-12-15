use std::f32::consts::TAU;

const SMOOTH_SECONDS: f32 = 0.35;
const SETTLED: f32 = 0.998;
const SOLVE_STEPS: usize = 8;
const SOLVE_EPSILON: f32 = 1e-5;

pub(crate) const QUICK: f32 = 0.167;
pub(crate) const STANDARD: f32 = 0.25;
pub(crate) const LONG: f32 = 0.5;

pub(crate) const LINEAR: Bezier = Bezier([0.0, 0.0, 1.0, 1.0]);
pub(crate) const DECELERATE: Bezier = Bezier([0.0, 0.0, 0.0, 1.0]);
pub(crate) const GENTLE: Bezier = Bezier([0.3333, 0.6667, 0.6667, 1.0]);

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

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Bezier([f32; 4]);

impl Bezier {
    pub(crate) fn at(self, progress: f32) -> f32 {
        let [x1, y1, x2, y2] = self.0;
        if progress <= 0.0 || progress >= 1.0 || (x1 == y1 && x2 == y2) {
            return progress.clamp(0.0, 1.0);
        }
        cubic(y1, y2, self.solve(progress))
    }

    fn solve(self, x: f32) -> f32 {
        let [x1, _, x2, _] = self.0;
        let mut t = x;
        for _ in 0..SOLVE_STEPS {
            let error = cubic(x1, x2, t) - x;
            if error.abs() < SOLVE_EPSILON {
                return t;
            }
            let slope = slope(x1, x2, t);
            if slope.abs() < SOLVE_EPSILON {
                break;
            }
            t -= error / slope;
        }
        let (mut low, mut high) = (0.0, 1.0);
        t = x;
        while high - low > SOLVE_EPSILON {
            if cubic(x1, x2, t) < x {
                low = t;
            } else {
                high = t;
            }
            t = (low + high) / 2.0;
        }
        t
    }
}

fn cubic(p1: f32, p2: f32, t: f32) -> f32 {
    let u = 1.0 - t;
    3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t
}

fn slope(p1: f32, p2: f32, t: f32) -> f32 {
    let u = 1.0 - t;
    3.0 * u * u * p1 + 6.0 * u * t * (p2 - p1) + 3.0 * t * t * (1.0 - p2)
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
