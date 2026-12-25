use wayland_protocols::wp::viewporter::server::{wp_viewport, wp_viewporter};
use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_surface::{self, WlSurface};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::state::State;
use crate::surface::{BufferData, Pending, Role, ViewportSource};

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
        state: &mut Self,
        _: &Client,
        viewporter: &wp_viewporter::WpViewporter,
        request: wp_viewporter::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let wp_viewporter::Request::GetViewport { id, surface } = request {
            let viewport = data_init.init(id, surface.id());
            let Some(surface) = state.surfaces.get_mut(&surface.id()) else {
                return;
            };
            if surface.viewport.is_some() {
                viewporter.post_error(
                    wp_viewporter::Error::ViewportExists,
                    "the surface already has a viewport",
                );
                return;
            }
            surface.viewport = Some(viewport);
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
            surface.viewport = None;
            surface.pending.viewport_source = Some(None);
            surface.pending.viewport_destination = Some(None);
        }
    }
}

#[derive(Default)]
pub(crate) struct Committed {
    buffer: Option<(u32, u32)>,
    scale: Option<i32>,
    source: Option<ViewportSource>,
    destination: Option<(i32, i32)>,
}

impl Committed {
    fn follow(&mut self, pending: &Pending) {
        if let Some(buffer) = &pending.buffer {
            self.buffer = buffer
                .as_ref()
                .and_then(|buffer| buffer.data::<BufferData>())
                .map(BufferData::size);
        }
        self.scale = pending.scale.or(self.scale);
        self.source = pending.viewport_source.unwrap_or(self.source);
        self.destination = pending.viewport_destination.unwrap_or(self.destination);
    }
}

impl State {
    pub(crate) fn validate_size(&mut self, resource: &WlSurface) -> bool {
        let Some(surface) = self.surfaces.get_mut(&resource.id()) else {
            return true;
        };
        surface.committed.follow(&surface.pending);
        let committed = &surface.committed;
        let (Some((width, height)), None) = (committed.buffer, committed.destination) else {
            return true;
        };
        if let Some(source) = committed.source {
            let whole = source.width.fract() == 0.0 && source.height.fract() == 0.0;
            if !whole && let Some(viewport) = &surface.viewport {
                viewport.post_error(
                    wp_viewport::Error::BadSize,
                    "a source without a destination needs a whole size",
                );
            }
            return whole;
        }
        let scale = committed.scale.unwrap_or(1) as u32;
        let divides = width.is_multiple_of(scale) && height.is_multiple_of(scale);
        if divides || matches!(surface.role, Role::None | Role::Cursor) {
            return true;
        }
        resource.post_error(
            wl_surface::Error::InvalidSize,
            format!("a {width}x{height} buffer can't be divided by the scale {scale}"),
        );
        false
    }
}
