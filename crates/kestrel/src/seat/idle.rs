use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::time::{Duration, Instant};

use rustix::time::{
    Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
    timerfd_settime,
};
use wayland_protocols::ext::idle_notify::v1::server::ext_idle_notification_v1::ExtIdleNotificationV1;
use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use crate::Error;
use crate::state::State;

pub(crate) struct Notification {
    pub(crate) resource: ExtIdleNotificationV1,
    pub(crate) timeout: Duration,
    since: Instant,
    idle: bool,
}

pub(crate) struct Idle {
    timer: OwnedFd,
    armed: Option<Instant>,
    last_input: Instant,
    notifications: Vec<Notification>,
}

impl Idle {
    pub(crate) fn new() -> Result<Self, Error> {
        Ok(Self {
            timer: timerfd_create(
                TimerfdClockId::Monotonic,
                TimerfdFlags::NONBLOCK | TimerfdFlags::CLOEXEC,
            )?,
            armed: None,
            last_input: Instant::now(),
            notifications: Vec::new(),
        })
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.timer.as_fd()
    }

    pub(crate) fn add(&mut self, resource: ExtIdleNotificationV1, timeout: Duration) {
        let since = Instant::now();
        self.notifications.push(Notification {
            resource,
            timeout,
            since,
            idle: false,
        });
        self.arm(since + timeout);
    }

    pub(crate) fn remove(&mut self, id: &ObjectId) {
        self.notifications
            .retain(|notification| notification.resource.id() != *id);
    }

    pub(crate) fn input(&mut self) {
        let now = Instant::now();
        self.last_input = now;
        let mut earliest = None::<Instant>;
        for notification in self.notifications.iter_mut().filter(|n| n.idle) {
            notification.resource.resumed();
            notification.idle = false;
            notification.since = now;
            let deadline = now + notification.timeout;
            earliest = Some(earliest.map_or(deadline, |at| at.min(deadline)));
        }
        if let Some(deadline) = earliest {
            self.arm(deadline);
        }
    }

    fn expire(&mut self) {
        let mut buffer = [0u8; 8];
        let _ = rustix::io::read(&self.timer, &mut buffer);
        self.armed = None;
        let now = Instant::now();
        let mut earliest = None::<Instant>;
        for notification in self.notifications.iter_mut().filter(|n| !n.idle) {
            let deadline = notification.since.max(self.last_input) + notification.timeout;
            if deadline <= now {
                notification.resource.idled();
                notification.idle = true;
            } else {
                earliest = Some(earliest.map_or(deadline, |at| at.min(deadline)));
            }
        }
        if let Some(deadline) = earliest {
            self.arm(deadline);
        }
    }

    fn arm(&mut self, deadline: Instant) {
        if self.armed.is_some_and(|armed| armed <= deadline) {
            return;
        }
        self.armed = Some(deadline);
        let wait = deadline
            .saturating_duration_since(Instant::now())
            .max(Duration::from_nanos(1));
        let spec = Itimerspec {
            it_interval: Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            },
            it_value: Timespec::try_from(wait).expect("idle timeouts fit a timespec"),
        };
        timerfd_settime(&self.timer, TimerfdTimerFlags::empty(), &spec)
            .expect("an idle timer can always be armed");
    }
}

impl State {
    pub(crate) fn idle_timer_fired(&mut self) {
        self.idle.expire();
    }
}
