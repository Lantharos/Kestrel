use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::time::{Duration, Instant};

use rustix::time::{
    ClockId, Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, clock_gettime,
    timerfd_create, timerfd_settime,
};

use crate::Error;

const SOON: Duration = Duration::from_nanos(1);

pub(crate) fn monotonic() -> Duration {
    let time = clock_gettime(ClockId::Monotonic);
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}

pub(crate) struct Timer {
    fd: OwnedFd,
    armed: Option<Instant>,
}

impl Timer {
    pub(crate) fn new() -> Result<Self, Error> {
        Ok(Self {
            fd: timerfd_create(
                TimerfdClockId::Monotonic,
                TimerfdFlags::NONBLOCK | TimerfdFlags::CLOEXEC,
            )?,
            armed: None,
        })
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }

    pub(crate) fn armed(&self) -> Option<Instant> {
        self.armed
    }

    pub(crate) fn arm(&mut self, at: Option<Instant>) {
        if self.armed == at {
            return;
        }
        self.armed = at;
        let after = at.map_or(Duration::ZERO, |at| {
            at.saturating_duration_since(Instant::now()).max(SOON)
        });
        self.set(after, Duration::ZERO);
    }

    pub(crate) fn arm_repeating(&mut self, delay: Duration, interval: Duration) {
        self.armed = Some(Instant::now() + delay);
        self.set(delay, interval);
    }

    fn set(&self, after: Duration, interval: Duration) {
        let spec = Itimerspec {
            it_interval: Timespec::try_from(interval).expect("intervals fit a timespec"),
            it_value: Timespec::try_from(after).expect("deadlines fit a timespec"),
        };
        timerfd_settime(&self.fd, TimerfdTimerFlags::empty(), &spec)
            .expect("a timer can always be armed");
    }

    pub(crate) fn arm_once(&mut self, after: Duration) {
        if self.armed.is_none() {
            self.arm(Some(Instant::now() + after));
        }
    }

    pub(crate) fn drain(&self) {
        let mut buffer = [0u8; 8];
        let _ = rustix::io::read(&self.fd, &mut buffer);
    }

    pub(crate) fn fired(&mut self) {
        self.drain();
        self.armed = None;
    }
}
