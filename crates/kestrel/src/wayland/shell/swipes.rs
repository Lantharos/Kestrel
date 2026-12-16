use kestrel_protocols::swipes::server::{
    kestrel_swipe_manager_v1::{self, Axis, KestrelSwipeManagerV1},
    kestrel_swipe_v1::{self, KestrelSwipeV1},
};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, WEnum};

use crate::seat::ShellSwipe;
use crate::state::State;
use crate::wayland::unconfined;

pub(super) fn create_global(display: &DisplayHandle) {
    display.create_global::<State, KestrelSwipeManagerV1, ()>(1, ());
}

impl GlobalDispatch<KestrelSwipeManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelSwipeManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }
}

impl Dispatch<KestrelSwipeManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &KestrelSwipeManagerV1,
        request: kestrel_swipe_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let kestrel_swipe_manager_v1::Request::GetSwipe { id, fingers, axis } = request else {
            return;
        };
        let resource = data_init.init(id, ());
        state.seat.gestures.shell.push(ShellSwipe {
            resource,
            fingers,
            vertical: matches!(axis, WEnum::Value(Axis::Vertical)),
        });
    }
}

impl Dispatch<KestrelSwipeV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &KestrelSwipeV1,
        _: kestrel_swipe_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &KestrelSwipeV1, _: &()) {
        state.forget_shell_swipe(resource);
    }
}
