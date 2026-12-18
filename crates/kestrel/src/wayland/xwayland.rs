use wayland_protocols::xwayland::shell::v1::server::{
    xwayland_shell_v1::{self, XwaylandShellV1},
    xwayland_surface_v1::{self, XwaylandSurfaceV1},
};
use wayland_server::backend::ObjectId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::state::State;
use crate::surface::Role;
use crate::wayland::ClientState;

pub(crate) fn create_globals(display: &DisplayHandle) {
    display.create_global::<State, XwaylandShellV1, ()>(1, ());
}

impl GlobalDispatch<XwaylandShellV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<XwaylandShellV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, _: &()) -> bool {
        client
            .get_data::<ClientState>()
            .is_some_and(|data| data.xwayland)
    }
}

impl Dispatch<XwaylandShellV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        shell: &XwaylandShellV1,
        request: xwayland_shell_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let xwayland_shell_v1::Request::GetXwaylandSurface { id, surface } = request else {
            return;
        };
        let Some(wl_surface) = state.surfaces.get_mut(&surface.id()) else {
            data_init.init(id, surface.id());
            return;
        };
        if wl_surface.role != Role::None {
            shell.post_error(xwayland_shell_v1::Error::Role, "the surface has a role");
            return;
        }
        wl_surface.role = Role::Xwayland;
        data_init.init(id, surface.id());
    }
}

impl Dispatch<XwaylandSurfaceV1, ObjectId> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &XwaylandSurfaceV1,
        request: xwayland_surface_v1::Request,
        surface: &ObjectId,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let xwayland_surface_v1::Request::SetSerial {
            serial_lo,
            serial_hi,
        } = request
        {
            state.xwayland.pending_serials.insert(
                surface.clone(),
                u64::from(serial_hi) << 32 | u64::from(serial_lo),
            );
        }
    }
}
