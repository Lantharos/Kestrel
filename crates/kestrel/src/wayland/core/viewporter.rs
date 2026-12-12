use wayland_protocols::wp::viewporter::server::{wp_viewport, wp_viewporter};
use wayland_server::backend::ObjectId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::state::State;
use crate::surface::ViewportSource;

impl GlobalDispatch<wp_viewporter::WpViewporter, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<wp_viewporter::WpViewporter>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<wp_viewporter::WpViewporter, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &wp_viewporter::WpViewporter,
        request: wp_viewporter::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let wp_viewporter::Request::GetViewport { id, surface } = request {
            data_init.init(id, surface.id());
        }
    }
}

impl Dispatch<wp_viewport::WpViewport, ObjectId> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        viewport: &wp_viewport::WpViewport,
        request: wp_viewport::Request,
        surface: &ObjectId,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let Some(surface) = state.surfaces.get_mut(surface) else {
            viewport.post_error(wp_viewport::Error::NoSurface, "the surface is gone");
            return;
        };
        match request {
            wp_viewport::Request::SetSource {
                x,
                y,
                width,
                height,
            } => {
                let unset = [x, y, width, height] == [-1.0; 4];
                if !unset && (x < 0.0 || y < 0.0 || width <= 0.0 || height <= 0.0) {
                    viewport.post_error(wp_viewport::Error::BadValue, "invalid source rectangle");
                    return;
                }
                surface.pending.viewport_source = Some((!unset).then_some(ViewportSource {
                    x,
                    y,
                    width,
                    height,
                }));
            }
            wp_viewport::Request::SetDestination { width, height } => {
                let unset = (width, height) == (-1, -1);
                if !unset && (width <= 0 || height <= 0) {
                    viewport.post_error(wp_viewport::Error::BadValue, "invalid destination size");
                    return;
                }
                surface.pending.viewport_destination = Some((!unset).then_some((width, height)));
            }
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        _: &wp_viewport::WpViewport,
        surface: &ObjectId,
    ) {
        if let Some(surface) = state.surfaces.get_mut(surface) {
            surface.pending.viewport_source = Some(None);
            surface.pending.viewport_destination = Some(None);
        }
    }
}
