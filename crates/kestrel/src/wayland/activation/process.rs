use kestrel_protocols::activation::server::{
    kestrel_activation_token_v1::{self, KestrelActivationTokenV1},
    kestrel_activation_v1::{self, KestrelActivationV1},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New};

use crate::state::State;

pub(super) fn create_global(display: &DisplayHandle) {
    display.create_global::<State, KestrelActivationV1, ()>(1, ());
}

impl GlobalDispatch<KestrelActivationV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelActivationV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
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
