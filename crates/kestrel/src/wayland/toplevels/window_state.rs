use kestrel_protocols::window::server::{
    kestrel_window_manager_v1::{self, KestrelWindowManagerV1},
    kestrel_window_state_v1::{self, KestrelWindowStateV1},
};
use wayland_server::backend::{ClientId, ObjectId};
use wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use crate::remote::AgentUse;
use crate::state::State;
use crate::wayland::unconfined;
use crate::windows::Placement;

impl State {
    fn place_window(&mut self, id: &ObjectId, change: impl FnOnce(&mut Placement)) {
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        let before = window.placement.unwrap_or_default();
        let mut after = before;
        change(&mut after);
        window.placement = window.placement.map(|_| after);
        let mapped = window.mapped;
        if before.skip_window_list != after.skip_window_list && mapped {
            if after.skip_window_list {
                self.unlist_window(id);
            } else {
                self.list_window(id);
            }
        }
        if before.keep_above != after.keep_above {
            self.set_always_on_top(id, after.keep_above);
        }
    }

    fn set_agent_use(&mut self, id: &ObjectId, agent_use: Option<AgentUse>) {
        if let Some(window) = self.windows.window_mut(id) {
            window.agent_use = agent_use;
            self.damaged = true;
        }
    }
}

impl GlobalDispatch<KestrelWindowManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelWindowManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }
}

impl Dispatch<KestrelWindowManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        manager: &KestrelWindowManagerV1,
        request: kestrel_window_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use kestrel_window_manager_v1::Request;
        let (id, toplevel) = match request {
            Request::HandleParentPress { popup } => {
                let surface = popup
                    .data::<ObjectId>()
                    .expect("every popup knows its surface");
                if let Some(popup) = state.windows.popup_mut(surface) {
                    popup.handles_parent_press = true;
                }
                return;
            }
            Request::YieldGrab { popup, yielding } => {
                let surface = popup
                    .data::<ObjectId>()
                    .expect("every popup knows its surface");
                state.yield_popup(surface, yielding != 0);
                return;
            }
            Request::GetWindowState { id, toplevel } => (id, toplevel),
            _ => return,
        };
        let surface = toplevel
            .data::<ObjectId>()
            .cloned()
            .expect("every toplevel knows its surface");
        data_init.init(id, surface.clone());
        let Some(window) = state.windows.window_mut(&surface) else {
            return;
        };
        if window.placement.is_some() {
            manager.post_error(
                kestrel_window_manager_v1::Error::AlreadyRequested,
                "the toplevel already has a window state object",
            );
            return;
        }
        window.placement = Some(Placement::default());
    }
}

impl Dispatch<KestrelWindowStateV1, ObjectId> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &KestrelWindowStateV1,
        request: kestrel_window_state_v1::Request,
        surface: &ObjectId,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        match request {
            kestrel_window_state_v1::Request::SetSkipWindowList => {
                state.place_window(surface, |placement| placement.skip_window_list = true)
            }
            kestrel_window_state_v1::Request::UnsetSkipWindowList => {
                state.place_window(surface, |placement| placement.skip_window_list = false)
            }
            kestrel_window_state_v1::Request::SetKeepAbove => {
                state.place_window(surface, |placement| placement.keep_above = true)
            }
            kestrel_window_state_v1::Request::UnsetKeepAbove => {
                state.place_window(surface, |placement| placement.keep_above = false)
            }
            kestrel_window_state_v1::Request::SetAgentUse {
                usage: WEnum::Value(agent_use),
            } => state.set_agent_use(
                surface,
                match agent_use {
                    kestrel_window_state_v1::AgentUse::Using => Some(AgentUse::Using),
                    kestrel_window_state_v1::AgentUse::Paused => Some(AgentUse::Paused),
                    _ => None,
                },
            ),
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, _: &KestrelWindowStateV1, surface: &ObjectId) {
        state.place_window(surface, |placement| *placement = Placement::default());
        state.set_agent_use(surface, None);
        if let Some(window) = state.windows.window_mut(surface) {
            window.placement = None;
        }
    }
}
