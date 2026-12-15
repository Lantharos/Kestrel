use wayland_protocols_wlr::layer_shell::v1::server::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};
use wayland_server::backend::ObjectId;
use wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use crate::rect::Rect;
use crate::state::State;
use crate::surface::Role;
use crate::wayland::shell::raw;
use crate::wayland::unconfined;
use crate::windows::{LayerState, LayerSurface};

impl GlobalDispatch<zwlr_layer_shell_v1::ZwlrLayerShellV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<zwlr_layer_shell_v1::ZwlrLayerShellV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }
}

impl Dispatch<zwlr_layer_shell_v1::ZwlrLayerShellV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        shell: &zwlr_layer_shell_v1::ZwlrLayerShellV1,
        request: zwlr_layer_shell_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let zwlr_layer_shell_v1::Request::GetLayerSurface {
            id,
            surface,
            output,
            layer,
            ..
        } = request
        else {
            return;
        };
        let Some(wl_surface) = state.surfaces.get_mut(&surface.id()) else {
            return;
        };
        if wl_surface.role != Role::None || wl_surface.content.is_some() {
            shell.post_error(
                zwlr_layer_shell_v1::Error::Role,
                "the surface already has a role",
            );
            return;
        }
        let layer = raw(layer);
        if layer > crate::windows::LAYER_OVERLAY {
            shell.post_error(zwlr_layer_shell_v1::Error::InvalidLayer, "unknown layer");
            return;
        }
        wl_surface.role = Role::Layer;
        let output = output
            .and_then(|output| output.data::<u32>().copied())
            .or_else(|| {
                state
                    .output_at(state.seat.position)
                    .map(|output| output.key())
            });
        let resource = data_init.init(id, surface.id());
        let pending = LayerState {
            layer,
            ..LayerState::default()
        };
        state.windows.layers.push(LayerSurface {
            surface: surface.id(),
            resource,
            output,
            closed: false,
            pending,
            current: pending,
            rect: Rect::default(),
            configured_size: None,
            committed: false,
            mapped: false,
        });
    }
}

impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, ObjectId> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        request: zwlr_layer_surface_v1::Request,
        surface: &ObjectId,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use zwlr_layer_surface_v1::Request;
        if let Request::GetPopup { popup } = request {
            let Some(child) = popup.data::<ObjectId>() else {
                return;
            };
            if let Some(popup) = state.windows.popup_mut(child) {
                popup.parent = Some(surface.clone());
            }
            return;
        }
        let Some(layer) = state.windows.layer_mut(surface) else {
            return;
        };
        let pending = &mut layer.pending;
        match request {
            Request::SetSize { width, height } => pending.size = (width as i32, height as i32),
            Request::SetAnchor { anchor } => {
                pending.anchor = match anchor {
                    WEnum::Value(anchor) => anchor.bits(),
                    WEnum::Unknown(bits) => bits,
                }
            }
            Request::SetExclusiveZone { zone } => pending.exclusive_zone = zone,
            Request::SetExclusiveEdge { edge } => {
                pending.exclusive_edge = match edge {
                    WEnum::Value(edge) => edge.bits(),
                    WEnum::Unknown(bits) => bits,
                }
            }
            Request::SetMargin {
                top,
                right,
                bottom,
                left,
            } => pending.margin = [top, right, bottom, left],
            Request::SetKeyboardInteractivity {
                keyboard_interactivity,
            } => pending.keyboard = raw(keyboard_interactivity),
            Request::SetLayer { layer } => {
                let layer = raw(layer);
                if layer > crate::windows::LAYER_OVERLAY {
                    resource.post_error(zwlr_layer_shell_v1::Error::InvalidLayer, "unknown layer");
                    return;
                }
                pending.layer = layer;
            }
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        _: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        surface: &ObjectId,
    ) {
        state.windows_forget(surface);
    }
}
