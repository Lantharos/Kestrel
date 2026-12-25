use wayland_protocols_wlr::layer_shell::v1::server::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};
use wayland_server::backend::ObjectId;
use wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use crate::rect::Rect;
use crate::state::State;
use crate::surface::Role;
use crate::trust::Permitted;
use crate::wayland::capture::records_windows;
use crate::wayland::shell::raw;
use crate::wayland::unconfined;
use crate::windows::{LAYER_OVERLAY, LayerState, LayerSurface};

impl GlobalDispatch<zwlr_layer_shell_v1::ZwlrLayerShellV1, Permitted> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<zwlr_layer_shell_v1::ZwlrLayerShellV1>,
        _: &Permitted,
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, permitted: &Permitted) -> bool {
        records_windows(&client, permitted)
    }
}

impl Dispatch<zwlr_layer_shell_v1::ZwlrLayerShellV1, ()> for State {
    fn request(
        state: &mut Self,
        client: &Client,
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
            data_init.init(id, surface.id());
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
        let passive = !unconfined(client);
        if layer > LAYER_OVERLAY || (passive && layer != LAYER_OVERLAY) {
            shell.post_error(zwlr_layer_shell_v1::Error::InvalidLayer, "unknown layer");
            return;
        }
        if !records_windows(client, &state.permitted) {
            shell.post_error(
                zwlr_layer_shell_v1::Error::InvalidLayer,
                "overlays aren't allowed",
            );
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
        let requested = LayerState {
            layer,
            ..LayerState::default()
        };
        state.windows.layers.push(LayerSurface {
            surface: surface.id(),
            resource,
            output,
            closed: false,
            requested,
            current: requested,
            rect: Rect::default(),
            configured_size: None,
            committed: false,
            mapped: false,
            passive,
            over_lock: false,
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
        let passive = state
            .windows
            .layer_mut(surface)
            .is_some_and(|layer| layer.passive);
        if let Request::GetPopup { popup } = request {
            if passive {
                resource.post_error(
                    zwlr_layer_shell_v1::Error::Role,
                    "overlays can't have popups",
                );
                return;
            }
            let Some(child) = popup.data::<ObjectId>() else {
                return;
            };
            if let Some(popup) = state.windows.popup_mut(child) {
                popup.parent = Some(surface.clone());
            }
            return;
        }
        let (Some(layer), Some(known)) = (
            state.windows.layer_mut(surface),
            state.surfaces.get_mut(surface),
        ) else {
            return;
        };
        let requested = &mut layer.requested;
        match request {
            Request::SetSize { width, height } => requested.size = (width as i32, height as i32),
            Request::SetAnchor { anchor } => {
                requested.anchor = match anchor {
                    WEnum::Value(anchor) => anchor.bits(),
                    WEnum::Unknown(bits) => bits,
                }
            }
            Request::SetExclusiveZone { zone } if !passive => requested.exclusive_zone = zone,
            Request::SetExclusiveEdge { edge } => {
                requested.exclusive_edge = match edge {
                    WEnum::Value(edge) => edge.bits(),
                    WEnum::Unknown(bits) => bits,
                }
            }
            Request::SetMargin {
                top,
                right,
                bottom,
                left,
            } => requested.margin = [top, right, bottom, left],
            Request::SetKeyboardInteractivity {
                keyboard_interactivity,
            } if !passive => requested.keyboard = raw(keyboard_interactivity),
            Request::SetLayer { layer } => {
                let layer = raw(layer);
                if layer > LAYER_OVERLAY || (passive && layer != LAYER_OVERLAY) {
                    resource.post_error(zwlr_layer_shell_v1::Error::InvalidLayer, "unknown layer");
                    return;
                }
                requested.layer = layer;
            }
            _ => {}
        }
        known.pending.role.layer = Some(*requested);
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
