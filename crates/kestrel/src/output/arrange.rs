use crate::backend::DisplayMode;
use crate::output::{Placement, identity, monitor_set};
use crate::state::State;

impl State {
    pub(crate) fn layout_changed(&mut self) {
        self.place_outputs();
        let bounds = self.layout_bounds();
        if !bounds.is_empty() && !bounds.contains(self.seat.position.0, self.seat.position.1) {
            self.seat.position = (
                f64::from(bounds.x0 + bounds.width() / 2),
                f64::from(bounds.y0 + bounds.height() / 2),
            );
        }
        self.surface_scales_changed();
        self.cursor_moved = true;
        self.arrange();
        self.fit_windows();
        self.damaged = true;
        self.displays_changed();
    }

    pub(crate) fn remember_layout(&mut self, placements: Vec<(u32, Placement)>) {
        let set = monitor_set(&self.outputs);
        let placements = self
            .outputs
            .iter()
            .map(|output| {
                let placement = placements
                    .iter()
                    .find(|(key, _)| *key == output.key())
                    .map_or_else(|| output.placement(), |(_, placement)| *placement);
                (identity(output), placement)
            })
            .collect();
        self.layouts.remember(&set, placements);
        self.layout_changed();
    }

    fn place_outputs(&mut self) {
        let set = monitor_set(&self.outputs);
        let placements: Vec<Option<Placement>> = self
            .outputs
            .iter()
            .map(|output| self.layouts.placement(&set, &identity(output)))
            .collect();
        for (output, placement) in self.outputs.iter_mut().zip(&placements) {
            let (scale_120, mode) = match placement {
                Some(placement) => (placement.scale_120, placement.mode),
                None => (output.default_scale_120, output.info.preferred),
            };
            if output.info.scale_120 != scale_120 {
                output.info.scale_120 = scale_120;
                output.apply_scale();
                output.damage_all();
                output.describe_all();
            }
            if mode != output.mode() && output.info.modes.contains(&mode) {
                self.mode_requests.push((output.key(), mode));
            }
        }
        let mut right = self
            .outputs
            .iter()
            .zip(&placements)
            .filter_map(|(output, placement)| Some(placement.as_ref()?.origin.0 + output.size.0))
            .max()
            .unwrap_or(0);
        for (output, placement) in self.outputs.iter_mut().zip(&placements) {
            let origin = match placement {
                Some(placement) => placement.origin,
                None => {
                    right += output.size.0;
                    (right - output.size.0, 0)
                }
            };
            if output.origin != origin {
                output.origin = origin;
                output.damage_all();
                output.describe_all();
            }
        }
    }
}

impl crate::output::Output {
    pub(crate) fn mode(&self) -> DisplayMode {
        DisplayMode {
            size: self.info.mode,
            refresh: self.info.refresh,
        }
    }

    pub(crate) fn placement(&self) -> Placement {
        Placement {
            origin: self.origin,
            scale_120: self.info.scale_120,
            mode: self.mode(),
        }
    }
}
