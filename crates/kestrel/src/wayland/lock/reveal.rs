use kestrel_protocols::lock::server::kestrel_lock_manager_v1::{self, KestrelLockManagerV1};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::state::State;
use crate::wayland::{ClientState, unconfined};

pub(super) fn create_globals(display: &DisplayHandle) {
    display.create_global::<State, KestrelLockManagerV1, ()>(5, ());
}

impl GlobalDispatch<KestrelLockManagerV1, ()> for State {
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelLockManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let manager = data_init.init(resource, ());
        state.watch_lock(manager);
    }

    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }
}

impl Dispatch<KestrelLockManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        _: &KestrelLockManagerV1,
        request: kestrel_lock_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let shell = client
            .get_data::<ClientState>()
            .is_some_and(|data| data.trust.shell);
        match request {
            kestrel_lock_manager_v1::Request::Reveal => {
                if shell {
                    state.finish_handoff();
                }
                state.reveal_session(&client.id());
            }
            kestrel_lock_manager_v1::Request::ShowOverLock { surface } if shell => {
                state.show_over_lock(&surface.id());
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, manager: &KestrelLockManagerV1, _: &()) {
        state.unwatch_lock(manager);
    }
}
