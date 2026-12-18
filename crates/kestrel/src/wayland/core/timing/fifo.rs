use wayland_protocols::wp::fifo::v1::server::{
    wp_fifo_manager_v1::{self, WpFifoManagerV1},
    wp_fifo_v1::{self, WpFifoV1},
};
use wayland_server::backend::{ClientId, ObjectId};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::state::State;

impl GlobalDispatch<WpFifoManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WpFifoManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<WpFifoManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        manager: &WpFifoManagerV1,
        request: wp_fifo_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let wp_fifo_manager_v1::Request::GetFifo { id, surface } = request else {
            return;
        };
        let Some(known) = state.surfaces.get_mut(&surface.id()) else {
            data_init.init(id, surface.id());
            return;
        };
        if known.timing.fifo {
            manager.post_error(
                wp_fifo_manager_v1::Error::AlreadyExists,
                "the surface already has a fifo",
            );
            return;
        }
        known.timing.fifo = true;
        data_init.init(id, surface.id());
    }
}

impl Dispatch<WpFifoV1, ObjectId> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        fifo: &WpFifoV1,
        request: wp_fifo_v1::Request,
        surface: &ObjectId,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let Some(surface) = state.surfaces.get_mut(surface) else {
            if !matches!(request, wp_fifo_v1::Request::Destroy) {
                fifo.post_error(
                    wp_fifo_v1::Error::SurfaceDestroyed,
                    "the surface was destroyed",
                );
            }
            return;
        };
        match request {
            wp_fifo_v1::Request::SetBarrier => surface.pending.timing.barrier = true,
            wp_fifo_v1::Request::WaitBarrier => surface.pending.timing.wait = true,
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, _: &WpFifoV1, surface: &ObjectId) {
        if let Some(surface) = state.surfaces.get_mut(surface) {
            surface.timing.fifo = false;
        }
    }
}
