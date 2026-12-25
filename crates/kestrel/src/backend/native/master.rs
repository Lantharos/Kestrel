use std::os::fd::BorrowedFd;
use std::time::{Duration, Instant};

use crate::Error;
use crate::timer::Timer;

const FIRST_TRY: Duration = Duration::from_millis(4);
const LONGEST_WAIT: Duration = Duration::from_millis(500);

pub(crate) struct MasterWait {
    timer: Timer,
    delay: Option<Duration>,
}

impl MasterWait {
    pub(crate) fn new() -> Result<Self, Error> {
        Ok(Self {
            timer: Timer::new()?,
            delay: None,
        })
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.timer.fd()
    }

    pub(crate) fn waiting(&self) -> bool {
        self.delay.is_some()
    }

    pub(crate) fn drain(&mut self) {
        self.timer.fired();
    }

    pub(crate) fn try_later(&mut self) {
        let delay = self
            .delay
            .map_or(FIRST_TRY, |delay| (delay * 2).min(LONGEST_WAIT));
        self.delay = Some(delay);
        self.timer.arm(Some(Instant::now() + delay));
    }

    pub(crate) fn stop(&mut self) {
        if self.delay.take().is_some() {
            self.timer.arm(None);
        }
    }
}
