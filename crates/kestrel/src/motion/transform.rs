use std::time::Instant;

use crate::motion::channel::{Channel, Sampled};
use crate::rect::{Area, Rect};
use crate::scene::Motion;

pub(crate) const OPACITY_EPSILON: f32 = 0.5 / 255.0;
pub(crate) const PIXEL_EPSILON: f32 = 0.25;

pub(crate) fn scale_epsilon(frame: Rect) -> f32 {
    PIXEL_EPSILON / frame.width().max(frame.height()).max(1) as f32
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Transform {
    pub(crate) pivot: (f32, f32),
    pub(crate) scale: [Channel; 2],
    pub(crate) translation: [Channel; 2],
    pub(crate) opacity: Channel,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pose {
    pub(crate) scale: [Sampled; 2],
    pub(crate) position: [Sampled; 2],
    pub(crate) opacity: Sampled,
}

impl Pose {
    pub(crate) fn identity() -> Self {
        Self {
            scale: [Sampled::at(1.0); 2],
            position: [Sampled::at(0.0); 2],
            opacity: Sampled::at(1.0),
        }
    }

    pub(crate) fn at(scale: f32, position: (f32, f32), opacity: f32) -> Self {
        Self {
            scale: [Sampled::at(scale); 2],
            position: [Sampled::at(position.0), Sampled::at(position.1)],
            opacity: Sampled::at(opacity),
        }
    }

    pub(crate) fn moved(mut self, by: (f32, f32)) -> Self {
        self.position[0].value += by.0;
        self.position[1].value += by.1;
        self
    }
}

impl Transform {
    pub(crate) fn motion(&self, frame: Rect, now: Instant) -> Motion {
        let area = Area::of(frame);
        Motion {
            scale: (self.scale[0].value(now), self.scale[1].value(now)),
            origin: (
                area.x + self.pivot.0 * area.width,
                area.y + self.pivot.1 * area.height,
            ),
            offset: (
                self.translation[0].value(now),
                self.translation[1].value(now),
            ),
            opacity: self.opacity.value(now),
        }
    }

    pub(crate) fn done(&self, now: Instant) -> bool {
        self.scale
            .iter()
            .chain(&self.translation)
            .chain([&self.opacity])
            .all(|channel| channel.done(now))
    }

    pub(crate) fn pose(&self, frame: Rect, now: Instant) -> Pose {
        let size = [frame.width() as f32, frame.height() as f32];
        let pivot = [self.pivot.0, self.pivot.1];
        let scale = self.scale.map(|channel| channel.sample(now));
        let position = [0, 1].map(|axis| {
            let translation = self.translation[axis].sample(now);
            let shift = pivot[axis] * size[axis];
            Sampled {
                value: translation.value + shift * (1.0 - scale[axis].value),
                velocity: translation.velocity - shift * scale[axis].velocity,
            }
        });
        Pose {
            scale,
            position,
            opacity: self.opacity.sample(now),
        }
    }
}
