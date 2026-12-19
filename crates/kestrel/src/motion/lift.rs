use std::time::Instant;

use wayland_server::backend::ObjectId;

use crate::motion::channel::{Channel, Sampled};
use crate::motion::spring;
use crate::rect::{Area, Rect};
use crate::scene::Motion;
use crate::settings::Animations;
use crate::state::State;

const GROW_PIXELS: f32 = 14.0;
const MIN_GROW: f32 = 0.015;
const MAX_GROW: f32 = 0.025;
const VERTICAL_PIVOT: f32 = 0.55;
const LIFT_EPSILON: f32 = 1e-3;

pub(crate) struct DragLift {
    lifted: bool,
    pivot: (f32, f32),
    channel: Channel,
}

impl State {
    pub(crate) fn set_drag_lift(
        &mut self,
        id: &ObjectId,
        lifted: bool,
        pointer: Option<(f64, f64)>,
    ) {
        if self.animations == Animations::Off {
            self.motions.lifts.remove(id);
            return;
        }
        let now = Instant::now();
        let current = self.motions.lifts.get(id);
        if current.is_some_and(|lift| lift.lifted == lifted) || (current.is_none() && !lifted) {
            return;
        }
        let from = current.map_or(Sampled::at(0.0), |lift| lift.channel.sample(now));
        let pivot = if lifted {
            let x = pointer
                .zip(self.window_frame(id))
                .filter(|(_, frame)| frame.width() > 0)
                .map_or(0.5, |((pointer_x, _), frame)| {
                    ((pointer_x as f32 - frame.x0 as f32) / frame.width() as f32).clamp(0.0, 1.0)
                });
            (x, VERTICAL_PIVOT)
        } else {
            current.map_or((0.5, VERTICAL_PIVOT), |lift| lift.pivot)
        };
        let to = if lifted { 1.0 } else { 0.0 };
        let channel = Channel::spring(from, to, spring::SNAPPY, LIFT_EPSILON, now);
        self.motions.lifts.insert(
            id.clone(),
            DragLift {
                lifted,
                pivot,
                channel,
            },
        );
        self.damaged = true;
    }

    pub(crate) fn clear_drag_lifts(&mut self) {
        if !self.motions.lifts.is_empty() {
            self.motions.lifts.clear();
            self.damaged = true;
        }
    }

    pub(crate) fn drag_lift_of(&self, window: &ObjectId) -> f32 {
        match (self.motions.lifts.get(window), self.motions.now) {
            (Some(lift), Some(now)) => lift.channel.value(now).clamp(0.0, 1.0),
            _ => 0.0,
        }
    }

    pub(crate) fn apply_drag_lift(&self, window: &ObjectId, frame: Rect, base: Motion) -> Motion {
        if self.animations != Animations::Full {
            return base;
        }
        let (Some(lift), Some(now)) = (self.motions.lifts.get(window), self.motions.now) else {
            return base;
        };
        let progress = lift.channel.value(now);
        if progress == 0.0 {
            return base;
        }
        let longest = frame.width().max(frame.height()).max(1) as f32;
        let grow = (GROW_PIXELS / longest).clamp(MIN_GROW, MAX_GROW);
        let scale = 1.0 + grow * progress;
        let area = Area::of(frame);
        let pivot = (
            area.x + lift.pivot.0 * area.width,
            area.y + lift.pivot.1 * area.height,
        );
        Motion {
            scale: (base.scale.0 * scale, base.scale.1 * scale),
            origin: base.origin,
            offset: (
                (base.origin.0 - pivot.0) * (scale - 1.0) + base.offset.0 * scale,
                (base.origin.1 - pivot.1) * (scale - 1.0) + base.offset.1 * scale,
            ),
            opacity: base.opacity,
        }
    }

    pub(super) fn advance_lifts(&mut self, now: Instant) {
        self.motions
            .lifts
            .retain(|_, lift| lift.lifted || !lift.channel.done(now));
    }

    pub(crate) fn lifts_moving(&self, now: Instant) -> bool {
        self.motions
            .lifts
            .values()
            .any(|lift| !lift.channel.done(now))
    }
}
