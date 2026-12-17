use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use kestrel_protocols::toplevel_control::server::kestrel_toplevel_control_v1::KestrelToplevelControlV1;

use crate::output::Output;
use crate::state::State;

const OUTPUT_SINCE: u32 = 5;

impl State {
    pub(crate) fn update_window_outputs(&mut self) {
        let moved: Vec<(ObjectId, Option<u32>)> = self
            .windows
            .stack
            .iter()
            .filter(|window| window.mapped)
            .filter_map(|window| {
                let frame = window.outer(self.windows.frame(window, &self.surfaces)?);
                let key = window
                    .tile_output
                    .filter(|key| self.output(*key).is_some())
                    .or_else(|| self.output_for(frame).map(|output| output.key()));
                (key != window.listing.output).then(|| (window.surface.clone(), key))
            })
            .collect();
        for (surface, key) in moved {
            let Some(window) = self.windows.window_mut(&surface) else {
                continue;
            };
            window.listing.output = key;
            for control in window.listing.controls.all() {
                send_output(&self.outputs, control, key);
            }
        }
    }

    pub(super) fn send_window_output(
        &self,
        control: &KestrelToplevelControlV1,
        surface: &ObjectId,
    ) {
        if let Some(window) = self.windows.window(surface) {
            send_output(&self.outputs, control, window.listing.output);
        }
    }
}

fn send_output(outputs: &[Output], control: &KestrelToplevelControlV1, key: Option<u32>) {
    if control.version() < OUTPUT_SINCE {
        return;
    }
    let resource = outputs
        .iter()
        .find(|output| Some(output.key()) == key)
        .and_then(|output| {
            output
                .resources
                .iter()
                .find(|resource| resource.id().same_client_as(&control.id()))
        });
    control.output(resource);
}
