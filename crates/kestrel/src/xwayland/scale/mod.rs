use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use crate::state::State;
use crate::surface::Pending;
use crate::wayland::ClientState;

mod cursor;
mod space;
mod upscale;

pub(crate) use cursor::{Cursors, Given};
pub(crate) use space::Space;
pub(crate) use upscale::upscaled_apps;

pub(crate) fn x11_scale_for(resource: &impl Resource, scale: i32) -> i32 {
    let xwayland = resource
        .client()
        .and_then(|client| client.get_data::<ClientState>().map(|data| data.xwayland))
        .unwrap_or(false);
    if xwayland { scale } else { 1 }
}

impl Pending {
    pub(crate) fn x11_to_logical(mut self, scale: i32) -> Self {
        self.scale = Some(scale);
        if scale == 1 {
            return self;
        }
        self.offset = (self.offset.0 / scale, self.offset.1 / scale);
        for rect in &mut self.damage {
            *rect = rect.scale_down(scale);
        }
        if let Some(Some(input)) = &mut self.input {
            *input = input.scale_down(scale);
        }
        if let Some(Some(opaque)) = &mut self.opaque {
            *opaque = opaque.shrink_down(scale);
        }
        if let Some(Some(source)) = &mut self.viewport_source {
            let scale = f64::from(scale);
            source.x /= scale;
            source.y /= scale;
            source.width /= scale;
            source.height /= scale;
        }
        if let Some(Some(destination)) = &mut self.viewport_destination {
            *destination = Space::uniform(scale).logical_size(*destination);
        }
        self
    }
}

impl State {
    pub(crate) fn surface_x11_scale(&self, surface: &ObjectId) -> i32 {
        match self.surfaces.get(surface) {
            Some(known) if known.xwayland && !known.upscaled => self.xwayland.scale,
            _ => 1,
        }
    }

    pub(crate) fn x11_scale_changed(&mut self) {
        let scale = self
            .outputs
            .iter()
            .map(|output| output.integer_scale())
            .max()
            .unwrap_or(1)
            .max(1);
        if scale == self.xwayland.scale {
            return;
        }
        self.xwayland.scale = scale;
        for output in &self.outputs {
            output.describe_all(scale);
        }
        self.rescale_x11_windows();
        self.x11_settings_changed();
    }
}
