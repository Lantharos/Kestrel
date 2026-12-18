use wayland_protocols::wp::fractional_scale::v1::server::{
    wp_fractional_scale_manager_v1, wp_fractional_scale_v1,
};
use wayland_server::backend::ObjectId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::state::State;

impl GlobalDispatch<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        manager: &wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        request: wp_fractional_scale_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let wp_fractional_scale_manager_v1::Request::GetFractionalScale { id, surface } = request
        {
            let initial = state
                .output_at(state.seat.position)
                .map_or(120, |output| output.scale_120());
            let surface_id = surface.id();
            let Some(surface) = state.surfaces.get_mut(&surface_id) else {
                data_init.init(id, surface_id);
                return;
            };
            if surface.fractional_scale.is_some() {
                manager.post_error(
                    wp_fractional_scale_manager_v1::Error::FractionalScaleExists,
                    "the surface already has a fractional scale",
                );
                return;
            }
            let scale = data_init.init(id, surface_id);
            scale.preferred_scale(if surface.scale_120 == 0 {
                initial
            } else {
                surface.scale_120
            });
            surface.fractional_scale = Some(scale);
        }
    }
}

impl Dispatch<wp_fractional_scale_v1::WpFractionalScaleV1, ObjectId> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &wp_fractional_scale_v1::WpFractionalScaleV1,
        _: wp_fractional_scale_v1::Request,
        _: &ObjectId,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        _: &wp_fractional_scale_v1::WpFractionalScaleV1,
        surface: &ObjectId,
    ) {
        if let Some(surface) = state.surfaces.get_mut(surface) {
            surface.fractional_scale = None;
        }
    }
}
