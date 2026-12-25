use crate::backend::{DisplayMode, DisplayRequest};
use crate::output::{Placement, identity, monitor_set};
use crate::state::State;

impl State {
    pub(crate) fn layout_changed(&mut self) {
        self.place_outputs();
        let returned = self.follow_displays();
        self.corners.arrange(&self.outputs);
        let bounds = self.layout_bounds();
        if !bounds.is_empty() && !bounds.contains(self.seat.position.0, self.seat.position.1) {
            self.seat.position = (
                f64::from(bounds.x0 + bounds.width() / 2),
                f64::from(bounds.y0 + bounds.height() / 2),
            );
        }
        self.surface_scales_changed();
        self.follow_magnifier();
        self.cursor_moved = true;
        self.arrange();
        if !self.outputs.is_empty() {
            self.refresh_fullscreen_outputs();
            self.fit_windows();
            self.fit_floating_windows();
        }
        self.settle_windows(returned);
        self.damaged = true;
        self.workspaces.dirty = true;
        self.displays_changed();
        self.x11_scale_changed();
        self.sync_orientation();
    }

    pub(crate) fn arrange_layout(&mut self, placements: Vec<(u32, Placement)>) {
        let set = self.monitor_set();
        let current = self
            .outputs
            .iter()
            .map(|output| (&output.info, Some(output.placement())))
            .chain(self.disabled_outputs.iter().map(|info| (info, None)));
        let first = placements
            .iter()
            .find(|(_, p)| p.enabled)
            .map(|(key, _)| *key);
        let mut ordered: Vec<_> = current.collect();
        ordered.sort_by_key(|(info, _)| Some(info.key) != first);
        let arranged = ordered
            .into_iter()
            .filter_map(|(info, placement)| {
                let placement = placements
                    .iter()
                    .find(|(key, _)| *key == info.key)
                    .map(|(_, placement)| *placement)
                    .or(placement)
                    .or_else(|| self.layouts.placement(&set, &identity(info)))?;
                Some((identity(info), placement))
            })
            .collect();
        self.layouts.arrange(&set, arranged);
        self.layout_changed();
    }

    pub(crate) fn monitor_set(&self) -> String {
        monitor_set(
            self.outputs
                .iter()
                .map(|output| &output.info)
                .chain(&self.disabled_outputs),
        )
    }

    fn place_outputs(&mut self) {
        let set = self.monitor_set();
        self.layouts.primary = self
            .layouts
            .first_enabled(&set)
            .and_then(|first| self.outputs.iter().find(|o| identity(&o.info) == first))
            .map(|o| o.key());
        let x11_scale = self.xwayland.scale;
        let dark = self.outputs.is_empty();
        for info in self.disabled_outputs.iter().filter(|info| !info.unusable()) {
            if dark
                || self
                    .layouts
                    .placement(&set, &identity(info))
                    .is_none_or(|placement| placement.enabled)
            {
                self.display_requests
                    .push(DisplayRequest::Power(info.key, true));
            }
        }
        let placements: Vec<Option<Placement>> = self
            .outputs
            .iter()
            .map(|output| self.layouts.placement(&set, &identity(&output.info)))
            .collect();
        let mut lit = self.outputs.len();
        for (output, placement) in self.outputs.iter_mut().zip(&placements) {
            if lit > 1 && placement.is_some_and(|placement| !placement.enabled) {
                lit -= 1;
                self.display_requests
                    .push(DisplayRequest::Power(output.key(), false));
            }
            let (scale_120, mode, transform) = match placement {
                Some(placement) => (placement.scale_120, placement.mode, placement.transform),
                None => (
                    output.default_scale_120,
                    output.info.preferred,
                    output.info.mounted,
                ),
            };
            output.adaptive_sync = placement.is_none_or(|placement| placement.adaptive_sync);
            output.custom_mode = placement.is_some_and(|placement| placement.custom_mode);
            output.placed = transform;
            let transform = self.orientation.transform_of(output, transform);
            if output.info.scale_120 != scale_120 || output.transform != transform {
                output.info.scale_120 = scale_120;
                output.transform = transform;
                output.apply_scale();
                output.damage_all();
                output.describe_all(x11_scale);
            }
            let known = output.custom_mode || output.info.modes.contains(&mode);
            if mode != output.mode() && known && !output.info.refused.contains(&mode) {
                self.relight.forget(output.key());
                self.display_requests
                    .push(DisplayRequest::Mode(output.key(), mode));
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
                output.describe_all(x11_scale);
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
            custom_mode: self.custom_mode,
            transform: self.placed,
            enabled: true,
            adaptive_sync: self.adaptive_sync,
        }
    }
}
