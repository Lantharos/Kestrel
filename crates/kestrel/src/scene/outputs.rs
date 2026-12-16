use std::collections::HashMap;
use std::time::Duration;

use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use crate::seat::Cursor;
use crate::state::State;
use crate::surface::Shows;

impl State {
    pub(super) fn update_surface_outputs(&mut self) {
        let mut entered: HashMap<ObjectId, Vec<u32>> = HashMap::new();
        for element in &self.scene.elements {
            let bounds = element.bounds();
            let outputs = entered.entry(element.surface.clone()).or_default();
            for output in &self.outputs {
                if !bounds.intersect(output.rect()).is_empty() && !outputs.contains(&output.key()) {
                    outputs.push(output.key());
                }
            }
        }
        for (id, outputs) in entered {
            let Some(surface) = self.surfaces.get_mut(&id) else {
                continue;
            };
            if surface.outputs == outputs {
                continue;
            }
            for output in &self.outputs {
                let key = output.key();
                let (was, is) = (surface.outputs.contains(&key), outputs.contains(&key));
                if was == is {
                    continue;
                }
                for resource in &output.resources {
                    if resource.id().same_client_as(&surface.resource.id()) {
                        if is {
                            surface.resource.enter(resource);
                        } else {
                            surface.resource.leave(resource);
                        }
                    }
                }
            }
            surface.outputs = outputs;
            self.send_surface_scale(&id);
        }
    }

    pub(crate) fn surface_scales_changed(&mut self) {
        let ids: Vec<ObjectId> = self.surfaces.keys().cloned().collect();
        for id in ids {
            self.send_surface_scale(&id);
        }
    }

    fn send_surface_scale(&mut self, id: &ObjectId) {
        let Some(surface) = self.surfaces.get(id) else {
            return;
        };
        let Some(scale_120) = self
            .outputs
            .iter()
            .filter(|output| surface.outputs.contains(&output.key()))
            .map(|output| output.scale_120())
            .max()
        else {
            return;
        };
        let surface = self.surfaces.get_mut(id).expect("checked above");
        if surface.scale_120 == scale_120 {
            return;
        }
        surface.scale_120 = scale_120;
        if let Some(fractional) = &surface.fractional_scale {
            fractional.preferred_scale(scale_120);
        }
        if surface.resource.version() >= 6 {
            surface
                .resource
                .preferred_buffer_scale(scale_120.div_ceil(120) as i32);
        }
    }

    pub(crate) fn largest_scale(&self) -> f64 {
        self.outputs
            .iter()
            .map(|output| output.scale)
            .fold(1.0, f64::max)
    }

    pub(crate) fn shown_on(&self, surface: &ObjectId, output: u32) -> bool {
        self.surfaces.get(surface).is_some_and(|surface| {
            surface.outputs.contains(&output)
                || surface.outputs.is_empty()
                    && self.outputs.first().map(|o| o.key()) == Some(output)
        })
    }

    fn cursor_surface_on(&self, output: u32) -> Option<ObjectId> {
        let Cursor::Surface { surface, .. } = &self.seat.cursor else {
            return None;
        };
        let (x, y) = self.seat.position;
        (self.cursor_on_plane && self.output(output)?.rect().contains(x, y))
            .then(|| surface.clone())
    }

    pub(crate) fn send_frame_callbacks(&mut self, output: u32, time: Duration) {
        let time = time.as_millis() as u32;
        let shown: Vec<ObjectId> = self
            .scene
            .elements
            .iter()
            .filter(|element| self.shown_on(&element.surface, output))
            .map(|element| element.surface.clone())
            .chain(self.cursor_surface_on(output))
            .collect();
        for id in shown {
            if let Some(surface) = self.surfaces.get_mut(&id) {
                for callback in surface.callbacks.drain(..) {
                    callback.done(time);
                }
            }
        }
    }

    pub(crate) fn wants_frame(&self, output: u32) -> bool {
        if !self.display_power.on {
            return false;
        }
        self.animating()
            || self.color.transitioning()
            || self
                .cursor_surface_on(output)
                .and_then(|id| self.surfaces.get(&id))
                .is_some_and(|surface| !surface.callbacks.is_empty())
            || self.scene.elements.iter().any(|element| {
                self.shown_on(&element.surface, output)
                    && self
                        .surfaces
                        .get(&element.surface)
                        .is_some_and(|surface| !surface.callbacks.is_empty())
            })
            || self.surfaces.iter().any(|(id, surface)| {
                (surface.timing.barrier
                    || surface
                        .queue
                        .front()
                        .is_some_and(|queued| queued.target().is_some()))
                    && self.shown_on(id, output)
            })
    }

    pub(crate) fn wants_variable_refresh(&self, output: u32) -> bool {
        self.output(output)
            .is_some_and(|output| output.adaptive_sync)
            && self
                .windows
                .stack
                .iter()
                .rev()
                .find(|window| window.visible() && self.shown_on(&window.surface, output))
                .is_some_and(|window| {
                    window.fullscreen
                        && match self
                            .surfaces
                            .get(&window.surface)
                            .map(|surface| surface.shows)
                        {
                            Some(Shows::Game) => true,
                            Some(Shows::Media) => false,
                            _ => self.refresh_follows_fullscreen || window.game,
                        }
                })
    }
}
