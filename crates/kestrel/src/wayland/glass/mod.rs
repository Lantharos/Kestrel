mod material;

use wayland_protocols::ext::background_effect::v1::server::{
    ext_background_effect_manager_v1::{self, ExtBackgroundEffectManagerV1},
    ext_background_effect_surface_v1::{self, ExtBackgroundEffectSurfaceV1},
};
use wayland_server::backend::ObjectId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use kestrel_protocols::glass::server::kestrel_glass_manager_v1::KestrelGlassManagerV1;

pub(crate) use material::Glass;

use crate::state::State;
use crate::wayland::core::compositor::region_snapshot;

pub(crate) fn create_globals(display: &DisplayHandle) {
    display.create_global::<State, ExtBackgroundEffectManagerV1, ()>(1, ());
    display.create_global::<State, KestrelGlassManagerV1, ()>(1, ());
}

impl GlobalDispatch<ExtBackgroundEffectManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ExtBackgroundEffectManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let manager = data_init.init(resource, ());
        manager.capabilities(ext_background_effect_manager_v1::Capability::Blur);
    }
}

impl Dispatch<ExtBackgroundEffectManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        manager: &ExtBackgroundEffectManagerV1,
        request: ext_background_effect_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let ext_background_effect_manager_v1::Request::GetBackgroundEffect { id, surface } =
            request
        {
            let Some(known) = state.surfaces.get_mut(&surface.id()) else {
                data_init.init(id, surface.id());
                return;
            };
            if known.effect {
                manager.post_error(
                    ext_background_effect_manager_v1::Error::BackgroundEffectExists,
                    "the surface already has a background effect",
                );
                return;
            }
            known.effect = true;
            data_init.init(id, surface.id());
        }
    }
}

impl Dispatch<ExtBackgroundEffectSurfaceV1, ObjectId> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        effect: &ExtBackgroundEffectSurfaceV1,
        request: ext_background_effect_surface_v1::Request,
        surface: &ObjectId,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let Some(surface) = state.surfaces.get_mut(surface) else {
            if matches!(
                request,
                ext_background_effect_surface_v1::Request::SetBlurRegion { .. }
            ) {
                effect.post_error(
                    ext_background_effect_surface_v1::Error::SurfaceDestroyed,
                    "the surface is gone",
                );
            }
            return;
        };
        if let ext_background_effect_surface_v1::Request::SetBlurRegion { region } = request {
            surface.pending.blur = Some(region.as_ref().map(region_snapshot));
        }
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        _: &ExtBackgroundEffectSurfaceV1,
        surface: &ObjectId,
    ) {
        if let Some(surface) = state.surfaces.get_mut(surface) {
            surface.pending.blur = Some(None);
            surface.effect = false;
        }
    }
}
