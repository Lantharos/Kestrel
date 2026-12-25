mod session;

use std::os::fd::BorrowedFd;
use std::sync::Arc;
use std::time::{Duration, Instant};

use wayland_protocols::ext::idle_notify::v1::server::ext_idle_notification_v1::ExtIdleNotificationV1;
use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use crate::Error;
use crate::follow::Followed;
use crate::health::Activity;
use crate::settings::Settings;
use crate::state::State;
use crate::surface::Role;
use crate::timer::Timer;

pub(crate) struct Notification {
    pub(crate) resource: ExtIdleNotificationV1,
    pub(crate) timeout: Duration,
    pub(crate) obeys_inhibitors: bool,
    since: Instant,
    idle: bool,
}

pub(crate) struct Idle {
    timer: Timer,
    last_input: Instant,
    pub(crate) activity: Arc<Activity>,
    delay: Option<Duration>,
    since: Instant,
    notifications: Vec<Notification>,
    pub(crate) inhibitors: Vec<(ObjectId, ObjectId)>,
    session: Followed<bool>,
    session_inhibited: bool,
}

impl Idle {
    pub(crate) fn new(settings: &Settings) -> Result<Self, Error> {
        let now = Instant::now();
        let mut idle = Self {
            timer: Timer::new()?,
            last_input: now,
            activity: Arc::new(Activity::new(now)),
            delay: None,
            since: now,
            notifications: Vec::new(),
            inhibitors: Vec::new(),
            session: session::follow()?,
            session_inhibited: false,
        };
        idle.configure(settings);
        Ok(idle)
    }

    pub(crate) fn configure(&mut self, settings: &Settings) {
        let delay = settings
            .get::<u32>("org.gnome.desktop.session", "idle-delay")
            .filter(|seconds| *seconds > 0)
            .map(|seconds| Duration::from_secs(u64::from(seconds)));
        if delay != self.delay {
            self.delay = delay;
            self.activity.set_idle(false);
            if let Some(delay) = delay {
                self.arm(self.since.max(self.last_input) + delay);
            }
        }
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.timer.fd()
    }

    pub(crate) fn session_fd(&self) -> BorrowedFd<'_> {
        self.session.fd()
    }

    fn session_changed(&mut self) {
        let Some(inhibited) = self.session.latest() else {
            return;
        };
        let lifted = self.session_inhibited && !inhibited;
        self.session_inhibited = inhibited;
        if lifted {
            self.restart_inhibitable();
        }
    }

    fn restart_inhibitable(&mut self) {
        let now = Instant::now();
        self.since = now;
        let mut earliest = self
            .delay
            .filter(|_| !self.activity.idle())
            .map(|delay| now + delay);
        for notification in self
            .notifications
            .iter_mut()
            .filter(|n| n.obeys_inhibitors && !n.idle)
        {
            notification.since = now;
            let deadline = now + notification.timeout;
            earliest = Some(earliest.map_or(deadline, |at| at.min(deadline)));
        }
        if let Some(deadline) = earliest {
            self.arm(deadline);
        }
    }

    pub(crate) fn add(
        &mut self,
        resource: ExtIdleNotificationV1,
        timeout: Duration,
        obeys_inhibitors: bool,
    ) {
        let since = Instant::now();
        self.notifications.push(Notification {
            resource,
            timeout,
            obeys_inhibitors,
            since,
            idle: false,
        });
        self.arm(since + timeout);
    }

    pub(crate) fn remove(&mut self, id: &ObjectId) {
        self.notifications
            .retain(|notification| notification.resource.id() != *id);
    }

    pub(crate) fn effects_resting(&self) -> bool {
        self.last_input.elapsed() >= Duration::from_secs(30)
    }

    pub(crate) fn input(&mut self) {
        let now = Instant::now();
        self.last_input = now;
        self.activity.input(now);
        if self.activity.idle() {
            self.activity.set_idle(false);
            if let Some(delay) = self.delay {
                self.arm(now + delay);
            }
        }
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

    fn expire(&mut self, inhibited: bool) {
        self.timer.fired();
        let now = Instant::now();
        let mut earliest = None::<Instant>;
        if let Some(delay) = self.delay
            && !self.activity.idle()
        {
            if inhibited {
                self.since = now;
            }
            let deadline = self.since.max(self.last_input) + delay;
            if deadline <= now {
                self.activity.set_idle(true);
            } else {
                earliest = Some(deadline);
            }
        }
        for notification in self.notifications.iter_mut().filter(|n| !n.idle) {
            if inhibited && notification.obeys_inhibitors {
                notification.since = now;
            }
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
        if self.timer.armed().is_none_or(|armed| deadline < armed) {
            self.timer.arm(Some(deadline));
        }
    }
}

impl State {
    pub(crate) fn idle_timer_fired(&mut self) {
        let inhibited = self.idle_inhibited();
        self.idle.expire(inhibited);
    }

    pub(crate) fn session_inhibitors_changed(&mut self) {
        self.idle.session_changed();
    }

    pub(crate) fn remove_idle_inhibitor(&mut self, inhibitor: &ObjectId) {
        let Some(index) = self
            .idle
            .inhibitors
            .iter()
            .position(|(id, _)| id == inhibitor)
        else {
            return;
        };
        let (_, surface) = self.idle.inhibitors.remove(index);
        if !self.surfaces.contains_key(&surface) || self.surface_shown(&surface) {
            self.idle.restart_inhibitable();
        }
    }

    fn idle_inhibited(&self) -> bool {
        self.idle.session_inhibited
            || self
                .idle
                .inhibitors
                .iter()
                .any(|(_, surface)| self.surface_shown(surface))
    }

    fn surface_shown(&self, id: &ObjectId) -> bool {
        let mut id = id.clone();
        while let Some(parent) = self
            .surfaces
            .get(&id)
            .and_then(|surface| surface.subsurface.as_ref())
            .map(|subsurface| subsurface.parent.clone())
        {
            id = parent;
        }
        let Some(surface) = self.surfaces.get(&id) else {
            return false;
        };
        if self.lock.locked {
            return self.lock.surface(&id).is_some_and(|surface| surface.mapped)
                || self.over_lock().any(|layer| layer.surface == id);
        }
        match surface.role {
            Role::Toplevel => self.windows.window(&id).is_some_and(|w| w.visible()),
            Role::Layer => self
                .windows
                .layers
                .iter()
                .any(|layer| layer.surface == id && layer.mapped && !layer.closed),
            _ => false,
        }
    }
}
