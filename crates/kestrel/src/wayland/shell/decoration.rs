use wayland_protocols::xdg::decoration::zv1::server::{
    zxdg_decoration_manager_v1::{self, ZxdgDecorationManagerV1},
    zxdg_toplevel_decoration_v1::{self, Mode, ZxdgToplevelDecorationV1},
};
use wayland_server::backend::{ClientId, ObjectId};
use wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use crate::state::State;

impl State {
    fn choose_decoration(
        &mut self,
        decoration: &ZxdgToplevelDecorationV1,
        window: &ObjectId,
        server_side: bool,
    ) {
        let server_side = server_side && self.decoration_managers > 0;
        decoration.configure(if server_side {
            Mode::ServerSide
        } else {
            Mode::ClientSide
        });
        self.set_decorated(window, server_side);
    }
}

impl GlobalDispatch<ZxdgDecorationManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZxdgDecorationManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<ZxdgDecorationManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZxdgDecorationManagerV1,
        request: zxdg_decoration_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let zxdg_decoration_manager_v1::Request::GetToplevelDecoration { id, toplevel } = request
        {
            let window = toplevel.data::<ObjectId>().cloned();
            let decoration = data_init.init(id, window.clone());
            if let Some(window) = window {
                state.choose_decoration(&decoration, &window, true);
            }
        }
    }
}

impl Dispatch<ZxdgToplevelDecorationV1, Option<ObjectId>> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        decoration: &ZxdgToplevelDecorationV1,
        request: zxdg_toplevel_decoration_v1::Request,
        window: &Option<ObjectId>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let Some(window) = window else {
            return;
        };
        match request {
            zxdg_toplevel_decoration_v1::Request::SetMode { mode } => {
                let server_side = !matches!(mode, WEnum::Value(Mode::ClientSide));
                state.choose_decoration(decoration, window, server_side);
            }
            zxdg_toplevel_decoration_v1::Request::UnsetMode => {
                state.choose_decoration(decoration, window, true);
            }
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _: ClientId,
        _: &ZxdgToplevelDecorationV1,
        window: &Option<ObjectId>,
    ) {
        if let Some(window) = window {
            state.set_decorated(window, false);
        }
    }
}
