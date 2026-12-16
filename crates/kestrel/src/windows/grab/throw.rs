use std::time::{Duration, Instant};

const WINDOW: Duration = Duration::from_millis(80);
const FASTEST: f64 = 2000.0;

#[derive(Default)]
pub(crate) struct Throw {
    samples: Vec<(Instant, (f64, f64))>,
}

impl Throw {
    pub(crate) fn sample(&mut self, at: Instant, position: (f64, f64)) {
        self.samples
            .retain(|(time, _)| at.saturating_duration_since(*time) <= WINDOW);
        self.samples.push((at, position));
    }

    pub(crate) fn velocity(&self, now: Instant) -> Option<(f32, f32)> {
        let &(last_time, last) = self.samples.last()?;
        if now.saturating_duration_since(last_time) > WINDOW {
            return None;
        }
        let &(first_time, first) = self.samples.first()?;
        let span = last_time
            .saturating_duration_since(first_time)
            .as_secs_f64();
        if span <= 0.0 {
            return None;
        }
        let (x, y) = ((last.0 - first.0) / span, (last.1 - first.1) / span);
        let damping = (FASTEST / x.hypot(y)).min(1.0);
        Some(((x * damping) as f32, (y * damping) as f32))
    }
}
