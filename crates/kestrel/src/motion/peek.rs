use std::time::Instant;

use wayland_server::backend::ObjectId;

use crate::motion::curve;
use crate::state::State;

const FADE_SECONDS: f32 = 0.167;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Peeking {
    Off,
    Fade,
    Hide,
}

pub(crate) struct Peek {
    by: Option<ObjectId>,
    from: f32,
    to: f32,
    seconds: f32,
    started: Instant,
}

impl Peek {
    fn opacity(&self, now: Instant) -> f32 {
        if !self.moving(now) {
            return self.to;
        }
        let elapsed = now.saturating_duration_since(self.started).as_secs_f32();
        let progress = curve::bezier(curve::GENTLE, elapsed / self.seconds);
        self.from + (self.to - self.from) * progress
    }

    pub(crate) fn moving(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started).as_secs_f32() < self.seconds
    }

    pub(crate) fn settled(&self, now: Instant) -> bool {
        self.to >= 1.0 && !self.moving(now)
    }
}

impl State {
    pub(crate) fn peek(&mut self, by: ObjectId, mode: Peeking) {
        let now = Instant::now();
        let shown = self.peek_opacity(now);
        let current = self.motions.peek.as_ref();
        if mode == Peeking::Off && current.is_none_or(|peek| peek.by.as_ref() != Some(&by)) {
            return;
        }
        let instant = match mode {
            Peeking::Hide => true,
            Peeking::Fade => false,
            Peeking::Off => current.is_some_and(|peek| peek.seconds == 0.0),
        };
        self.motions.peek = Some(Peek {
            by: (mode != Peeking::Off).then_some(by),
            from: shown,
            to: if mode == Peeking::Off { 1.0 } else { 0.0 },
            seconds: if instant { 0.0 } else { FADE_SECONDS },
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
