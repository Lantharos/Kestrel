pub(crate) mod curve;
mod ghost;
mod peek;

use std::collections::HashMap;
use std::time::Instant;

use wayland_server::backend::ObjectId;

pub(crate) use ghost::Ghost;
pub(crate) use peek::{Peek, Peeking};

use crate::rect::{Area, Rect};
use crate::scene::Motion;
use crate::state::State;

const OPEN_SCALE: f32 = 0.94;
const OPEN_RISE: f32 = 8.0;
const CLOSE_SCALE: f32 = 0.95;
const FADE_SECONDS: f32 = 0.167;
const SMALLEST_SCALE: f32 = 0.04;

#[derive(Clone, Copy, Debug)]
pub(crate) enum Kind {
    Open,
    Close,
    Minimize(Rect),
    Restore(Rect),
    Slide(i32),
}

#[derive(Clone, Copy)]
pub(crate) struct Animation {
    pub(crate) kind: Kind,
    pub(crate) started: Instant,
}

#[derive(Default)]
pub(crate) struct Motions {
    pub(crate) windows: HashMap<ObjectId, Animation>,
    pub(crate) ghosts: Vec<Ghost>,
    pub(crate) peek: Option<Peek>,
    pub(crate) now: Option<Instant>,
}

impl Animation {
    fn new(kind: Kind) -> Self {
        Self {
            kind,
            started: Instant::now(),
        }
    }

    fn progress(self, now: Instant) -> (f32, f32) {
        let seconds = now.saturating_duration_since(self.started).as_secs_f32();
        (curve::smooth(seconds), curve::fade(seconds, FADE_SECONDS))
    }

    pub(crate) fn finished(self, now: Instant) -> bool {
        let (spring, fade) = self.progress(now);
        match self.kind {
            Kind::Open => curve::settled(spring) && fade >= 1.0,
            Kind::Close => fade >= 1.0,
            Kind::Minimize(_) | Kind::Restore(_) | Kind::Slide(_) => curve::settled(spring),
        }
    }

    pub(crate) fn hides_after(self) -> bool {
        matches!(self.kind, Kind::Minimize(_) | Kind::Close)
    }

    pub(crate) fn motion(self, frame: Rect, now: Instant) -> Motion {
        let (spring, fade) = self.progress(now);
        let area = Area::of(frame);
        let center = (area.x + area.width / 2.0, area.y + area.height / 2.0);
        let toward = |target: Rect| {
            let target = Area::of(target);
            let scale = (target.width / area.width)
                .min(target.height / area.height)
                .max(SMALLEST_SCALE);
            let offset = (
                target.x + target.width / 2.0 - center.0,
                target.y + target.height / 2.0 - center.1,
            );
            (scale, offset)
        };
        let (scale, offset, opacity) = match self.kind {
            Kind::Open => (
                OPEN_SCALE + (1.0 - OPEN_SCALE) * spring,
                (0.0, OPEN_RISE * (1.0 - spring)),
                fade,
            ),
            Kind::Close => (1.0 - (1.0 - CLOSE_SCALE) * spring, (0.0, 0.0), 1.0 - fade),
            Kind::Minimize(target) => {
                let (scale, offset) = toward(target);
                (
                    1.0 + (scale - 1.0) * spring,
                    (offset.0 * spring, offset.1 * spring),
                    1.0 - curve::window(spring, 0.4, 0.95),
                )
            }
            Kind::Restore(target) => {
                let (scale, offset) = toward(target);
                let away = 1.0 - spring;
                (
                    1.0 + (scale - 1.0) * away,
                    (offset.0 * away, offset.1 * away),
                    curve::window(spring, 0.0, 0.4),
                )
            }
            Kind::Slide(by) => (1.0, (0.0, -(by as f32) * (1.0 - spring)), 1.0),
        };
        Motion {
            scale,
            origin: center,
            offset,
            opacity,
        }
    }
}

impl State {
    pub(crate) fn animate(&mut self, window: &ObjectId, kind: Kind) {
        self.motions
            .windows
            .insert(window.clone(), Animation::new(kind));
        self.damaged = true;
    }

    pub(crate) fn animating(&self) -> bool {
        !self.motions.windows.is_empty()
            || !self.motions.ghosts.is_empty()
            || self.turning().is_some()
            || self.access_animating()
            || self
                .workspaces
                .slide
                .as_ref()
                .is_some_and(|slide| !slide.tracking())
            || self.motions.now.is_some_and(|now| {
                self.tile_preview.moving(now)
                    || self.flash.flashing(now)
                    || self
                        .motions
                        .peek
                        .as_ref()
                        .is_some_and(|peek| peek.moving(now))
            })
    }

    pub(crate) fn window_motion(&self, window: &ObjectId, frame: Rect) -> Motion {
        match (self.motions.windows.get(window), self.motions.now) {
            (Some(animation), Some(now)) => animation.motion(frame, now),
            _ => Motion::default(),
        }
    }

    pub(crate) fn shows_while_hidden(&self, window: &ObjectId) -> bool {
        self.motions
            .windows
            .get(window)
            .is_some_and(|animation| animation.hides_after())
    }

    pub(crate) fn advance_motions(&mut self) {
        let now = Instant::now();
        self.motions.now = Some(now);
        self.tile_preview.advance(now);
        self.flash.advance(now);
        self.advance_slide(now);
        self.motions
            .windows
            .retain(|_, animation| !animation.finished(now));
        if self
            .motions
            .peek
            .as_ref()
            .is_some_and(|peek| peek.settled(now))
        {
            self.motions.peek = None;
        }
        let (finished, running): (Vec<Ghost>, Vec<Ghost>) =
            std::mem::take(&mut self.motions.ghosts)
                .into_iter()
                .partition(|ghost| ghost.animation.finished(now));
        self.motions.ghosts = running;
        for ghost in finished {
            ghost.forget(&mut self.renderer);
        }
    }
}
