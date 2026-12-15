use kestrel_protocols::activation::server::{
    kestrel_activation_token_v1::{self, KestrelActivationTokenV1},
    kestrel_activation_v1::{self, KestrelActivationV1},
};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::state::State;
use crate::wayland::unconfined;

const REOPEN: u32 = 3;

pub(super) fn create_global(display: &DisplayHandle) {
    display.create_global::<State, KestrelActivationV1, ()>(3, ());
}

impl GlobalDispatch<KestrelActivationV1, ()> for State {
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelActivationV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let listener = data_init.init(resource, ());
        if listener.version() >= REOPEN {
            for app_id in std::mem::take(&mut state.recovery.lost) {
                listener.reopen(app_id);
            }
        }
        state.activation.launches.listen(listener);
    }

    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }
}

impl Dispatch<KestrelActivationV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &KestrelActivationV1,
        request: kestrel_activation_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let kestrel_activation_v1::Request::TokenForProcess { id, pid } = request else {
            return;
        };
        let answer = data_init.init(id, ());
        match i32::try_from(pid)
            .ok()
            .and_then(|pid| state.token_for_process(pid))
        {
            Some(token) => answer.done(token),
            None => answer.refused(),
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &KestrelActivationV1, _: &()) {
        state
            .activation
            .launches
            .listeners
            .retain(|listener| listener != resource);
    }
}

impl Dispatch<KestrelActivationTokenV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &KestrelActivationTokenV1,
        _: kestrel_activation_token_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}
