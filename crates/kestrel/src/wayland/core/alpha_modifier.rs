use wayland_protocols::wp::alpha_modifier::v1::server::{
    wp_alpha_modifier_surface_v1::{self, WpAlphaModifierSurfaceV1},
    wp_alpha_modifier_v1::{self, WpAlphaModifierV1},
};
use wayland_server::backend::ObjectId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::state::State;

impl GlobalDispatch<WpAlphaModifierV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WpAlphaModifierV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<WpAlphaModifierV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        manager: &WpAlphaModifierV1,
        request: wp_alpha_modifier_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let wp_alpha_modifier_v1::Request::GetSurface { id, surface } = request else {
            return;
        };
        let Some(modified) = state.surfaces.get_mut(&surface.id()) else {
            data_init.init(id, surface.id());
            return;
        };
        if modified.alpha_modifier {
            manager.post_error(
                wp_alpha_modifier_v1::Error::AlreadyConstructed,
                "the surface already has an alpha modifier",
            );
            return;
        }
        modified.alpha_modifier = true;
        data_init.init(id, surface.id());
    }
}

impl Dispatch<WpAlphaModifierSurfaceV1, ObjectId> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        modifier: &WpAlphaModifierSurfaceV1,
        request: wp_alpha_modifier_surface_v1::Request,
        surface: &ObjectId,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let Some(surface) = state.surfaces.get_mut(surface) else {
            if matches!(
                request,
                wp_alpha_modifier_surface_v1::Request::SetMultiplier { .. }
            ) {
                modifier.post_error(
                    wp_alpha_modifier_surface_v1::Error::NoSurface,
                    "the surface is gone",
                );
            }
            return;
        };
        if let wp_alpha_modifier_surface_v1::Request::SetMultiplier { factor } = request {
            surface.pending.alpha = Some((f64::from(factor) / f64::from(u32::MAX)) as f32);
        }
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        _: &WpAlphaModifierSurfaceV1,
        surface: &ObjectId,
    ) {
        if let Some(surface) = state.surfaces.get_mut(surface) {
            surface.alpha_modifier = false;
            surface.pending.alpha = Some(1.0);
        }
    }
}
