mod clipboard;
mod recordings;
mod remote;
mod session;
mod sharing;
mod source;

use kestrel_protocols::area_capture::server::kestrel_area_capture_source_manager_v1::KestrelAreaCaptureSourceManagerV1;
use kestrel_protocols::remote_input::server::kestrel_remote_input_manager_v1::KestrelRemoteInputManagerV1;
use kestrel_protocols::screen_sharing::server::kestrel_screen_sharing_v1::KestrelScreenSharingV1;
use kestrel_protocols::window_recordings::server::kestrel_window_recordings_v1::KestrelWindowRecordingsV1;
use wayland_protocols::ext::data_control::v1::server::ext_data_control_manager_v1::ExtDataControlManagerV1;
use wayland_protocols::ext::image_capture_source::v1::server::{
    ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
    ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
};
use wayland_protocols::ext::image_copy_capture::v1::server::ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1;
use wayland_server::{Client, DisplayHandle};

use crate::state::State;
use crate::trust::Permitted;
use crate::wayland::ClientState;

pub(crate) use sharing::ScreenSharing;

pub(crate) fn create_globals(display: &DisplayHandle, permitted: &Permitted) {
    display.create_global::<State, ExtImageCopyCaptureManagerV1, _>(1, permitted.clone());
    display.create_global::<State, ExtOutputImageCaptureSourceManagerV1, ()>(1, ());
    display.create_global::<State, ExtForeignToplevelImageCaptureSourceManagerV1, _>(
        1,
        permitted.clone(),
    );
    display.create_global::<State, KestrelAreaCaptureSourceManagerV1, ()>(1, ());
    display.create_global::<State, KestrelRemoteInputManagerV1, ()>(1, ());
    display.create_global::<State, KestrelScreenSharingV1, ()>(1, ());
    display.create_global::<State, ExtDataControlManagerV1, _>(1, permitted.clone());
    display.create_global::<State, KestrelWindowRecordingsV1, ()>(1, ());
}

fn may_capture(client: &Client) -> bool {
    client
        .get_data::<ClientState>()
        .is_some_and(|data| data.trust.capture)
}

pub(crate) fn records_windows(client: &Client, permitted: &Permitted) -> bool {
    client
        .get_data::<ClientState>()
        .is_some_and(|data| data.trust.may_record_windows(permitted))
}

fn recorder(client: &Client) -> Option<String> {
    let data = client.get_data::<ClientState>()?;
    (!data.trust.capture).then(|| data.trust.sandbox.app_id().unwrap_or_default().to_owned())
}
