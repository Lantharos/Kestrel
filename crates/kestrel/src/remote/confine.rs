use kestrel_protocols::remote_input::server::kestrel_remote_input_session_v1::{
    KestrelRemoteInputSessionV1, Reason,
};
use wayland_server::{Resource, backend::ObjectId};

use crate::remote::Injected;
use crate::state::State;

const DROPPED_SINCE: u32 = 2;

pub(crate) struct Delivery {
    pub(crate) injected: Vec<Injected>,
    pub(crate) confined: Option<Confined>,
}

impl Delivery {
    pub(crate) fn unconfined(injected: Vec<Injected>) -> Self {
        Self {
            injected,
            confined: None,
        }
    }
}

pub(crate) struct Confined {
    pub(super) token: u64,
    pub(super) session: KestrelRemoteInputSessionV1,
    pub(super) windows: Vec<ObjectId>,
}

impl Confined {
    pub(crate) fn dropped(&self, reason: Reason) {
        if self.session.version() >= DROPPED_SINCE {
            self.session.dropped(reason);
        }
    }
}

impl State {
    pub(crate) fn deliver_agent(
        &mut self,
        confined: &Confined,
        input: &Injected,
    ) -> Option<Reason> {
        let [window] = confined.windows.as_slice() else {
            return Some(Reason::Elsewhere);
        };
        if self.lock.locked
            || !self.annotation.observing()
            || self.tandem_paused(window)
            || self.windows.exclusive_layer().is_some()
            || self
                .windows
                .popups
                .iter()
                .any(|p| p.grabbed && p.mapped && p.surface.same_client_as(window))
        {
            return Some(Reason::Elsewhere);
        }
        if !self.windows.window(window).is_some_and(|w| {
            (w.visible() || (w.tandem_home.is_some() && w.mapped && !w.parked)) && !w.tandem
        }) {
            return Some(Reason::Elsewhere);
        }
        let separate = self.remote.independent(window);
        if !separate
            && !self.seat.borrowed_by_agent(window)
            && ((self.seat.buttons != 0
                && self
                    .seat
                    .pointer_focus
                    .as_ref()
                    .is_some_and(|id| id.same_client_as(window)))
                || (!self.seat.pressed.is_empty()
                    && self
                        .seat
                        .keyboard_focus
                        .as_ref()
                        .is_some_and(|id| id.same_client_as(window))))
        {
            return Some(Reason::Held);
        }

        let switching = self
            .remote
            .agent
            .connection
            .is_some_and(|token| token != confined.token);
        if switching
            && (self.remote.agent.press.is_some()
                || self.remote.agent.drag.is_some()
                || self
                    .windows
                    .popups
                    .iter()
                    .any(|p| p.agent_grab && p.mapped && !p.dismissed)
                || self
                    .remote
                    .agent
                    .target
                    .as_ref()
                    .is_some_and(|id| id.same_client_as(window)))
        {
            return Some(Reason::Held);
        }
        if self.remote.sessions.iter().any(|s| {
            s.resource != confined.session
                && s.parked
                    .as_ref()
                    .is_some_and(|p| p.window.same_client_as(window))
        }) {
            return Some(Reason::Held);
        }
        if switching
            || self.remote.agent.target.as_ref() != Some(window)
            || separate == self.seat.borrowed.is_some()
        {
            if switching && let Some(old) = self.remote.agent.target.clone() {
                let position = self.agent_position();
                if let Some(connection) = self
                    .remote
                    .connections
                    .iter()
                    .find(|c| Some(c.token) == self.remote.agent.connection)
                    && let Some(session) = self
                        .remote
                        .sessions
                        .iter_mut()
                        .find(|s| s.resource.id() == connection.session)
                {
                    session.parked = Some(super::Parked {
                        window: old,
                        position,
                        keys: self.remote.agent.keys.take(),
                    });
                }
            }
            self.clear_agent();
            if !separate {
                self.borrow_client(window);
            }
            let Some(session) = self
                .remote
                .sessions
                .iter_mut()
                .find(|s| s.resource == confined.session)
            else {
                return Some(Reason::Elsewhere);
            };
            self.remote.agent.selection = session.clipboard.take();
            if let Some(saved) = session
                .parked
                .take()
                .filter(|saved| saved.window == *window)
            {
                self.remote.agent.keys = saved.keys;
                if let Some(position) = saved.position {
                    self.place_agent(position);
                }
            }
            self.remote.agent.target = Some(window.clone());
            self.configure_window(window);
            self.damaged = true;
        }
        self.remote.agent.connection = Some(confined.token);
        if !self.agent_input(window, input) {
            self.clear_agent();
            return Some(Reason::Elsewhere);
        }
        self.agent_activity();
        None
    }
}
