use std::time::{Duration, Instant};

use crate::motion::curve::{GENTLE, GLIDE, bezier};

const PEAK: f64 = 4.0;
const SMALLEST_PEAK: f64 = 1.5;
const LARGEST_POINTER: f64 = 128.0;
const GROW: Duration = Duration::from_millis(200);
const HOLD: Duration = Duration::from_millis(600);
const SETTLE: Duration = Duration::from_millis(400);

struct Ease {
    from: f64,
    to: f64,
    started: Instant,
    duration: Duration,
    curve: [f32; 4],
}

impl Ease {
    fn at(&self, now: Instant) -> f64 {
        let progress =
            now.saturating_duration_since(self.started).as_secs_f32() / self.duration.as_secs_f32();
        self.from + (self.to - self.from) * f64::from(bezier(self.curve, progress))
    }

    fn done(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started) >= self.duration
    }
}

pub(crate) struct Growth {
    value: f64,
    target: f64,
    ease: Option<Ease>,
    hold_until: Option<Instant>,
}

impl Default for Growth {
    fn default() -> Self {
        Self {
            value: 1.0,
            target: 1.0,
            ease: None,
            hold_until: None,
        }
    }
}

impl Growth {
    pub(crate) fn value(&self) -> f64 {
        self.value
    }

    pub(crate) fn animating(&self) -> bool {
        self.ease.is_some()
    }

    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.hold_until
    }

    pub(crate) fn enlarge(&mut self, cursor_size: u32, now: Instant, still: bool) {
        let peak = (LARGEST_POINTER / f64::from(cursor_size.max(1))).clamp(SMALLEST_PEAK, PEAK);
        if self.target != peak {
            self.ease_to(peak, GROW, GLIDE, now, still);
        }
        self.hold_until = Some(now + HOLD);
    }

    pub(crate) fn release(&mut self, now: Instant, still: bool) {
        if self.hold_until.is_some_and(|until| until <= now) {
            self.hold_until = None;
            self.ease_to(1.0, SETTLE, GENTLE, now, still);
        }
    }

    pub(crate) fn step(&mut self, now: Instant) {
        let Some(ease) = &self.ease else {
            return;
        };
        self.value = ease.at(now);
        if ease.done(now) {
            self.value = ease.to;
            self.ease = None;
        }
    }

    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    fn ease_to(
        &mut self,
        target: f64,
        duration: Duration,
        curve: [f32; 4],
        now: Instant,
        still: bool,
    ) {
        self.target = target;
        if still {
            self.value = target;
            self.ease = None;
            return;
        }
        self.ease = Some(Ease {
            from: self.value,
            to: target,
            started: now,
            duration,
            curve,
        });
    }
}
