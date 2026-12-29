use std::time::{Duration, Instant};

use wayland_server::backend::GlobalId;
use wayland_server::protocol::wl_output::{self, WlOutput};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::Error;
use crate::output::Output;
use crate::state::State;
use crate::timer::Timer;
use crate::xwayland::x11_scale_for;

pub(crate) const VERSION: u32 = 4;
const LATE_BINDS: Duration = Duration::from_secs(10);

pub(crate) struct Withdrawn {
    pub(crate) timer: Timer,
    globals: Vec<(Instant, GlobalId)>,
}

impl Withdrawn {
    pub(crate) fn new() -> Result<Self, Error> {
        Ok(Self {
            timer: Timer::new()?,
            globals: Vec::new(),
        })
    }

    fn arm(&mut self) {
        self.timer
            .arm(self.globals.first().map(|&(until, _)| until));
    }
}

impl State {
    pub(super) fn withdraw_output(&mut self, global: GlobalId) {
        self.display.disable_global::<Self>(global.clone());
        let until = Instant::now() + LATE_BINDS;
        self.withdrawn.globals.push((until, global));
        self.withdrawn.arm();
    }

    pub(crate) fn remove_withdrawn(&mut self) {
        self.withdrawn.timer.fired();
        let now = Instant::now();
        let due = |&mut (until, _): &mut (Instant, GlobalId)| until <= now;
        for (_, global) in self.withdrawn.globals.extract_if(.., due) {
            self.display.remove_global::<Self>(global);
        }
        self.withdrawn.arm();
    }
}

impl Output {
    fn describe(&self, output: &WlOutput, x11_scale: i32) {
        let scale = x11_scale_for(output, x11_scale);
        output.geometry(
            self.origin.0 * scale,
            self.origin.1 * scale,
            self.info.physical_mm.0,
            self.info.physical_mm.1,
            wl_output::Subpixel::Unknown,
            self.info.make.clone(),
            self.info.model.clone(),
            self.transform,
        );
        let (width, height) = self.physical();
        output.mode(
            wl_output::Mode::Current | wl_output::Mode::Preferred,
            width,
            height,
            self.info.refresh as i32,
        );
        if output.version() >= 2 {
            output.scale(self.integer_scale());
        }
        if output.version() >= 2 {
            output.done();
        }
    }

    pub(crate) fn describe_all(&self, x11_scale: i32) {
        for output in &self.logical {
            self.describe_logical(output, x11_scale);
        }
        for output in &self.resources {
            self.describe(output, x11_scale);
        }
    }
}

impl GlobalDispatch<WlOutput, u32> for State {
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WlOutput>,
        key: &u32,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let resource = data_init.init(resource, *key);
        let x11_scale = state.xwayland.scale;
        let Some(output) = state.output_mut(*key) else {
            return;
        };
        if resource.version() >= 4 {
            resource.name(output.info.name.clone());
            resource.description(format!("{} {}", output.info.make, output.info.model));
        }
        output.describe(&resource, x11_scale);
        output.resources.push(resource.clone());
        for surface in state.surfaces.values() {
            if surface.outputs.contains(key) && surface.resource.id().same_client_as(&resource.id())
            {
                surface.resource.enter(&resource);
            }
        }
    }
}

impl Dispatch<WlOutput, u32> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlOutput,
        _: wl_output::Request,
        _: &u32,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        resource: &WlOutput,
        key: &u32,
    ) {
        if let Some(output) = state.output_mut(*key) {
            output.resources.retain(|known| known != resource);
        }
    }
}
