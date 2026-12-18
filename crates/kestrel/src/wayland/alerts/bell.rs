use wayland_protocols::xdg::system_bell::v1::server::xdg_system_bell_v1::{self, XdgSystemBellV1};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::state::State;
use crate::wayland::unconfined;

impl GlobalDispatch<XdgSystemBellV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<XdgSystemBellV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<XdgSystemBellV1, ()> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        bell: &XdgSystemBellV1,
        request: xdg_system_bell_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if state.lock.locked {
            return;
        }
        let focused = unconfined(client)
            || state
                .seat
                .keyboard_focus
                .as_ref()
                .is_some_and(|focus| focus.same_client_as(&bell.id()));
        if !focused {
            return;
        }
        if let xdg_system_bell_v1::Request::Ring { surface } = request {
            let window =
                surface.map(|surface| state.windows.root_of(&state.root_surface(&surface.id())));
            state.ring_bell(window);
        }
    }
}
