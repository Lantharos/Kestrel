use std::time::Instant;

use wayland_server::backend::ObjectId;

use crate::motion::curve;
use crate::state::State;

const FADE_SECONDS: f32 = 0.167;
const GENTLE: [f32; 4] = [0.3333, 0.6667, 0.6667, 1.0];

pub(crate) struct Peek {
    by: Option<ObjectId>,
    from: f32,
    to: f32,
    started: Instant,
}

impl Peek {
    fn opacity(&self, now: Instant) -> f32 {
        let seconds = now.saturating_duration_since(self.started).as_secs_f32();
        let progress = curve::bezier(GENTLE, (seconds / FADE_SECONDS).min(1.0));
        self.from + (self.to - self.from) * progress
    }

    pub(crate) fn moving(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started).as_secs_f32() < FADE_SECONDS
    }

    pub(crate) fn settled(&self, now: Instant) -> bool {
        self.to >= 1.0 && !self.moving(now)
    }
}

impl State {
    pub(crate) fn peek(&mut self, by: ObjectId, on: bool) {
        let now = Instant::now();
        let shown = self.peek_opacity(now);
        if !on
            && self
                .motions
                .peek
                .as_ref()
                .is_none_or(|peek| peek.by.as_ref() != Some(&by))
        {
            return;
        }
        self.motions.peek = Some(Peek {
            by: on.then_some(by),
            from: shown,
            to: if on { 0.0 } else { 1.0 },
            started: now,
        });
        self.damaged = true;
    }

    pub(crate) fn peek_opacity(&self, now: Instant) -> f32 {
        self.motions
            .peek
            .as_ref()
            .map_or(1.0, |peek| peek.opacity(now))
    }
}
