use kestrel_protocols::remote_input::server::{
    kestrel_remote_input_manager_v1::{self, KestrelRemoteInputManagerV1},
    kestrel_remote_input_session_v1::{self, Devices, KestrelRemoteInputSessionV1},
};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::capture::Source;
use crate::state::State;
use crate::wayland::capture::may_capture;

impl GlobalDispatch<KestrelRemoteInputManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelRemoteInputManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, _: &()) -> bool {
        may_capture(&client)
    }
}

impl Dispatch<KestrelRemoteInputManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &KestrelRemoteInputManagerV1,
        request: kestrel_remote_input_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let kestrel_remote_input_manager_v1::Request::CreateSession { id } = request {
            state.start_remote(data_init.init(id, ()));
        }
    }
}

impl Dispatch<KestrelRemoteInputSessionV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &KestrelRemoteInputSessionV1,
        request: kestrel_remote_input_session_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        match request {
            kestrel_remote_input_session_v1::Request::AddSource { source, mapping_id } => {
                if let Some(source) = source.data::<Option<Source>>().cloned().flatten() {
                    state.aim_remote(resource, source, mapping_id);
                }
            }
            kestrel_remote_input_session_v1::Request::Connect { socket, devices } => {
                let devices = devices.into_result().unwrap_or(Devices::empty());
                state.connect_remote(resource, socket, devices);
            }
            kestrel_remote_input_session_v1::Request::Retarget { identifier } => {
                state.retarget_remote(resource, identifier);
            }
            kestrel_remote_input_session_v1::Request::Confine => state.confine_remote(resource),
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &KestrelRemoteInputSessionV1, _: &()) {
        state.end_remote(resource);
    }
}
