use std::os::fd::BorrowedFd;
use std::time::{Duration, Instant};

use kestrel_protocols::activation::server::kestrel_activation_v1::KestrelActivationV1;
use wayland_server::Resource;

use crate::Error;
use crate::state::State;
use crate::timer::Timer;

const GIVE_UP: Duration = Duration::from_secs(15);
const LAUNCH_EVENTS: u32 = 2;

struct Launch {
    token: String,
    app_id: String,
    started: Instant,
    workspace: u64,
}

pub(crate) struct Launches {
    pending: Vec<Launch>,
    timer: Timer,
    pub(crate) listeners: Vec<KestrelActivationV1>,
}

impl Launches {
    pub(crate) fn new() -> Result<Self, Error> {
        Ok(Self {
            pending: Vec::new(),
            timer: Timer::new()?,
            listeners: Vec::new(),
        })
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.timer.fd()
    }

    pub(crate) fn any(&self) -> bool {
        !self.pending.is_empty()
    }

    pub(crate) fn listen(&mut self, listener: KestrelActivationV1) {
        if listener.version() < LAUNCH_EVENTS {
            return;
        }
        for launch in &self.pending {
            listener.launching(launch.token.clone(), launch.app_id.clone());
        }
        self.listeners.push(listener);
    }

    fn arm(&mut self) {
        let due = self
            .pending
            .iter()
            .map(|launch| launch.started + GIVE_UP)
            .min();
        self.timer.arm(due);
    }

    fn finish(&mut self, ended: impl Fn(&Launch) -> bool) -> bool {
        let before = self.pending.len();
        let listeners = &self.listeners;
        self.pending.retain(|launch| {
            let done = ended(launch);
            if done {
                for listener in listeners {
                    listener.launched(launch.token.clone());
                }
            }
            !done
        });
        if self.pending.len() == before {
            return false;
        }
        self.arm();
        true
    }
}

fn launched_as(app_id: &str) -> String {
    app_id
        .strip_suffix(".desktop")
        .unwrap_or(app_id)
        .to_lowercase()
}

impl State {
    pub(crate) fn launch_started(&mut self, token: String, app_id: &str) {
        let launches = &mut self.activation.launches;
        for listener in &launches.listeners {
            listener.launching(token.clone(), app_id.to_owned());
        }
        launches.pending.push(Launch {
            token,
            app_id: launched_as(app_id),
            started: Instant::now(),
            workspace: self.workspaces.home(self.workspaces.active),
        });
        launches.arm();
        self.refresh_cursor();
    }

    pub(crate) fn launch_workspace(&self, app_id: &str) -> Option<u64> {
        let shown = launched_as(app_id);
        self.activation
            .launches
            .pending
            .iter()
            .find(|launch| launch.app_id == shown)
            .map(|launch| launch.workspace)
    }

    pub(crate) fn launch_token(&self, app_id: &str) -> Option<String> {
        let shown = launched_as(app_id);
        self.activation
            .launches
            .pending
            .iter()
            .find(|launch| launch.app_id == shown)
            .map(|launch| launch.token.clone())
    }

    pub(crate) fn launch_workspaces(&self) -> impl Iterator<Item = u64> + '_ {
        self.activation
            .launches
            .pending
            .iter()
            .map(|launch| launch.workspace)
    }

    pub(crate) fn launch_shown(&mut self, app_id: &str) {
        let shown = launched_as(app_id);
        if self
            .activation
            .launches
            .finish(|launch| launch.app_id == shown)
        {
            self.workspaces.dirty = true;
            self.refresh_cursor();
        }
    }

    pub(super) fn launch_used(&mut self, token: &str) {
        if self
            .activation
            .launches
            .finish(|launch| launch.token == token)
        {
            self.workspaces.dirty = true;
            self.refresh_cursor();
        }
    }

    pub(crate) fn launches_timed_out(&mut self) {
        let launches = &mut self.activation.launches;
        launches.timer.fired();
        if launches.finish(|launch| launch.started.elapsed() >= GIVE_UP) {
            self.workspaces.dirty = true;
            self.refresh_cursor();
        }
    }
}
