use std::time::{Duration, Instant};

use crate::motion::channel::{Channel, Sampled};
use crate::motion::curve::{self, Bezier};
use crate::motion::spring::{self, Token};
use crate::motion::transform::{OPACITY_EPSILON, PIXEL_EPSILON, Pose, Transform, scale_epsilon};
use crate::rect::{Area, Rect};
use crate::scene::Motion;

const OPEN_SCALE: f32 = 0.94;
const OPEN_RISE: f32 = 8.0;
const DIALOG_OPEN_SCALE: f32 = 0.96;
const CLOSE_SCALE: f32 = 0.95;
const SMALLEST_SCALE: f32 = 0.04;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Ends {
    Opening,
    Shader {
        started: Instant,
        duration: Duration,
    },
    All,
    Opacity,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Animation {
    transform: Transform,
    ends: Ends,
    hides: bool,
}

impl Animation {
    pub(crate) fn opening(&self) -> bool {
        matches!(self.ends, Ends::Opening)
    }
    pub(crate) fn shader(started: Instant, duration: Duration) -> Self {
        let (scale, translation) = still();
        Self {
            transform: Transform {
                pivot: (0., 0.),
                scale,
                translation,
                opacity: Channel::Still(1.0),
            },
            ends: Ends::Shader { started, duration },
            hides: false,
        }
    }
    pub(crate) fn shader_progress(&self, now: Instant) -> Option<f32> {
        let Ends::Shader { started, duration } = self.ends else {
            return None;
        };
        Some(
            (now.saturating_duration_since(started).as_secs_f32() / duration.as_secs_f32())
                .min(1.0),
        )
    }

    pub(crate) fn finished(&self, now: Instant) -> bool {
        match self.ends {
            Ends::All | Ends::Opening => self.transform.done(now),
            Ends::Shader { started, duration } => {
                now.saturating_duration_since(started) >= duration
            }
            Ends::Opacity => self.transform.opacity.done(now),
        }
    }

    pub(crate) fn hides_after(&self) -> bool {
        self.hides
    }

    pub(crate) fn motion(&self, frame: Rect, now: Instant) -> Motion {
        self.transform.motion(frame, now)
    }

    pub(crate) fn pose(&self, frame: Rect, now: Instant) -> Pose {
        self.transform.pose(frame, now)
    }
}

pub(crate) fn placed_at(frame: Rect, target: Rect) -> Pose {
    let frame = Area::of(frame);
    let target = Area::of(target);
    let scale = (target.width / frame.width)
        .min(target.height / frame.height)
        .max(SMALLEST_SCALE);
    Pose::at(
        scale,
        (
            target.x + target.width / 2.0 - frame.width * scale / 2.0 - frame.x,
            target.y + target.height / 2.0 - frame.height * scale / 2.0 - frame.y,
        ),
        1.0,
    )
}

struct Springs {
    frame: Rect,
    token: Token,
    now: Instant,
}

impl Springs {
    fn between(&self, from: Pose, to: Pose) -> ([Channel; 2], [Channel; 2]) {
        let scale_epsilon = scale_epsilon(self.frame);
        (
            [0, 1].map(|axis| {
                Channel::spring(
                    from.scale[axis],
                    to.scale[axis].value,
                    self.token,
                    scale_epsilon,
                    self.now,
                )
            }),
            [0, 1].map(|axis| {
                Channel::spring(
                    from.position[axis],
                    to.position[axis].value,
                    self.token,
                    PIXEL_EPSILON,
                    self.now,
                )
            }),
        )
    }
}

fn fade(from: f32, to: f32, delay: f32, curve: Bezier, now: Instant) -> Channel {
    Channel::delayed_tween(from, to, curve::QUICK, delay, curve, now)
}

fn still() -> ([Channel; 2], [Channel; 2]) {
    ([Channel::Still(1.0); 2], [Channel::Still(0.0); 2])
}

pub(crate) fn open(
    frame: Rect,
    dialog: bool,
    icon: Option<Rect>,
    moves: bool,
    now: Instant,
) -> Animation {
    let opacity = fade(0.0, 1.0, 0.0, curve::DECELERATE, now);
    let springs = Springs {
        frame,
        token: spring::SNAPPY,
        now,
    };
    let transform = match icon.filter(|_| moves && !dialog) {
        Some(icon) => {
            let (scale, translation) = springs.between(placed_at(frame, icon), Pose::identity());
            Transform {
                pivot: (0.0, 0.0),
                scale,
                translation,
                opacity,
            }
        }
        None if moves => {
            let (scale, rise) = if dialog {
                (DIALOG_OPEN_SCALE, 0.0)
            } else {
                (OPEN_SCALE, OPEN_RISE)
            };
            let grow = Channel::spring(
                Sampled::at(scale),
                1.0,
                spring::SNAPPY,
                scale_epsilon(frame),
                now,
            );
            Transform {
                pivot: (0.5, 0.5),
                scale: [grow; 2],
                translation: [
                    Channel::Still(0.0),
                    Channel::spring(Sampled::at(rise), 0.0, spring::SNAPPY, PIXEL_EPSILON, now),
                ],
                opacity,
            }
        }
        None => {
            let (scale, translation) = still();
            Transform {
                pivot: (0.5, 0.5),
                scale,
                translation,
                opacity,
            }
        }
    };
    Animation {
        transform,
        ends: Ends::Opening,
        hides: false,
    }
}

pub(crate) fn close(frame: Rect, from: Pose, moves: bool, now: Instant) -> Animation {
    let springs = Springs {
        frame,
        token: spring::SNAPPY,
        now,
    };
    let to = if moves {
        let inset = (1.0 - CLOSE_SCALE) / 2.0;
        Pose::at(
            CLOSE_SCALE,
            (frame.width() as f32 * inset, frame.height() as f32 * inset),
            0.0,
        )
    } else {
        from
    };
    let (scale, translation) = springs.between(from, to);
    Animation {
        transform: Transform {
            pivot: (0.0, 0.0),
            scale,
            translation,
            opacity: fade(from.opacity.value, 0.0, 0.0, curve::LINEAR, now),
        },
        ends: Ends::Opacity,
        hides: true,
    }
}

pub(crate) fn minimize(frame: Rect, target: Option<Rect>, from: Pose, now: Instant) -> Animation {
    let springs = Springs {
        frame,
        token: spring::SMOOTH,
        now,
    };
    let (scale, translation) = match target {
        Some(target) => springs.between(from, placed_at(frame, target)),
        None => springs.between(from, from),
    };
    let delay = if target.is_some() { curve::QUICK } else { 0.0 };
    Animation {
        transform: Transform {
            pivot: (0.0, 0.0),
            scale,
            translation,
            opacity: fade(from.opacity.value, 0.0, delay, curve::DECELERATE, now),
        },
        ends: Ends::Opacity,
        hides: true,
    }
}

pub(crate) fn restore(
    frame: Rect,
    target: Option<Rect>,
    from: Option<Pose>,
    now: Instant,
) -> Animation {
    let start = from.unwrap_or_else(|| {
        let placed = target.map_or_else(Pose::identity, |target| placed_at(frame, target));
        Pose {
            opacity: Sampled::at(0.0),
            ..placed
        }
    });
    let springs = Springs {
        frame,
        token: spring::SMOOTH,
        now,
    };
    let (scale, translation) = springs.between(start, Pose::identity());
    Animation {
        transform: Transform {
            pivot: (0.0, 0.0),
            scale,
            translation,
            opacity: fade(start.opacity.value, 1.0, 0.0, curve::DECELERATE, now),
        },
        ends: Ends::All,
        hides: false,
    }
}

pub(crate) fn glide(frame: Rect, from: Pose, now: Instant) -> Animation {
    let springs = Springs {
        frame,
        token: spring::SMOOTH,
        now,
    };
    let (scale, translation) = springs.between(from, Pose::identity());
    Animation {
        transform: Transform {
            pivot: (0.0, 0.0),
            scale,
            translation,
            opacity: Channel::spring(from.opacity, 1.0, spring::SMOOTH, OPACITY_EPSILON, now),
        },
        ends: Ends::All,
        hides: false,
    }
}
