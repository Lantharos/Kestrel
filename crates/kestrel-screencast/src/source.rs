use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_output::{self, WlOutput};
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
    Output(Option<String>),
    Window(String),
}

pub(crate) struct Subject {
    pub(crate) target: Target,
    pub(crate) cursor: bool,
}

impl Subject {
    pub(crate) fn parse(args: &[String]) -> Option<(Self, &[String])> {
        let mut subject = Self {
            target: Target::Output(None),
            cursor: false,
        };
        let mut rest = args;
        loop {
            match rest {
                [flag, identifier, more @ ..] if flag == "--window" => {
                    subject.target = Target::Window(identifier.clone());
                    rest = more;
                }
                [flag, name, more @ ..] if flag == "--output" => {
                    subject.target = Target::Output(Some(name.clone()));
                    rest = more;
                }
                [flag, more @ ..] if flag == "--cursor" => {
                    subject.cursor = true;
                    rest = more;
                }
                [flag, ..] if flag.starts_with("--") => return None,
                _ => return Some((subject, rest)),
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Toplevels {
    found: Vec<(ExtForeignToplevelHandleV1, String)>,
}

#[derive(Default)]
pub(crate) struct Outputs {
    found: Vec<(WlOutput, String)>,
}

const NAMED_OUTPUT: u32 = 4;

pub(crate) fn create(
    target: &Target,
    globals: &GlobalList,
    queue: &mut EventQueue<Events>,
    events: &mut Events,
) -> Result<ExtImageCaptureSourceV1, Error> {
    let handle = queue.handle();
    match target {
        Target::Output(name) => {
            let sources: ExtOutputImageCaptureSourceManagerV1 = globals.bind(&handle, 1..=1, ())?;
            for global in globals.contents().clone_list() {
                if global.interface == "wl_output" {
                    let output: WlOutput = globals.registry().bind(
                        global.name,
                        global.version.min(NAMED_OUTPUT),
                        &handle,
                        (),
                    );
                    events.outputs.found.push((output, String::new()));
                }
            }
            queue.roundtrip(events)?;
            let (output, _) = events
                .outputs
                .found
                .iter()
                .find(|(_, found)| name.as_ref().is_none_or(|name| found == name))
                .ok_or(Error::NoOutput)?;
            Ok(sources.create_source(output, &handle, ()))
        }
        Target::Window(identifier) => {
            let sources: ExtForeignToplevelImageCaptureSourceManagerV1 =
                globals.bind(&handle, 1..=1, ())?;
            let _list: ExtForeignToplevelListV1 = globals.bind(&handle, 1..=1, ())?;
            queue.roundtrip(events)?;
            queue.roundtrip(events)?;
            let (toplevel, _) = events
                .toplevels
                .found
                .iter()
                .find(|(_, found)| found == identifier)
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
        if let ext_foreign_toplevel_handle_v1::Event::Identifier { identifier } = event
            && let Some((_, known)) = events
                .toplevels
                .found
                .iter_mut()
                .find(|(found, _)| found == handle)
        {
            *known = identifier;
        }
    }
}

impl Dispatch<WlOutput, ()> for Events {
    fn event(
        events: &mut Self,
        output: &WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event
            && let Some((_, known)) = events
                .outputs
                .found
                .iter_mut()
                .find(|(found, _)| found == output)
        {
            *known = name;
        }
    }
}

delegate_noop!(Events: ExtOutputImageCaptureSourceManagerV1);
delegate_noop!(Events: ExtForeignToplevelImageCaptureSourceManagerV1);
delegate_noop!(Events: ExtImageCaptureSourceV1);
