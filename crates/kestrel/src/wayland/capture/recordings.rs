use kestrel_protocols::window_recordings::server::{
    kestrel_window_recording_v1::{self, KestrelWindowRecordingV1},
    kestrel_window_recordings_v1::{self, KestrelWindowRecordingsV1},
};
use wayland_server::backend::{ClientId, ObjectId};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New};

use crate::state::State;
use crate::wayland::unconfined;

impl GlobalDispatch<KestrelWindowRecordingsV1, ()> for State {
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelWindowRecordingsV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        state.watch_recordings(data_init.init(resource, ()));
    }

    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }
}

impl Dispatch<KestrelWindowRecordingsV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &KestrelWindowRecordingsV1,
        _: kestrel_window_recordings_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(state: &mut Self, _: ClientId, watcher: &KestrelWindowRecordingsV1, _: &()) {
        state.captures.watchers.retain(|known| known != watcher);
    }
}

impl Dispatch<KestrelWindowRecordingV1, ObjectId> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &KestrelWindowRecordingV1,
        request: kestrel_window_recording_v1::Request,
        session: &ObjectId,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let kestrel_window_recording_v1::Request::Stop = request {
            state.stop_recording(session);
        }
    }
}
