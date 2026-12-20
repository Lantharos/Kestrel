use crate::state::State;
pub(super) use kestrel_protocols::semantics::server::adler_semantics_v1::{self, AdlerSemanticsV1};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

impl GlobalDispatch<AdlerSemanticsV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<AdlerSemanticsV1>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }
}

impl Dispatch<AdlerSemanticsV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        provider: &AdlerSemanticsV1,
        request: adler_semantics_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let adler_semantics_v1::Request::Register { surface } = request else {
            return;
        };
        if let Some(w) = state.windows.window_mut(&surface.id()) {
            w.listing.semantics = Some(provider.clone());
            state.window_state_changed(&surface.id());
        }
    }
}
