use std::time::Instant;

use crate::motion::curve::Bezier;
use crate::motion::spring::{Spring, Token};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Channel {
    Still(f32),
    Spring {
        target: f32,
        spring: Spring,
        started: Instant,
        delay: f32,
        settles: f32,
    },
    Tween {
        from: f32,
        to: f32,
        started: Instant,
        delay: f32,
        seconds: f32,
        curve: Bezier,
    },
}

fn elapsed(started: Instant, now: Instant, delay: f32) -> f32 {
    now.saturating_duration_since(started).as_secs_f32() - delay
}

impl Channel {
    pub(crate) fn spring(from: Sampled, to: f32, token: Token, epsilon: f32, now: Instant) -> Self {
        Self::delayed_spring(from, to, token, epsilon, 0.0, now)
    }

    pub(crate) fn delayed_spring(
        from: Sampled,
        to: f32,
        token: Token,
        epsilon: f32,
        delay: f32,
        now: Instant,
    ) -> Self {
        if from.value == to && from.velocity == 0.0 {
            return Self::Still(to);
        }
        let spring = Spring::new(token, from.value - to, from.velocity);
        Self::Spring {
            target: to,
            spring,
            started: now,
            delay,
            settles: spring.settle_time(epsilon),
        }
    }

    pub(crate) fn tween(from: f32, to: f32, seconds: f32, curve: Bezier, now: Instant) -> Self {
        Self::delayed_tween(from, to, seconds, 0.0, curve, now)
    }

    pub(crate) fn delayed_tween(
        from: f32,
        to: f32,
        seconds: f32,
        delay: f32,
        curve: Bezier,
        now: Instant,
    ) -> Self {
        if from == to {
            return Self::Still(to);
        }
        Self::Tween {
            from,
            to,
            started: now,
            delay,
            seconds,
            curve,
        }
    }

    pub(crate) fn shift(&mut self, by: f32) {
        match self {
            Self::Still(value) => *value += by,
            Self::Spring { target, .. } => *target += by,
            Self::Tween { from, to, .. } => {
                *from += by;
                *to += by;
            }
        }
    }

    pub(crate) fn sample(&self, now: Instant) -> Sampled {
        match *self {
            Self::Still(value) => Sampled::at(value),
            Self::Spring {
                target,
                spring,
                started,
                delay,
                settles,
            } => {
                let seconds = elapsed(started, now, delay).max(0.0);
                if seconds >= settles {
                    return Sampled::at(target);
                }
                let (offset, velocity) = spring.at(seconds);
                Sampled {
                    value: target + offset,
                    velocity,
                }
            }
            Self::Tween {
                from,
                to,
                started,
                delay,
                seconds,
                curve,
            } => {
                let progress = (elapsed(started, now, delay) / seconds).clamp(0.0, 1.0);
                Sampled::at(from + (to - from) * curve.at(progress))
            }
        }
    }

    pub(crate) fn value(&self, now: Instant) -> f32 {
        self.sample(now).value
    }

    pub(crate) fn done(&self, now: Instant) -> bool {
        match *self {
            Self::Still(_) => true,
            Self::Spring {
                started,
                delay,
                settles,
                ..
            } => elapsed(started, now, delay) >= settles,
            Self::Tween {
                started,
                delay,
                seconds,
                ..
            } => elapsed(started, now, delay) >= seconds,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Sampled {
    pub(crate) value: f32,
    pub(crate) velocity: f32,
}

impl Sampled {
    pub(crate) fn at(value: f32) -> Self {
        Self {
            value,
            velocity: 0.0,
        }
    }
}
