use wayland_protocols::wp::pointer_warp::v1::server::wp_pointer_warp_v1::{self, WpPointerWarpV1};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::state::State;

pub(super) fn create_global(display: &DisplayHandle) {
    display.create_global::<State, WpPointerWarpV1, ()>(1, ());
}

impl GlobalDispatch<WpPointerWarpV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WpPointerWarpV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<WpPointerWarpV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &WpPointerWarpV1,
        request: wp_pointer_warp_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let wp_pointer_warp_v1::Request::WarpPointer {
            pointer,
            surface,
            x,
            y,
            ..
        } = request
        else {
            return;
        };
        if (pointer.data::<super::tandem::Agent>().is_some()
            && !state.seat.settled_on_agent(&pointer.id()))
            || state.seat.borrowed_by_agent(&pointer.id())
        {
            return;
        }
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        let surface = surface.id();
        if state.seat.pointer_focus.as_ref() != Some(&surface) || state.pointer_locked() {
            return;
        }
        let (Some(origin), Some((width, height))) = (
            state.global_origin(&surface),
            state.surfaces.get(&surface).and_then(|s| s.size()),
        ) else {
            return;
        };
        let scale = f64::from(state.surface_x11_scale(&surface));
        let local_x = (x / scale).clamp(0.0, f64::from(width.max(1)) - 1.0 / 256.0);
        let local_y = (y / scale).clamp(0.0, f64::from(height.max(1)) - 1.0 / 256.0);
        let time = state.now();
        state.pointer_moved(
            time,
            (f64::from(origin.0) + local_x, f64::from(origin.1) + local_y),
        );
    }
}
