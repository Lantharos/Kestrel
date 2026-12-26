use wayland_protocols::xdg::toplevel_tag::v1::server::xdg_toplevel_tag_manager_v1::{
    self, XdgToplevelTagManagerV1,
};
use wayland_server::backend::ObjectId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::recovery::window_key;
use crate::state::State;

pub(super) fn create_global(display: &DisplayHandle) {
    display.create_global::<State, XdgToplevelTagManagerV1, ()>(1, ());
}

impl GlobalDispatch<XdgToplevelTagManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<XdgToplevelTagManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<XdgToplevelTagManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &XdgToplevelTagManagerV1,
        request: xdg_toplevel_tag_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let xdg_toplevel_tag_manager_v1::Request::SetToplevelTag { toplevel, tag } = request
            && let key = window_key(tag)
            && let Some(window) = toplevel
                .data::<ObjectId>()
                .and_then(|surface| state.windows.window_mut(surface))
            && window.listing.key != key
        {
            window.listing.key = key;
            state.recovery.windows_changed();
        }
    }
}
