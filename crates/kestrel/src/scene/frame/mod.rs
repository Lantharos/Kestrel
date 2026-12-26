mod drops;
mod items;
mod update;

use std::os::fd::OwnedFd;

use crate::Error;
use crate::backend::Backend;
use crate::gpu::unless_lost;
use crate::output::{Output, oriented};
use crate::rect::Rect;
use crate::render::{Pass, Rendered, Slot, Wallpaper, hide_covered_glass};
use crate::state::State;

pub(crate) const CLEAR: [f32; 4] = [0.07, 0.07, 0.08, 1.0];
const KEPT_FENCES: usize = 3;

impl State {
    pub(crate) fn render(&mut self, backend: &mut Backend) -> Result<(), Error> {
        self.pacing.drawing();
        self.forget_scanouts(backend);
        if !self.display_power.on {
            for output in &mut self.outputs {
                output.damage.clear();
            }
            self.release_finished();
            return Ok(());
        }
        if !self.renderer.has_room() {
            return Ok(());
        }
        if self.damaged {
            if !self.scene_due(backend) {
                self.release_finished();
                return self.stage_uploads();
            }
            self.dialogs_follow();
            self.popups_follow();
            let layout_changed = self.update_scene()?;
            self.renderer.collect(|texture| self.scene.shows(texture));
            self.track_pointers();
            self.update_remote_devices();
            if layout_changed {
                self.update_overlaps();
                self.update_window_outputs();
            }
            if layout_changed || self.needs_visual_layout() {
                self.visual_layout();
            }
        }
        if self.turning_finished() {
            self.finish_turning()?;
        }
        let turning = self.turning();
        if let Some(output) = turning.and_then(|key| self.output_mut(key)) {
            output.damage = vec![output.rect()];
        }
        let mut ready = Vec::new();
        for index in 0..self.outputs.len() {
            let output = &mut self.outputs[index];
            let changed = !output.damage.is_empty() || output.recolored;
            if !changed || output.pace.held || !backend.ready(output.key()) {
                continue;
            }
            output.pace.direct = false;
            let key = output.key();
            if self.handoff.hold(output, &self.lock, &self.scene) {
                output.damage.clear();
                output.recolored = false;
                continue;
            }
            if self.handoff.greeter
                || (turning == Some(key) || !self.scan_out(backend, index)?)
                    && self.lift(backend, index)?
            {
                let output = &self.outputs[index];
                self.renderer
                    .reshape_view(output.view, output.info.mode, output.transform)?;
                if let Some(slot) = self.renderer.next_target(output.view, &mut self.poller)? {
                    ready.push((index, slot));
                } else if let Some(profile) = &mut self.health.profile {
                    profile.blocked(key);
                }
            }
        }
        if ready.is_empty() && !self.drawing_due() {
            return self.stage_uploads();
        }
        self.renderer.begin()?;
        self.upload_software_cursor()?;
        self.upload_surfaces()?;
        for (index, slot) in ready {
            let composed = unless_lost(self.compose(index, slot))?;
            let starved = &mut self.outputs[index].starved;
            match composed {
                Ok(()) => *starved = false,
                Err(error) => {
                    if !std::mem::replace(starved, true) {
                        eprintln!("kestrel: a monitor keeps its last picture: {error}");
                    }
                }
            }
        }
        self.capture_drawn()?;
        self.sample_sheets()?;
        let (fence, presentations) = self.renderer.submit()?;
        if let Some(profile) = &mut self.health.profile {
            profile.submitted();
        }
        self.track_frame(fence)?;
        for target in self.renderer.take_new_targets() {
            if let Some(key) = self.output_of_view(target.view) {
                backend.add_target(key, target);
            }
        }
        for id in self.renderer.take_retired() {
            backend.remove_target(id);
        }
        for presentation in presentations {
            if let Some(key) = self.output_of_view(presentation.view) {
                backend.present(key, presentation);
            }
        }
        Ok(())
    }

    pub(crate) fn prepare(&mut self) -> Result<(), Error> {
        if !self.display_power.on || !self.renderer.has_room() {
            return Ok(());
        }
        self.stage_uploads()
    }

    fn scene_due(&self, backend: &Backend) -> bool {
        self.drawing_due()
            || self
                .outputs
                .iter()
                .any(|output| !output.settled && !output.pace.held && backend.ready(output.key()))
    }

    fn drawing_due(&self) -> bool {
        self.captures_due()
            || self.sheet_samples_due()
            || self.software_cursor_waiting()
            || self.renderer.drawing()
    }

    fn stage_uploads(&mut self) -> Result<(), Error> {
        let changing = self.damaged || self.outputs.iter().any(|o| !o.damage.is_empty());
        if self.needs_initial_upload()
            || changing
                && !self.renderer.staged()
                && self
                    .surfaces
                    .values()
                    .any(|surface| surface.upload_pending())
        {
            self.renderer.begin()?;
            self.upload_surfaces()?;
            self.renderer.stage_for_next_frame();
        }
        Ok(())
    }

    fn compose(&mut self, index: usize, slot: Slot) -> Result<(), Error> {
        let key = self.outputs[index].key();
        let readbacks = self.output_readbacks(key)?;
        let output = &self.outputs[index];
        let mut items = self.items_for(output, false);
        let wallpaper = self.wallpaper_for(output);
        let damage: Vec<Rect> = output
            .damage
            .iter()
            .map(|&rect| output.to_physical(rect))
            .collect();
        let wallpaper_changed = output.wallpaper_changed;
        if !self.visuals.layers_empty() {
            self.visuals.monitor.observe(&items);
        }
        self.visuals
            .windows
            .compose(&mut self.renderer, key, &mut items)?;
        let (width, height) = oriented(output.transform, output.info.mode);
        hide_covered_glass(&mut items, Rect::new(0, 0, width as i32, height as i32));
        self.renderer.stage_lenses(&mut items)?;
        let pass = Pass {
            items: &items,
            wallpaper: Wallpaper {
                items: &wallpaper,
                changed: wallpaper_changed,
                frosting: self.scene.frosting,
            },
            damage: &damage,
            clear: CLEAR,
            readbacks: &readbacks,
            spin: self.spin_for(key),
        };
        if let Rendered::Drawn { captured, changed } = self.renderer.render(slot, &pass)? {
            self.output_captured(key, captured, &changed);
        }
        self.queue_presentation(index, crate::health::FramePath::Composite);
        let output = &mut self.outputs[index];
        output.damage.clear();
        output.recolored = false;
        output.wallpaper_changed = false;
        Ok(())
    }

    fn output_of_view(&self, view: u32) -> Option<u32> {
        self.outputs
            .iter()
            .find(|output| output.view == view)
            .map(Output::key)
    }

    pub(crate) fn track_frame(&mut self, fence: OwnedFd) -> Result<(), Error> {
        self.faults.frame_submitted();
        let token = self.poller.own(fence.try_clone()?)?;
        self.frame_tokens
            .insert(token, (self.renderer.serial(), self.pacing.began));
        self.visuals.monitor.submitted(token);
        self.frame_fences.push_back((self.renderer.serial(), fence));
        while self.frame_fences.len() > KEPT_FENCES {
            self.frame_fences.pop_front();
        }
        Ok(())
    }

    pub(crate) fn frame_finished(&mut self, token: u64) -> bool {
        let Some((serial, began)) = self.frame_tokens.remove(&token) else {
            return false;
        };
        self.renderer.finish(serial);
        self.pacing.finished(began);
        self.check_effects(token);
        self.poller.forget(token);
        self.release_finished();
        self.deliver_captures();
        self.deliver_sheet_samples();
        true
    }
}
