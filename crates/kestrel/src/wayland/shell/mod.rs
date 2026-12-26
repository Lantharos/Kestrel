mod decoration;
mod dialog;
mod foreign;
mod layer;
mod popup;
mod swipes;
mod tag;
mod toplevel;

use std::sync::Mutex;

use wayland_protocols::xdg::decoration::zv1::server::zxdg_decoration_manager_v1::ZxdgDecorationManagerV1;
use wayland_protocols::xdg::shell::server::{xdg_positioner, xdg_surface, xdg_wm_base};
use wayland_protocols_wlr::layer_shell::v1::server::zwlr_layer_shell_v1::ZwlrLayerShellV1;
use wayland_server::backend::{ClientId, ObjectId};
use wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use crate::rect::Rect;
use crate::state::State;
use crate::surface::Role;
use crate::trust::Permitted;
use crate::windows::Positioner;

pub(crate) use foreign::Foreign;

pub(crate) fn create_globals(display: &DisplayHandle, permitted: &Permitted) {
    display.create_global::<State, xdg_wm_base::XdgWmBase, ()>(6, ());
    display.create_global::<State, ZwlrLayerShellV1, _>(5, permitted.clone());
    display.create_global::<State, ZxdgDecorationManagerV1, ()>(1, ());
    swipes::create_global(display);
    foreign::create_globals(display);
    tag::create_global(display);
    display.create_global::<State, wayland_protocols::xdg::dialog::v1::server::xdg_wm_dialog_v1::XdgWmDialogV1, ()>(1, ());
}

pub(crate) fn raw<T: Into<u32>>(value: WEnum<T>) -> u32 {
    match value {
        WEnum::Value(value) => value.into(),
        WEnum::Unknown(value) => value,
    }
}

impl GlobalDispatch<xdg_wm_base::XdgWmBase, ()> for State {
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<xdg_wm_base::XdgWmBase>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        state.pings.wm_bases.push(data_init.init(resource, ()));
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        wm_base: &xdg_wm_base::XdgWmBase,
        request: xdg_wm_base::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            xdg_wm_base::Request::CreatePositioner { id } => {
                data_init.init(id, Mutex::new(Positioner::default()));
            }
            xdg_wm_base::Request::GetXdgSurface { id, surface } => {
                let valid = state.surfaces.get(&surface.id()).is_some_and(|surface| {
                    surface.content.is_none()
                        && matches!(surface.role, Role::None | Role::Toplevel | Role::Popup)
                });
                if !valid {
                    wm_base.post_error(
                        xdg_wm_base::Error::InvalidSurfaceState,
                        "the surface has a role or a buffer",
                    );
                    return;
                }
                data_init.init(id, surface.id());
            }
            xdg_wm_base::Request::Pong { serial } => state.pong(serial),
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, wm_base: &xdg_wm_base::XdgWmBase, _: &()) {
        state.pings.wm_bases.retain(|known| known != wm_base);
    }
}

impl Dispatch<xdg_positioner::XdgPositioner, Mutex<Positioner>> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        resource: &xdg_positioner::XdgPositioner,
        request: xdg_positioner::Request,
        positioner: &Mutex<Positioner>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let mut positioner = positioner
            .lock()
            .expect("positioner locks are never poisoned");
        match request {
            xdg_positioner::Request::SetSize { width, height } => {
                if width <= 0 || height <= 0 {
                    resource.post_error(xdg_positioner::Error::InvalidInput, "sizes are positive");
                    return;
                }
                positioner.size = (width, height);
            }
            xdg_positioner::Request::SetAnchorRect {
                x,
                y,
                width,
                height,
            } => {
                if width < 0 || height < 0 {
                    resource.post_error(
                        xdg_positioner::Error::InvalidInput,
                        "sizes are not negative",
                    );
                    return;
                }
                positioner.anchor_rect = Rect::new(x, y, width, height);
            }
            xdg_positioner::Request::SetAnchor { anchor } => positioner.anchor = raw(anchor),
            xdg_positioner::Request::SetGravity { gravity } => positioner.gravity = raw(gravity),
            xdg_positioner::Request::SetConstraintAdjustment {
                constraint_adjustment,
            } => {
                positioner.constraint = match constraint_adjustment {
                    WEnum::Value(flags) => flags.bits(),
                    WEnum::Unknown(bits) => bits,
                }
            }
            xdg_positioner::Request::SetOffset { x, y } => positioner.offset = (x, y),
            xdg_positioner::Request::SetReactive => positioner.reactive = true,
            _ => {}
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ObjectId> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &xdg_surface::XdgSurface,
        request: xdg_surface::Request,
        surface: &ObjectId,
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            xdg_surface::Request::GetToplevel { id } => {
                state.create_toplevel(resource, surface, id, data_init);
            }
            xdg_surface::Request::GetPopup {
                id,
                parent,
                positioner,
            } => {
                let parent = parent.and_then(|parent| parent.data::<ObjectId>().cloned());
                let positioner = *positioner
                    .data::<Mutex<Positioner>>()
                    .expect("positioners carry their state")
                    .lock()
                    .expect("positioner locks are never poisoned");
                state.create_popup(resource, surface, parent, positioner, id, data_init);
            }
            xdg_surface::Request::SetWindowGeometry {
                x,
                y,
                width,
                height,
            } => {
                if width <= 0 || height <= 0 {
                    resource.post_error(
                        xdg_surface::Error::InvalidSize,
                        "geometry sizes are positive",
                    );
                    return;
                }
                if state.windows.window(surface).is_none() && state.windows.popup(surface).is_none()
                {
                    resource.post_error(
                        xdg_surface::Error::NotConstructed,
                        "the surface has no role",
                    );
                    return;
                }
                if let Some(surface) = state.surfaces.get_mut(surface) {
                    surface.pending.role.geometry = Some(Rect::new(x, y, width, height));
                }
            }
            xdg_surface::Request::AckConfigure { serial } => {
                if let Some(surface) = state.surfaces.get_mut(surface) {
                    surface.pending.role.acked = Some(serial);
                }
            }
            _ => {}
        }
    }
}
