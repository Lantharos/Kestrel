use wayland_protocols::xdg::dialog::v1::server::{
    xdg_dialog_v1::{self, XdgDialogV1},
    xdg_wm_dialog_v1::{self, XdgWmDialogV1},
};
use wayland_server::backend::{ClientId, ObjectId};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::state::State;

impl GlobalDispatch<XdgWmDialogV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<XdgWmDialogV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<XdgWmDialogV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &XdgWmDialogV1,
        request: xdg_wm_dialog_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let xdg_wm_dialog_v1::Request::GetXdgDialog { id, toplevel } = request {
            data_init.init(id, toplevel.data::<ObjectId>().cloned());
        }
    }
}

impl Dispatch<XdgDialogV1, Option<ObjectId>> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &XdgDialogV1,
        request: xdg_dialog_v1::Request,
        window: &Option<ObjectId>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let Some(window) = window else {
            return;
        };
        match request {
            xdg_dialog_v1::Request::SetModal => state.set_modal(window, true),
            xdg_dialog_v1::Request::UnsetModal => state.set_modal(window, false),
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, _: &XdgDialogV1, window: &Option<ObjectId>) {
        if let Some(window) = window {
            state.set_modal(window, false);
        }
    }
}

impl State {
    pub(crate) fn set_modal(&mut self, id: &ObjectId, modal: bool) {
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        if window.modal != modal {
            window.modal = modal;
            self.dim_parent_of(id);
        }
    }
}
