use std::f32::consts::TAU;

const LONGEST_SETTLE: f32 = 10.0;
const SETTLE_STEP: f32 = 1.0 / 240.0;
const FRAME: f32 = 1.0 / 60.0;
const CRITICAL: f32 = 1e-6;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Token {
    pub(crate) seconds: f32,
    pub(crate) bounce: f32,
}

pub(crate) const SNAPPY: Token = Token {
    seconds: 0.25,
    bounce: 0.0,
};

pub(crate) const SMOOTH: Token = Token {
    seconds: 0.35,
    bounce: 0.0,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Spring {
    omega: f32,
    zeta: f32,
    offset: f32,
    velocity: f32,
}

impl Spring {
    pub(crate) fn new(token: Token, offset: f32, velocity: f32) -> Self {
        let zeta = if token.bounce >= 0.0 {
            1.0 - token.bounce
        } else {
            1.0 / (1.0 + token.bounce)
        };
        Self {
            omega: TAU / token.seconds,
            zeta,
            offset,
            velocity,
        }
    }

    pub(crate) fn at(self, seconds: f32) -> (f32, f32) {
        let Self {
            omega,
            zeta,
            offset: a,
            velocity: v0,
        } = self;
        if zeta < 1.0 - CRITICAL {
            let damped = omega * (1.0 - zeta * zeta).sqrt();
            let b = (v0 + zeta * omega * a) / damped;
            let decay = (-zeta * omega * seconds).exp();
            let (sin, cos) = (damped * seconds).sin_cos();
            return (
                decay * (a * cos + b * sin),
                decay
                    * ((b * damped - zeta * omega * a) * cos
                        - (a * damped + zeta * omega * b) * sin),
            );
        }
        if zeta - 1.0 < CRITICAL {
            let b = v0 + omega * a;
            let decay = (-omega * seconds).exp();
            return (
                (a + b * seconds) * decay,
                (b - omega * (a + b * seconds)) * decay,
            );
        }
        let root = omega * (zeta * zeta - 1.0).sqrt();
        let (r1, r2) = (-zeta * omega + root, -zeta * omega - root);
        let c2 = (v0 - r1 * a) / (r2 - r1);
        let c1 = a - c2;
        (
            c1 * (r1 * seconds).exp() + c2 * (r2 * seconds).exp(),
            c1 * r1 * (r1 * seconds).exp() + c2 * r2 * (r2 * seconds).exp(),
        )
    }

    pub(crate) fn settle_time(self, epsilon: f32) -> f32 {
        let mut seconds = 0.0;
        while seconds < LONGEST_SETTLE {
            if self.rests(seconds, epsilon) {
                return seconds;
            }
            seconds += SETTLE_STEP;
        }
        LONGEST_SETTLE
    }

    fn rests(self, seconds: f32, epsilon: f32) -> bool {
        let (offset, velocity) = self.at(seconds);
        if velocity.abs() * FRAME > 2.0 * epsilon {
            return false;
        }
        if self.zeta < 1.0 - CRITICAL {
            let damped = self.omega * (1.0 - self.zeta * self.zeta).sqrt();
            let b = (self.velocity + self.zeta * self.omega * self.offset) / damped;
            return (-self.zeta * self.omega * seconds).exp() * self.offset.hypot(b) < epsilon;
        }
        offset.abs() < epsilon
    }
}
