use std::os::fd::OwnedFd;

use kestrel_protocols::glass::server::kestrel_glass_v1::DropSide;
use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use crate::Error;
use crate::backend::Backend;
use crate::output::Output;
use crate::rect::{Area, Rect};
use crate::render::texture::ShmUpload;
use crate::render::{
    Damage, DrawItem, GlassDraw, GlassDrop, GlassLens, GlassPiece, Pass, Wallpaper,
};
use crate::scene::Element;
use crate::scene::look::{placed_shadow, placed_shape};
use crate::state::State;
use crate::surface::{Attached, BufferData, DropSpec};

pub(crate) const CLEAR: [f32; 4] = [0.07, 0.07, 0.08, 1.0];
const KEPT_FENCES: usize = 3;
const MAX_RECTS: usize = 32;

impl DropSpec {
    fn placed(self, element: &Element, pane: Rect) -> Option<Rect> {
        let (x, y) = element.origin();
        let start = self.center - self.width / 2;
        let rect = match self.side {
            DropSide::Top => Rect::new(
                x.checked_add(start)?,
                pane.y0.checked_sub(self.depth)?,
                self.width,
                self.depth,
            ),
            DropSide::Right => Rect::new(pane.x1, y.checked_add(start)?, self.depth, self.width),
            DropSide::Bottom => Rect::new(x.checked_add(start)?, pane.y1, self.width, self.depth),
            DropSide::Left => Rect::new(
                pane.x0.checked_sub(self.depth)?,
                y.checked_add(start)?,
                self.depth,
                self.width,
            ),
            _ => return None,
        }
        .intersect(element.rect);
        (!rect.is_empty()).then_some(rect)
    }
}

impl GlassDrop {
    pub(crate) fn join(mut self, pieces: &mut Vec<GlassPiece>) -> Option<Self> {
        let [pane] = pieces.as_slice() else {
            return None;
        };
        let pane = pane.rect;
        let rect = &mut self.rect;
        let side = self.side;
        match side {
            DropSide::Top | DropSide::Bottom => {
                rect.x0 = rect.x0.max(pane.x0);
                rect.x1 = rect.x1.min(pane.x1);
                if side == DropSide::Top {
                    rect.y1 = pane.y0;
                } else {
                    rect.y0 = pane.y1;
                }
            }
            DropSide::Left | DropSide::Right => {
                rect.y0 = rect.y0.max(pane.y0);
                rect.y1 = rect.y1.min(pane.y1);
                if side == DropSide::Left {
                    rect.x1 = pane.x0;
                } else {
                    rect.x0 = pane.x1;
                }
            }
            _ => return None,
        }
        if rect.is_empty() {
            return None;
        }
        pieces.push(GlassPiece {
            rect: *rect,
            radius: 0.0,
            round: false,
            shade: None,
        });
        Some(self)
    }
}

