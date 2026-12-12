use wayland_server::protocol::wl_output::{self, WlOutput};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::rect::Rect;
use crate::state::State;

pub(crate) const VERSION: u32 = 4;
const REFRESH_MILLIHERTZ: i32 = 60_000;

pub(crate) struct Output {
    pub(crate) size: (i32, i32),
    pub(crate) physical: (i32, i32),
    pub(crate) scale: f64,
    pub(crate) scale_120: u32,
    pub(crate) resources: Vec<WlOutput>,
}

impl Output {
    pub(crate) fn new(size: (u32, u32), physical: (u32, u32), scale_120: u32) -> Self {
        Self {
            size: (size.0 as i32, size.1 as i32),
            physical: (physical.0 as i32, physical.1 as i32),
            scale: f64::from(scale_120) / 120.0,
            scale_120,
            resources: Vec::new(),
        }
    }

    pub(crate) fn rect(&self) -> Rect {
        Rect::new(0, 0, self.size.0, self.size.1)
    }

    pub(crate) fn integer_scale(&self) -> i32 {
        self.scale.ceil() as i32
    }

    pub(crate) fn to_physical(&self, rect: Rect) -> Rect {
        let scale = self.scale;
        let x0 = (f64::from(rect.x0) * scale).round() as i32;
        let y0 = (f64::from(rect.y0) * scale).round() as i32;
        let x1 = (f64::from(rect.x1) * scale).round() as i32;
        let y1 = (f64::from(rect.y1) * scale).round() as i32;
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }

    pub(crate) fn damage_to_physical(&self, rect: Rect) -> Rect {
        let scale = self.scale;
        let x0 = (f64::from(rect.x0) * scale).floor() as i32 - 1;
        let y0 = (f64::from(rect.y0) * scale).floor() as i32 - 1;
        let x1 = (f64::from(rect.x1) * scale).ceil() as i32 + 1;
        let y1 = (f64::from(rect.y1) * scale).ceil() as i32 + 1;
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }

    fn describe(&self, output: &WlOutput) {
        output.geometry(
            0,
            0,
            0,
            0,
            wl_output::Subpixel::Unknown,
            "Lantharos".into(),
            "Kestrel".into(),
            wl_output::Transform::Normal,
        );
        output.mode(
            wl_output::Mode::Current | wl_output::Mode::Preferred,
            self.physical.0,
            self.physical.1,
            REFRESH_MILLIHERTZ,
        );
        if output.version() >= 2 {
            output.scale(self.integer_scale());
        }
        if output.version() >= 4 {
            output.name("KESTREL-1".into());
            output.description("Kestrel".into());
        }
        if output.version() >= 2 {
            output.done();
        }
    }

    pub(crate) fn changed(&self) {
        for output in &self.resources {
            self.describe(output);
        }
    }
}

impl GlobalDispatch<WlOutput, ()> for State {
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WlOutput>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let output = data_init.init(resource, ());
        state.output.describe(&output);
        for surface in state.surfaces.values().filter(|surface| surface.entered) {
            if surface.resource.id().same_client_as(&output.id()) {
                surface.resource.enter(&output);
            }
        }
        state.output.resources.push(output);
    }
}

impl Dispatch<WlOutput, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlOutput,
        _: wl_output::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        output: &WlOutput,
        _: &(),
    ) {
        state.output.resources.retain(|known| known != output);
    }
}
