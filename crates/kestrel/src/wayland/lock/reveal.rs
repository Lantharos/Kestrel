use kestrel_protocols::lock::server::kestrel_lock_manager_v1::{self, KestrelLockManagerV1};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New};

use crate::state::State;
use crate::wayland::unconfined;

pub(super) fn create_globals(display: &DisplayHandle) {
    display.create_global::<State, KestrelLockManagerV1, ()>(1, ());
}

impl GlobalDispatch<KestrelLockManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelLockManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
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
        if let kestrel_lock_manager_v1::Request::Reveal = request {
            state.reveal_session(&client.id());
        }
    }
}
