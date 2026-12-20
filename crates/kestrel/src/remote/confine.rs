use kestrel_protocols::remote_input::server::kestrel_remote_input_session_v1::{
    KestrelRemoteInputSessionV1, Reason,
};
use wayland_server::Resource;
use wayland_server::backend::ObjectId;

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
            (w.visible() || (w.tandem_home.is_some() && w.mapped && !w.minimized && !w.parked))
                && !w.tandem
        }) {
            return Some(Reason::Elsewhere);
        }
        let separate = self.remote.independent(window);
        if !separate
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

        if self
            .remote
            .agent
            .connection
            .is_some_and(|token| token != confined.token)
            || self.remote.agent.target.as_ref() != Some(window)
            || separate == self.seat.borrowed.is_some()
        {
            self.clear_agent();
            if !separate {
                self.borrow_client(window);
            }
            self.remote.agent.selection = self
                .remote
                .sessions
                .iter_mut()
                .find(|s| s.resource == confined.session)
                .and_then(|s| s.clipboard.take());
            self.remote.agent.target = Some(window.clone());
            self.configure_window(window);
            self.damaged = true;
        }
        self.remote.agent.connection = Some(confined.token);
        if !self.agent_input(window, input) {
            self.clear_agent();
            return Some(Reason::Elsewhere);
        }
        None
    }
}