impl State {
    pub(crate) fn render(&mut self, backend: &mut Backend) -> Result<(), Error> {
        self.health.frame_started();
        if self.damaged {
            let layout_changed = self.update_scene()?;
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
        self.forget_scanouts(backend);
        if !self.display_power.on {
            for output in &mut self.outputs {
                output.damage.clear();
            }
            return Ok(());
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
            if output.damage.is_empty() && !output.recolored || !backend.ready(output.key()) {
                continue;
            }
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
                }
            }
        }
        let uploads: Vec<ObjectId> = self
            .surfaces
            .iter()
            .filter(|(_, surface)| {
                !surface.upload.is_empty() && matches!(surface.attached, Some(Attached::Shm(_)))
            })
            .map(|(id, _)| id.clone())
            .collect();
        if ready.is_empty()
            && uploads.is_empty()
            && !self.captures_due()
            && !self.sheet_samples_due()
            && !self.software_cursor_waiting()
            && !self.renderer.begun()
        {
            return Ok(());
        }
        self.renderer.begin()?;
        self.upload_software_cursor()?;
        for id in uploads {
            self.upload(&id)?;
        }
        for (index, slot) in ready {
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
            if self.renderer.render(slot, &pass)? {
                self.output_captured(key);
            }
            self.queue_presentation(index);
            let output = &mut self.outputs[index];
            output.damage.clear();
            output.recolored = false;
            output.wallpaper_changed = false;
        }
        self.capture_drawn()?;
        self.sample_sheets()?;
        let (fence, presentations) = self.renderer.submit()?;
        self.track_frame(fence)?;
        for target in self.renderer.take_new_targets() {
            if let Some(key) = self.output_of_view(target.view) {
                backend.add_target(key, target)?;
            }
        }
        for id in self.renderer.take_retired() {
            backend.remove_target(id);
        }
        for presentation in presentations {
            if let Some(key) = self.output_of_view(presentation.view) {
                backend.present(key, presentation)?;
            }
        }
        Ok(())
    }

    fn output_of_view(&self, view: u32) -> Option<u32> {
        self.outputs
            .iter()
            .find(|output| output.view == view)
            .map(Output::key)
    }

    fn update_scene(&mut self) -> Result<bool, Error> {
        self.damaged = false;
        self.sync_board();
        self.advance_motions();
        if self.snapshots_pending() {
            self.renderer.begin()?;
            self.take_snapshots()?;
        }
        self.prepare_tile_preview()?;
        self.prepare_flash()?;
        self.prepare_board_grid()?;
        self.prepare_annotation()?;
        self.prepare_countdown()?;
        let (elements, wallpaper) = self.build_scene();
        if self.wallpaper_changed(&elements[..wallpaper]) {
            for output in &mut self.outputs {
                output.wallpaper_changed = true;
            }
        }
        self.changed_windows(&elements);
        let (mut damage, layout_changed) = self.scene_damage(&elements);
        if self.scene.scheme != self.scheme {
            self.scene.scheme = self.scheme;
            damage.extend(
                elements
                    .iter()
                    .filter(|element| element.glass.is_some())
                    .map(Element::bounds),
            );
        }
        self.scene.elements = elements;
        self.scene.wallpaper = wallpaper;
        self.scene_changed_under_pointer(&damage);
        self.scene.frosting = self.frosting();
        self.tell_input_popups();
        if std::mem::take(&mut self.boards.refresh_scale) || layout_changed {
            self.update_surface_outputs();
            self.refresh_feedback();
        }
        let zoom = self.zoom();
        for output in &mut self.outputs {
            let bounds = output.rect();
            output.damage.extend(
                damage
                    .iter()
                    .map(|&rect| zoom.map_or(rect, |view| view.on_screen(rect)))
                    .map(|rect| rect.intersect(bounds))
                    .filter(|rect| !rect.is_empty()),
            );
            if output.damage.len() > MAX_RECTS {
                let compact: Damage = output.damage.drain(..).collect();
                output.damage.extend_from_slice(compact.regions());
            }
        }
        Ok(layout_changed)
    }

    pub(crate) fn items_for(&self, output: &Output, lifted_too: bool) -> Vec<DrawItem> {
        let (origin, scale, bounds) = match self.zoom() {
            Some(view) => {
                let origin = view.origin_for(output.rect());
                (
                    (origin.0 as f32, origin.1 as f32),
                    (output.scale * view.factor) as f32,
                    view.shows(output.rect()),
                )
            }
            None => (
                (output.origin.0 as f32, output.origin.1 as f32),
                output.scale as f32,
                output.rect(),
            ),
        };
        let main = self.main_output().map(Output::key);
        let place = |area: Area| area.translate(-origin.0, -origin.1).scale(scale);
        let wallpaper_shift = if main == Some(output.key()) {
            self.scene.elements[..self.scene.wallpaper]
                .iter()
                .find(|e| e.lane.is_some())
                .map_or(0., |e| e.motion.offset.0 / output.rect().width() as f32)
        } else {
            0.
        };
        let target_windows = self.visuals.has_targets();
        let mut below = 0;
        let mut items: Vec<_> = self
            .scene
            .elements
            .iter()
            .enumerate()
            .filter(|(_, element)| {
                element.motion.opacity > 0.0
                    && !element.bounds().intersect(bounds).is_empty()
                    && (element.lane.is_none() || main == Some(output.key()))
                    && (lifted_too
                        || element.copy.is_some()
                        || !self.lifted_on(output, &element.surface))
            })
            .map(|(index, element)| {
                if index < self.scene.wallpaper {
                    below += 1;
                }
                let shape = element
                    .look
                    .zip(element.outline())
                    .and_then(|(look, area)| {
                        let scale = match element.shaped {
                            Some(_) => 1.0,
                            None => element.motion.smaller_scale(),
                        };
                        look.shape(area, scale)
                    });
                DrawItem {
                    texture: element.texture,
                    spin: [1., 0.],
                    pixelated: false,
                    bar: element.window.is_none()
                        && !self.visuals.layers_empty()
                        && self.visuals.on_bar(
                            output.key(),
                            f64::from(element.rect.x0 - output.origin.0)
                                + f64::from(element.rect.width()) * 0.5,
                            f64::from(element.rect.y0 - output.origin.1)
                                + f64::from(element.rect.height()) * 0.5,
                        )
                        && self
                            .windows
                            .layers
                            .iter()
                            .any(|layer| layer.surface == element.surface),
                    effect: if target_windows || !self.motions.ghosts.is_empty() {
                        self.transition_effect(element)
                    } else {
                        None
                    },
                    window: if target_windows {
                        element
                            .window
                            .as_ref()
                            .and_then(|id| self.windows.window(id))
                            .map(|w| w.listing.identifier.clone())
                    } else {
                        None
                    },
                    destination: place(element.shown()),
                    source: element.source,
                    edge: element.edge,
                    opacity: element.motion.opacity,
                    dim: element.dim,
                    glass: element.glass.as_ref().map(|glass| {
                        let scheme = glass.scheme.unwrap_or(self.scheme);
                        let (tint, blend) = self.palette.maris(scheme);
                        let shown = |rect: Rect| place(element.motion.apply(Area::of(rect)));
                        let mut pieces = Vec::with_capacity(
                            glass.pieces.len() + usize::from(glass.drop.is_some()),
                        );
                        pieces.extend(glass.pieces.iter().map(|piece| GlassPiece {
                            rect: shown(piece.rect).bounds(),
                            radius: piece.radius * scale,
                            round: piece.round,
                            shade: piece.shade,
                        }));
                        let drop = glass.drop.and_then(|drop| {
                            let rect = drop.placed(element, glass.pieces.first()?.rect)?;
                            GlassDrop {
                                rect: shown(rect).bounds(),
                                side: drop.side,
                                tip: drop.tip,
                                progress: drop.progress,
                            }
                            .join(&mut pieces)
                        });
                        GlassDraw {
                            fade: glass.fade,
                            material: glass.material,
                            wallpaper: glass.wallpaper,
                            wallpaper_shift: if glass.wallpaper { wallpaper_shift } else { 0. },
                            lenses: glass
                                .lenses
                                .iter()
                                .map(|lens| GlassLens {
                                    area: shown(lens.rect),
                                    radius: lens.radius * scale,
                                    round: lens.round,
                                    clip: shown(lens.clip).bounds(),
                                    strength: lens.strength,
                                })
                                .collect(),
                            staged: None,
                            pieces,
                            drop,
                            shade: scheme.glass_shade(),
                            tint,
                            blend,
                            opacity: element.motion.opacity,
                            scale,
                            frost: self.glass_choice.rina_frost,
                        }
                    }),
                    shape: shape.map(|shape| placed_shape(shape, origin, scale)),
                    shadow: element
                        .look
                        .filter(|_| element.shadow)
                        .and_then(|look| look.shadow(element.motion))
                        .map(|shadow| placed_shadow(shadow, origin, scale)),
                    see_through: element.look.and_then(|look| look.see_through_draw(element)),
                }
            })
            .collect();
        if !self.lock.locked {
            self.visuals.draw(output, place, &mut items, below);
            self.draw_layers(output, place, &mut items, below);
        }
        items
    }

    pub(crate) fn wallpaper_for(&self, output: &Output) -> Vec<DrawItem> {
        let scale = output.scale as f32;
        let origin = (output.origin.0 as f32, output.origin.1 as f32);
        let bounds = output.rect();
        super::slide::wallpaper_layers(&self.scene.elements[..self.scene.wallpaper])
            .filter(|element| !element.rect.intersect(bounds).is_empty())
            .map(|element| DrawItem {
                opacity: element.motion.opacity,
                ..DrawItem::plain(
                    element.texture,
                    Area::of(element.rect)
                        .translate(-origin.0, -origin.1)
                        .scale(scale),
                    element.source,
                )
            })
            .collect()
    }

    fn wallpaper_changed(&self, wallpaper: &[Element]) -> bool {
        let mut before =
            super::slide::wallpaper_layers(&self.scene.elements[..self.scene.wallpaper]);
        for new in super::slide::wallpaper_layers(wallpaper) {
            let Some(old) = before.next() else {
                return true;
            };
            if old.surface != new.surface
                || old.texture != new.texture
                || old.rect != new.rect
                || old.source != new.source
                || old.motion.opacity != new.motion.opacity
                || self
                    .surfaces
                    .get(&new.surface)
                    .is_some_and(|surface| !surface.damage.is_empty())
            {
                return true;
            }
        }
        before.next().is_some()
    }

    fn upload(&mut self, id: &ObjectId) -> Result<(), Error> {
        let Some(surface) = self.surfaces.get_mut(id) else {
            return Ok(());
        };
        let Some(Attached::Shm(buffer)) = &surface.attached else {
            return Ok(());
        };
        let damage = std::mem::take(&mut surface.upload);
        if let (Some(content), Some(BufferData::Shm(shm))) =
            (surface.content, buffer.data::<BufferData>())
        {
            let height = content.buffer_size.1 as i32;
            let bounds = Rect::new(0, 0, content.buffer_size.0 as i32, height);
            let max_y = damage
                .iter()
                .map(|rect| rect.intersect(bounds))
                .filter(|rect| !rect.is_empty())
                .map(|rect| rect.y1)
                .max()
                .unwrap_or(0);
            if max_y > 0 {
                let byte_len = max_y as usize * shm.stride as usize;
                let renderer = &mut self.renderer;
                if let Some(result) = shm.pool.read_range(shm.offset, byte_len, |bytes| {
                    renderer.upload(
                        content.texture,
                        &ShmUpload {
                            pixels: bytes,
                            stride: shm.stride,
                            damage: &damage,
                        },
                    )
                }) {
                    result?;
                }
            }
        }
        Ok(())
    }

    fn track_frame(&mut self, fence: OwnedFd) -> Result<(), Error> {
        let token = self.poller.own(fence.try_clone()?)?;
        self.frame_tokens.insert(token);
        self.visuals.monitor.submitted(token);
        self.frame_fences.push_back((self.renderer.serial(), fence));
        while self.frame_fences.len() > KEPT_FENCES {
            self.frame_fences.pop_front();
        }
        Ok(())
    }

    pub(crate) fn frame_finished(&mut self, token: u64) -> bool {
        if !self.frame_tokens.remove(&token) {
            return false;
        }
        self.check_effects(token);
        self.poller.forget(token);
        self.release_finished();
        self.deliver_captures();
        self.deliver_sheet_samples();
        true
    }
}
