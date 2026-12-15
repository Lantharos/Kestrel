use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_output::WlOutput;
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, delegate_noop, event_created_child,
};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{
    ext_foreign_toplevel_handle_v1::{self, ExtForeignToplevelHandleV1},
    ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
    ext_image_capture_source_v1::ExtImageCaptureSourceV1,
    ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
};

use crate::Error;
use crate::capture::Events;

pub(crate) enum Target {
    Output,
    Window(String),
}

#[derive(Default)]
pub(crate) struct Toplevels {
    found: Vec<(ExtForeignToplevelHandleV1, String)>,
}

pub(crate) fn create(
    target: &Target,
    globals: &GlobalList,
    queue: &mut EventQueue<Events>,
    events: &mut Events,
) -> Result<ExtImageCaptureSourceV1, Error> {
    let handle = queue.handle();
    match target {
        Target::Output => {
            let output: WlOutput = globals.bind(&handle, 1..=4, ())?;
            let sources: ExtOutputImageCaptureSourceManagerV1 = globals.bind(&handle, 1..=1, ())?;
            Ok(sources.create_source(&output, &handle, ()))
        }
        Target::Window(app_id) => {
            let sources: ExtForeignToplevelImageCaptureSourceManagerV1 =
                globals.bind(&handle, 1..=1, ())?;
            let _list: ExtForeignToplevelListV1 = globals.bind(&handle, 1..=1, ())?;
            queue.roundtrip(events)?;
            queue.roundtrip(events)?;
            let (toplevel, _) = events
                .toplevels
                .found
                .iter()
                .find(|(_, found)| found == app_id)
                .ok_or(Error::NoWindow)?;
            Ok(sources.create_source(toplevel, &handle, ()))
        }
    }
}

impl Dispatch<ExtForeignToplevelListV1, ()> for Events {
    fn event(
        events: &mut Self,
        _: &ExtForeignToplevelListV1,
        event: ext_foreign_toplevel_list_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_foreign_toplevel_list_v1::Event::Toplevel { toplevel } = event {
            events.toplevels.found.push((toplevel, String::new()));
        }
    }

    event_created_child!(Events, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ExtForeignToplevelHandleV1, ()> for Events {
    fn event(
        events: &mut Self,
        handle: &ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_foreign_toplevel_handle_v1::Event::AppId { app_id } = event
            && let Some((_, known)) = events
                .toplevels
                .found
                .iter_mut()
                .find(|(found, _)| found == handle)
        {
            *known = app_id;
        }
    }
}

delegate_noop!(Events: ignore WlOutput);
delegate_noop!(Events: ExtOutputImageCaptureSourceManagerV1);
delegate_noop!(Events: ExtForeignToplevelImageCaptureSourceManagerV1);
delegate_noop!(Events: ExtImageCaptureSourceV1);
