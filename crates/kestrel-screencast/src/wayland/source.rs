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
use crate::wayland::capture::Events;

#[derive(Clone, PartialEq)]
pub(crate) enum Target {
    Output(Option<String>),
    Window(String),
    AppWindow(String, String),
}

impl Target {
    pub(crate) fn mapping_id(&self) -> String {
        match self {
            Self::Output(name) => format!("output:{}", name.as_deref().unwrap_or_default()),
            Self::Window(identifier) => format!("window:{identifier}"),
            Self::AppWindow(app_id, title) => format!("app-window:{app_id}:{title}"),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum CursorMode {
    Hidden,
    Embedded,
    Metadata,
}

pub(crate) struct Subject {
    pub(crate) targets: Vec<Target>,
    pub(crate) cursor: CursorMode,
}

impl Subject {
    pub(crate) fn parse(args: &[String]) -> Option<(Self, &[String])> {
        let mut subject = Self {
            targets: Vec::new(),
            cursor: CursorMode::Hidden,
        };
        let mut rest = args;
        loop {
            match rest {
                [flag, identifier, more @ ..] if flag == "--window" => {
                    subject.targets.push(Target::Window(identifier.clone()));
                    rest = more;
                }
                [flag, app_id, title, more @ ..] if flag == "--app-window" => {
                    subject
                        .targets
                        .push(Target::AppWindow(app_id.clone(), title.clone()));
                    rest = more;
                }
                [flag, name, more @ ..] if flag == "--output" => {
                    subject.targets.push(Target::Output(Some(name.clone())));
                    rest = more;
                }
                [flag, more @ ..] if flag == "--cursor" => {
                    subject.cursor = CursorMode::Embedded;
                    rest = more;
                }
                [flag, more @ ..] if flag == "--cursor-metadata" => {
                    subject.cursor = CursorMode::Metadata;
                    rest = more;
                }
                [flag, ..] if flag.starts_with("--") => return None,
                _ => return Some((subject, rest)),
            }
        }
    }

    pub(crate) fn target(&self) -> Option<Target> {
        match self.targets.as_slice() {
            [] => Some(Target::Output(None)),
            [target] => Some(target.clone()),
            _ => None,
        }
    }
}

#[derive(Default)]
pub(crate) struct Toplevels {
    listed: bool,
    found: Vec<Toplevel>,
}

struct Toplevel {
    handle: ExtForeignToplevelHandleV1,
    identifier: String,
    app_id: String,
    title: String,
}

impl Toplevels {
    fn find(&self, target: &Target) -> Option<&Toplevel> {
        match target {
            Target::Window(identifier) => self
                .found
                .iter()
                .find(|window| window.identifier == *identifier),
            Target::AppWindow(app_id, title) => {
                let mut same_app = self.found.iter().filter(|window| window.app_id == *app_id);
                let exact = same_app.clone().find(|window| window.title == *title);
                exact.or_else(|| match (same_app.next(), same_app.next()) {
                    (Some(only), None) => Some(only),
                    _ => None,
                })
            }
            Target::Output(_) => None,
        }
    }
}

#[derive(Default)]
pub(crate) struct Outputs {
    bound: bool,
    found: Vec<(WlOutput, String)>,
}

const NAMED_OUTPUT: u32 = 4;

fn bind_outputs(
    globals: &GlobalList,
    queue: &mut EventQueue<Events>,
    events: &mut Events,
) -> Result<(), Error> {
    if std::mem::replace(&mut events.outputs.bound, true) {
        return Ok(());
    }
    let handle = queue.handle();
    for global in globals.contents().clone_list() {
        if global.interface == "wl_output" {
            let output: WlOutput =
                globals
                    .registry()
                    .bind(global.name, global.version.min(NAMED_OUTPUT), &handle, ());
            events.outputs.found.push((output, String::new()));
        }
    }
    queue.roundtrip(events)?;
    Ok(())
}

pub(crate) fn create(
    target: &Target,
    globals: &GlobalList,
    queue: &mut EventQueue<Events>,
    events: &mut Events,
) -> Result<(ExtImageCaptureSourceV1, Target), Error> {
    let handle = queue.handle();
    match target {
        Target::Output(name) => {
            let sources: ExtOutputImageCaptureSourceManagerV1 = globals.bind(&handle, 1..=1, ())?;
            bind_outputs(globals, queue, events)?;
            let (output, found) = events
                .outputs
                .found
                .iter()
                .find(|(_, found)| name.as_ref().is_none_or(|name| found == name))
                .ok_or(Error::NoOutput)?;
            let source = sources.create_source(output, &handle, ());
            Ok((source, Target::Output(Some(found.clone()))))
        }
        Target::Window(_) | Target::AppWindow(..) => {
            let sources: ExtForeignToplevelImageCaptureSourceManagerV1 =
                globals.bind(&handle, 1..=1, ())?;
            if !std::mem::replace(&mut events.toplevels.listed, true) {
                let _list: ExtForeignToplevelListV1 = globals.bind(&handle, 1..=1, ())?;
                queue.roundtrip(events)?;
                queue.roundtrip(events)?;
            }
            let toplevel = events.toplevels.find(target).ok_or(Error::NoWindow)?;
            let source = sources.create_source(&toplevel.handle, &handle, ());
            Ok((source, Target::Window(toplevel.identifier.clone())))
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
            events.toplevels.found.push(Toplevel {
                handle: toplevel,
                identifier: String::new(),
                app_id: String::new(),
                title: String::new(),
            });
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
        let Some(window) = events
            .toplevels
            .found
            .iter_mut()
            .find(|window| window.handle == *handle)
        else {
            return;
        };
        match event {
            ext_foreign_toplevel_handle_v1::Event::Identifier { identifier } => {
                window.identifier = identifier;
            }
            ext_foreign_toplevel_handle_v1::Event::AppId { app_id } => window.app_id = app_id,
            ext_foreign_toplevel_handle_v1::Event::Title { title } => window.title = title,
            _ => {}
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
