use wayland_server::protocol::wl_output::{self, WlOutput};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::output::Output;
use crate::state::State;

pub(crate) const VERSION: u32 = 4;

impl Output {
    fn describe(&self, output: &WlOutput) {
        output.geometry(
            self.origin.0,
            self.origin.1,
            self.info.physical_mm.0,
            self.info.physical_mm.1,
            wl_output::Subpixel::Unknown,
            self.info.make.clone(),
            self.info.model.clone(),
            wl_output::Transform::Normal,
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
        if output.version() >= 4 {
            output.name(self.info.name.clone());
            output.description(format!("{} {}", self.info.make, self.info.model));
        }
        if output.version() >= 2 {
            output.done();
        }
    }

    pub(crate) fn describe_all(&self) {
        for output in &self.resources {
            self.describe(output);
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
        let Some(output) = state.output_mut(*key) else {
            return;
        };
        output.describe(&resource);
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
