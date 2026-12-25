use std::os::fd::BorrowedFd;
use std::time::Instant;

use crate::Error;
use crate::state::State;
use crate::timer::Timer;

pub(crate) struct Animation {
    timer: Timer,
    due: Option<Instant>,
    shape: u32,
    started: Instant,
}

impl Animation {
    pub(crate) fn new() -> Result<Self, Error> {
        Ok(Self {
            timer: Timer::new()?,
            due: None,
            shape: 0,
            started: Instant::now(),
        })
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.timer.fd()
    }

    fn wake_at(&mut self, at: Instant) {
        if self.due.is_none_or(|due| at < due) {
            self.due = Some(at);
            self.timer.arm(self.due);
        }
    }
}

impl State {
    pub(crate) fn cursor_frame(&mut self, shape: u32, scale: f64, fits: (u32, u32)) -> usize {
        let now = Instant::now();
        let animation = &mut self.cursor_animation;
        if std::mem::replace(&mut animation.shape, shape) != shape {
            animation.started = now;
        }
        let elapsed = now - animation.started;
        let Some((frame, left)) = self.cursor_theme.frame(shape, scale, fits, elapsed) else {
            return 0;
        };
        if self.display_power.on {
            animation.wake_at(now + left);
        }
        frame
    }

    pub(crate) fn cursor_frame_due(&mut self) {
        self.cursor_animation.timer.fired();
        self.cursor_animation.due = None;
        self.cursor_moved = true;
        self.track_pointers();
    }
}
