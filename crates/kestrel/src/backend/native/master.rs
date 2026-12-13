use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::time::Duration;

use rustix::time::{
    Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
    timerfd_settime,
};

use crate::Error;

const FIRST_TRY: Duration = Duration::from_millis(4);
const LONGEST_WAIT: Duration = Duration::from_millis(500);

pub(crate) struct MasterWait {
    timer: OwnedFd,
    delay: Option<Duration>,
}

impl MasterWait {
    pub(crate) fn new() -> Result<Self, Error> {
        Ok(Self {
            timer: timerfd_create(
                TimerfdClockId::Monotonic,
                TimerfdFlags::NONBLOCK | TimerfdFlags::CLOEXEC,
            )?,
            delay: None,
        })
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.timer.as_fd()
    }

    pub(crate) fn waiting(&self) -> bool {
        self.delay.is_some()
    }

    pub(crate) fn drain(&self) {
        let mut buffer = [0u8; 8];
        let _ = rustix::io::read(&self.timer, &mut buffer);
    }

    pub(crate) fn try_later(&mut self) -> Result<(), Error> {
        let delay = self
            .delay
            .map_or(FIRST_TRY, |delay| (delay * 2).min(LONGEST_WAIT));
        self.delay = Some(delay);
        self.arm(delay)
    }

    pub(crate) fn stop(&mut self) -> Result<(), Error> {
        if self.delay.take().is_some() {
            self.arm(Duration::ZERO)?;
        }
        Ok(())
    }

    fn arm(&self, delay: Duration) -> Result<(), Error> {
        let spec = Itimerspec {
            it_interval: Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            },
            it_value: Timespec::try_from(delay).expect("the wait fits a timespec"),
        };
        timerfd_settime(&self.timer, TimerfdTimerFlags::empty(), &spec)?;
        Ok(())
    }
}
