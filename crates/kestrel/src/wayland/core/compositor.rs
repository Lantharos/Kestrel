use std::sync::Mutex;

use wayland_server::protocol::{wl_callback, wl_compositor, wl_region, wl_surface};
use wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use crate::rect::Rect;
use crate::state::State;
use crate::surface::{Region, Surface};
use crate::wayland::ClientState;

pub(crate) const VERSION: u32 = 6;

impl GlobalDispatch<wl_compositor::WlCompositor, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<wl_compositor::WlCompositor>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<wl_compositor::WlCompositor, ()> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        _: &wl_compositor::WlCompositor,
        request: wl_compositor::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_compositor::Request::CreateSurface { id } => {
                let surface = data_init.init(id, ());
                let xwayland = client
                    .get_data::<ClientState>()
                    .is_some_and(|data| data.xwayland);
                state
                    .surfaces
                    .insert(surface.id(), Surface::new(surface, xwayland));
            }
            wl_compositor::Request::CreateRegion { id } => {
                data_init.init(id, Mutex::new(Region::default()));
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_region::WlRegion, Mutex<Region>> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &wl_region::WlRegion,
        request: wl_region::Request,
        region: &Mutex<Region>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let mut region = region.lock().expect("region locks are never poisoned");
        match request {
            wl_region::Request::Add {
                x,
                y,
                width,
                height,
            } => region.add(Rect::new(x, y, width, height)),
            wl_region::Request::Subtract {
                x,
                y,
                width,
                height,
            } => region.subtract(Rect::new(x, y, width, height)),
            _ => {}
        }
    }
}

pub(crate) fn region_snapshot(region: &wl_region::WlRegion) -> Region {
    region
        .data::<Mutex<Region>>()
        .map(|region| {
            region
                .lock()
                .expect("region locks are never poisoned")
                .clone()
        })
        .unwrap_or_default()
}

impl Dispatch<wl_surface::WlSurface, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &wl_surface::WlSurface,
        request: wl_surface::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let id = resource.id();
        if let wl_surface::Request::Commit = request {
            if state.validate_sync(resource) && state.validate_size(resource) {
                state.commit(&id);
            }
            return;
        }
        let Some(surface) = state.surfaces.get_mut(&id) else {
            return;
        };
        let pending = &mut surface.pending;
        match request {
            wl_surface::Request::Attach { buffer, x, y } => {
                if (x, y) != (0, 0) && resource.version() >= 5 {
                    resource.post_error(
                        wl_surface::Error::InvalidOffset,
                        "attach offsets moved to wl_surface.offset",
                    );
                    return;
                }
                pending.buffer = Some(buffer);
                pending.offset.0 = pending.offset.0.saturating_add(x);
                pending.offset.1 = pending.offset.1.saturating_add(y);
            }
            wl_surface::Request::Damage {
                x,
                y,
                width,
                height,
            } => {
                if pending.damage.len() < 128 {
                    pending.damage.push(client_damage(x, y, width, height));
                }
            }
            wl_surface::Request::DamageBuffer {
                x,
                y,
                width,
                height,
            } => {
                if pending.buffer_damage.len() < 128 {
                    pending
                        .buffer_damage
                        .push(client_damage(x, y, width, height));
                }
            }
            wl_surface::Request::Frame { callback } => {
                let callback = data_init.init(callback, ());
                pending.callbacks.push(callback);
            }
            wl_surface::Request::SetInputRegion { region } => {
                pending.input = Some(region.as_ref().map(region_snapshot));
            }
            wl_surface::Request::SetOpaqueRegion { region } => {
                pending.opaque = Some(region.as_ref().map(region_snapshot));
            }
            wl_surface::Request::SetBufferScale { scale } => {
                if !(1..=16).contains(&scale) {
                    resource.post_error(
                        wl_surface::Error::InvalidScale,
                        "buffer scales must be between 1 and 16",
                    );
                    return;
                }
                pending.scale = Some(scale);
            }
            wl_surface::Request::SetBufferTransform { transform } => match transform {
                WEnum::Value(transform) => pending.transform = Some(transform),
                WEnum::Unknown(_) => resource.post_error(
                    wl_surface::Error::InvalidTransform,
                    "unknown buffer transform",
                ),
            },
            wl_surface::Request::Offset { x, y } => {
                pending.offset.0 = pending.offset.0.saturating_add(x);
                pending.offset.1 = pending.offset.1.saturating_add(y);
            }
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        resource: &wl_surface::WlSurface,
        _: &(),
    ) {
        state.destroy_surface(&resource.id());
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &wl_callback::WlCallback,
        _: wl_callback::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

fn client_damage(x: i32, y: i32, width: i32, height: i32) -> Rect {
    Rect::new(x, y, width, height).intersect(Rect::new(0, 0, i32::MAX / 4, i32::MAX / 4))
}
