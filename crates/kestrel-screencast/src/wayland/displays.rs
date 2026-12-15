use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_output::{self, WlOutput};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols::xdg::xdg_output::zv1::client::{
    zxdg_output_manager_v1::ZxdgOutputManagerV1,
    zxdg_output_v1::{self, ZxdgOutputV1},
};

use crate::Error;

const NAMED_OUTPUT: u32 = 4;

#[derive(Clone, Default)]
pub(crate) struct Display {
    pub(crate) name: String,
    pub(crate) position: (i32, i32),
    pub(crate) size: (i32, i32),
}

#[derive(Default)]
struct Layout {
    displays: Vec<Display>,
}

pub(crate) fn list() -> Result<Vec<Display>, Error> {
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<Layout>(&connection)?;
    let handle = queue.handle();
    let manager: ZxdgOutputManagerV1 = globals.bind(&handle, 2..=3, ())?;
    let mut layout = Layout::default();
    for global in globals.contents().clone_list() {
        if global.interface != "wl_output" {
            continue;
        }
        let index = layout.displays.len();
        let output: WlOutput = globals.registry().bind(
            global.name,
            global.version.min(NAMED_OUTPUT),
            &handle,
            index,
        );
        manager.get_xdg_output(&output, &handle, index);
        layout.displays.push(Display::default());
    }
    queue.roundtrip(&mut layout)?;
    Ok(layout.displays)
}

impl Dispatch<WlOutput, usize> for Layout {
    fn event(
        layout: &mut Self,
        _: &WlOutput,
        event: wl_output::Event,
        &index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event {
            layout.displays[index].name = name;
        }
    }
}

impl Dispatch<ZxdgOutputV1, usize> for Layout {
    fn event(
        layout: &mut Self,
        _: &ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        &index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let display = &mut layout.displays[index];
        match event {
            zxdg_output_v1::Event::LogicalPosition { x, y } => display.position = (x, y),
            zxdg_output_v1::Event::LogicalSize { width, height } => {
                display.size = (width, height);
            }
            _ => {}
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Layout {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Layout: ZxdgOutputManagerV1);
