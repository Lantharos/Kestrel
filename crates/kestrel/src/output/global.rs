use wayland_server::protocol::wl_output::{self, WlOutput};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::output::Output;
use crate::state::State;
use crate::xwayland::x11_scale_for;

pub(crate) const VERSION: u32 = 4;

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
        if output.version() >= 4 {
            output.name(self.info.name.clone());
            output.description(format!("{} {}", self.info.make, self.info.model));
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
