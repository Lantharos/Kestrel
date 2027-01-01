const WINDOW_US: u64 = 600_000;
const MAX_GAP_US: u64 = 100_000;
const TURN_TRAVEL: f64 = 6.0;
const STROKE_TRAVEL: f64 = 40.0;
const STROKE_SPEED: f64 = 500.0;
const STROKE_STRAIGHTNESS: f64 = 0.8;
const REVERSAL_COSINE: f64 = -0.5;
const REVERSALS: usize = 3;

#[derive(Clone, Copy, Default)]
struct Stroke {
    x: f64,
    y: f64,
    path: f64,
    start_us: u64,
}

impl Stroke {
    fn begin(start_us: u64) -> Self {
        Self {
            start_us,
            ..Self::default()
        }
    }

    fn extend(&mut self, dx: f64, dy: f64, length: f64) {
        self.x += dx;
        self.y += dy;
        self.path += length;
    }

    fn travel(&self) -> f64 {
        self.x.hypot(self.y)
    }

    fn shakes(&self, end_us: u64) -> bool {
        let travel = self.travel();
        let seconds = end_us.saturating_sub(self.start_us) as f64 / 1_000_000.0;
        travel >= STROKE_TRAVEL
            && travel >= STROKE_STRAIGHTNESS * self.path
            && self.path >= STROKE_SPEED * seconds
    }
}

#[derive(Default)]
pub(crate) struct Shake {
    last_us: u64,
    stroke: Stroke,
    turn: Stroke,
    reversals: Vec<u64>,
}

impl Shake {
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn feed(&mut self, time_us: u64, dx: f64, dy: f64) -> bool {
        let length = dx.hypot(dy);
        if length == 0.0 {
            return false;
        }
        let mut previous_us = self.last_us;
        self.last_us = time_us;
        if !(previous_us..=previous_us + MAX_GAP_US).contains(&time_us) {
            self.stroke = Stroke::begin(time_us);
            self.turn.path = 0.0;
            self.reversals.clear();
            previous_us = time_us;
        }
        if self.turn.path == 0.0 {
            if dx * self.stroke.x + dy * self.stroke.y >= 0.0 {
                self.stroke.extend(dx, dy, length);
                return false;
            }
            self.turn = Stroke::begin(previous_us);
        }
        self.turn.extend(dx, dy, length);
        let stroke_travel = self.stroke.travel();
        let turn_travel = self.turn.travel();
        let cosine = (self.turn.x * self.stroke.x + self.turn.y * self.stroke.y)
            / (turn_travel * stroke_travel);
        if cosine >= 0.0 {
            let turn = self.turn;
            self.stroke.extend(turn.x, turn.y, turn.path);
            self.turn.path = 0.0;
            return false;
        }
        if cosine <= REVERSAL_COSINE && turn_travel >= TURN_TRAVEL {
            return self.reverse();
        }
        if turn_travel >= STROKE_TRAVEL.max(stroke_travel) {
            self.stroke = self.turn;
            self.turn.path = 0.0;
            self.reversals.clear();
        }
        false
    }

    fn reverse(&mut self) -> bool {
        let reversal_us = self.turn.start_us;
        let counts = self.stroke.shakes(reversal_us);
        self.stroke = self.turn;
        self.turn.path = 0.0;
        if !counts {
            self.reversals.clear();
            return false;
        }
        if self.reversals.len() == REVERSALS {
            self.reversals.remove(0);
        }
        self.reversals.push(reversal_us);
        self.reversals.len() == REVERSALS && reversal_us - self.reversals[0] <= WINDOW_US
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::{FRAC_PI_2, TAU};

    use super::Shake;

    type Point = (f64, f64);

    fn along(corners: &[Point], speed: f64, seconds: f64) -> Point {
        let mut travelled = speed * seconds;
        for pair in corners.windows(2) {
            let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
            let length = (x1 - x0).hypot(y1 - y0);
            if travelled <= length {
                let part = travelled / length;
                return (x0 + (x1 - x0) * part, y0 + (y1 - y0) * part);
            }
            travelled -= length;
        }
        corners[corners.len() - 1]
    }

    fn shakes(path: impl Fn(f64) -> Point, seconds: f64, rate: f64) -> bool {
        let mut shake = Shake::default();
        let start_us = 10_000_000;
        let mut last = path(0.0);
        let mut shaken = false;
        for sample in 1..=(seconds * rate) as u32 {
            let t = f64::from(sample) / rate;
            let point = path(t);
            shaken |= shake.feed(
                start_us + (t * 1_000_000.0) as u64,
                point.0 - last.0,
                point.1 - last.1,
            );
            last = point;
        }
        shaken
    }

    #[test]
    fn shaking_grows_the_pointer() {
        assert!(shakes(
            |t| (110.0 * (TAU * 2.5 * t).sin(), 12.0 * (TAU * 5.0 * t).sin()),
            1.2,
            125.0
        ));
        assert!(shakes(
            |t| (140.0 * (TAU * 1.8 * t).sin(), 0.0),
            1.5,
            1000.0
        ));
        assert!(shakes(
            |t| {
                let swing = 50.0 * (TAU * 3.5 * t).sin();
                (swing, 0.4 * swing)
            },
            1.2,
            70.0
        ));
        assert!(shakes(
            |t| (120.0 * (TAU * 2.5 * t).cos(), 35.0 * (TAU * 2.5 * t).sin()),
            1.2,
            125.0
        ));
    }

    #[test]
    fn ordinary_movement_is_no_shake() {
        assert!(!shakes(
            |t| {
                let progress = (t / 0.3).min(1.0);
                (1600.0 * (FRAC_PI_2 * progress).sin(), 200.0 * progress)
            },
            0.5,
            1000.0
        ));
        assert!(!shakes(
            |t| (120.0 * (TAU * 2.5 * t).cos(), 120.0 * (TAU * 2.5 * t).sin()),
            1.6,
            125.0
        ));
        let zigzag: Vec<Point> = (0..9)
            .map(|corner| (f64::from(corner % 2) * 120.0, f64::from(corner) * 40.0))
            .collect();
        assert!(!shakes(|t| along(&zigzag, 300.0, t), 4.0, 125.0));
        let overshoot = [(0.0, 0.0), (700.0, 60.0), (610.0, 52.0), (640.0, 55.0)];
        assert!(!shakes(|t| along(&overshoot, 2400.0, t), 0.5, 1000.0));
        assert!(!shakes(
            |t| (
                300.0 * t + 5.0 * (TAU * 8.0 * t).sin(),
                4.0 * (TAU * 9.0 * t).sin()
            ),
            2.0,
            125.0
        ));
        let scanning = [(0.0, 0.0), (900.0, 0.0), (0.0, 30.0), (900.0, 60.0)];
        assert!(!shakes(|t| along(&scanning, 1500.0, t), 2.0, 125.0));
    }
}
