use std::collections::HashMap;
use std::time::Duration;

use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use crate::output::Output;
use crate::seat::Cursor;
use crate::state::State;
use crate::surface::{Shows, Standing, Surface};
use crate::timer::monotonic;

const TANDEM_PACE: Duration = Duration::from_millis(16);

fn move_to(surface: &mut Surface, entered: Vec<u32>, outputs: &[Output]) {
    for output in outputs {
        let key = output.key();
        let (was, is) = (surface.outputs.contains(&key), entered.contains(&key));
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
    surface.outputs = entered;
}

impl State {
    pub(crate) fn update_surface_outputs(&mut self) {
        let settled = !self.boards.moving && self.workspaces.board_scale.is_none();
        let mut entered: HashMap<ObjectId, (Vec<u32>, f32)> = HashMap::new();
        for element in &self.scene.elements {
            let bounds = element.bounds();
            let (outputs, zoom) = entered.entry(element.surface.clone()).or_default();
            for output in &self.outputs {
                if !bounds.intersect(output.rect()).is_empty() && !outputs.contains(&output.key()) {
                    outputs.push(output.key());
                    if element.board {
                        *zoom = element.motion.scale.0;
                    }
                }
            }
        }
        self.follow_suspension(&entered);
        self.leave_scene(&entered);
        for (id, (outputs, zoom)) in entered {
            let Some(surface) = self.surfaces.get_mut(&id) else {
                continue;
            };
            surface.standing = Standing::Placed;
            let scale = if zoom <= 1. || outputs.is_empty() {
                1.
            } else if settled {
                zoom
            } else {
                surface.board_scale
            };
            if surface.outputs == outputs && scale == surface.board_scale {
                continue;
            }
            move_to(surface, outputs, &self.outputs);
            surface.board_scale = scale;
            self.send_surface_scale(&id);
        }
    }

    fn leave_scene(&mut self, entered: &HashMap<ObjectId, (Vec<u32>, f32)>) {
        let mut left = Vec::new();
        for (id, surface) in &mut self.surfaces {
            if surface.standing == Standing::Placed && !entered.contains_key(id) {
                surface.standing = Standing::Hidden;
                move_to(surface, Vec::new(), &self.outputs);
                left.push(id.clone());
            }
        }
        for id in left {
            self.pace_hidden(&id);
        }
    }

    pub(crate) fn is_hidden(&self, id: &ObjectId) -> bool {
        self.surfaces
            .get(id)
            .is_some_and(|surface| surface.standing == Standing::Hidden)
            && !matches!(&self.seat.cursor, Cursor::Surface { surface, .. } if surface == id)
            && !(self.annotation.observing() && self.in_tandem(id))
    }

    fn follow_suspension(&mut self, entered: &HashMap<ObjectId, (Vec<u32>, f32)>) {
        let mut changed = Vec::new();
        for window in &mut self.windows.stack {
            if !window.mapped
                || !matches!(&window.shell,crate::windows::Shell::Xdg{toplevel,..} if toplevel.version()>=6)
            {
                continue;
            }
            let hidden = !self.display_power.on
                || (!window.visible() && !entered.contains_key(&window.surface));
            let suspended=hidden && !window.tandem && window.tandem_home.is_none() && self.remote.agent.target.as_ref()!=Some(&window.surface) && !self.captures.sessions.iter().any(|session|
                !session.stopped && matches!(&session.source,crate::capture::Source::Window(root) if root==&window.surface)
            );
            if window.suspended != suspended {
                window.suspended = suspended;
                changed.push(window.surface.clone());
            }
        }
        for window in changed {
            self.configure_window(&window);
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
            .map(|scale| {
                self.zoomed_scale_120(
                    ((scale as f32 * surface.board_scale).round() as u32)
                        .min(480)
                        .max(scale),
                )
            })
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
        !self.is_hidden(surface)
            && self.surfaces.get(surface).is_some_and(|surface| {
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

    fn tandem_frames(&self, output: u32) -> impl Iterator<Item = &ObjectId> {
        let active = self.main_output().is_some_and(|o| o.key() == output);
        self.tandem_waiting()
            .take_while(move |_| active)
            .filter(|(_, surface)| !surface.callbacks.is_empty())
            .map(|(id, _)| id)
    }

    fn tandem_waiting(&self) -> impl Iterator<Item = (&ObjectId, &Surface)> {
        let observing = self.annotation.observing();
        self.surfaces
            .iter()
            .take_while(move |_| observing)
            .filter(|(id, surface)| {
                (!surface.callbacks.is_empty() || surface.paced()) && self.in_tandem(id)
            })
    }

    pub(crate) fn pace_tandem(&mut self) {
        if (!self.display_power.on || self.outputs.is_empty())
            && self.tandem_waiting().next().is_some()
        {
            self.tandem_pace.arm_once(TANDEM_PACE);
        }
    }

    pub(crate) fn release_tandem(&mut self) {
        self.tandem_pace.fired();
        let waiting: Vec<ObjectId> = self.tandem_waiting().map(|(id, _)| id.clone()).collect();
        let now = monotonic();
        for id in waiting {
            if let Some(surface) = self.surfaces.get_mut(&id) {
                for callback in surface.callbacks.drain(..) {
                    callback.done(now.as_millis() as u32);
                }
            }
            self.release_paced(&id, now);
        }
    }

    fn in_tandem(&self, id: &ObjectId) -> bool {
        let root = self.root_surface(id);
        if self
            .windows
            .popup(&root)
            .is_some_and(|p| p.dismissed || !p.mapped)
        {
            return false;
        }
        let owner = self.windows.root_of(&root);
        self.windows.window(&owner).is_some_and(|window| {
            window.mapped
                && !window.parked
                && (window.tandem
                    || window.tandem_home.is_some()
                    || self.remote.agent.target.as_ref() == Some(&owner))
        })
    }

    pub(crate) fn send_frame_callbacks(&mut self, output: u32, time: Duration) {
        if let Some(shown) = self.output_mut(output) {
            shown.settled = false;
        }
        if self.visual_frame_due(output) {
            self.visuals.tick(time, self.idle.effects_resting());
        }
        self.resize_shown(output);
        let time = time.as_millis() as u32;
        let new = self
            .surfaces
            .iter()
            .filter(|(id, surface)| surface.standing == Standing::New && self.shown_on(id, output))
            .map(|(id, _)| id);
        let seen: Vec<ObjectId> = self
            .awaiting_frame(output)
            .chain(new)
            .chain(self.tandem_frames(output))
            .cloned()
            .chain(self.cursor_surface_on(output))
            .collect();
        for id in seen {
            if let Some(surface) = self.surfaces.get_mut(&id) {
                for callback in surface.callbacks.drain(..) {
                    callback.done(time);
                }
            }
        }
    }

    pub(crate) fn wants_frame(&self, output: u32) -> bool {
        if !self.display_power.on
            || !self.renderer.has_room()
            || self.output(output).is_some_and(|o| {
                (!o.damage.is_empty() || o.recolored) && self.renderer.waiting_for_target(o.view)
            })
        {
            return false;
        }
        self.damaged
            || self.visual_frame_due(output)
            || self.resize_waits(output)
            || self.output(output).is_some_and(|output| {
                output.settled || output.starved && (!output.damage.is_empty() || output.recolored)
            })
            || self.animating()
            || self.color.transitioning()
            || self
                .cursor_surface_on(output)
                .and_then(|id| self.surfaces.get(&id))
                .is_some_and(|surface| !surface.callbacks.is_empty())
            || self.awaiting_frame(output).next().is_some()
            || self.tandem_frames(output).next().is_some()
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
