use kestrel_protocols::input_sources::server::kestrel_input_sources_v1::{
    self, KestrelInputSourcesV1,
};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New};

use crate::state::State;
use crate::wayland::unconfined;

pub(super) fn create_global(display: &DisplayHandle) {
    display.create_global::<State, KestrelInputSourcesV1, ()>(1, ());
}

impl GlobalDispatch<KestrelInputSourcesV1, ()> for State {
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelInputSourcesV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let listener = data_init.init(resource, ());
        state.input_sources.announce(&listener);
        state.input_sources.listeners.push(listener);
    }

    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }
}

impl Dispatch<KestrelInputSourcesV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &KestrelInputSourcesV1,
        request: kestrel_input_sources_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        match request {
            kestrel_input_sources_v1::Request::Activate { index } => {
                state.activate_input_source(index as usize);
            }
            kestrel_input_sources_v1::Request::ActivateProperty { key, checked } => {
                let checked = matches!(
                    checked.into_result(),
                    Ok(kestrel_input_sources_v1::Checked::Yes)
                );
                state.input_sources.activate_property(key, checked);
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, listener: &KestrelInputSourcesV1, _: &()) {
        state
            .input_sources
            .listeners
            .retain(|known| known != listener);
    }
}
