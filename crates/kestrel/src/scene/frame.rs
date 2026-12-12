use std::os::fd::OwnedFd;

use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use crate::Error;
use crate::host::{Dmabuf, Host};
use crate::rect::Area;
use crate::render::texture::ShmUpload;
use crate::render::{DrawItem, GlassDraw, GlassPiece};
use crate::scene::look::{scaled_shadow, scaled_shape};
use crate::state::State;
use crate::surface::{Attached, BufferData};

const CLEAR: [f32; 4] = [0.07, 0.07, 0.08, 1.0];
const KEPT_FENCES: usize = 3;

impl State {
    pub(crate) fn render(&mut self, host: &mut Host) -> Result<(), Error> {
        if !self.damaged {
            return Ok(());
        }
        self.damaged = false;
        self.advance_motions();
        let snapshotting = self.snapshots_pending();
        if snapshotting {
            self.renderer.begin()?;
            self.take_snapshots()?;
        }
        let elements = self.build_scene();
        let (mut damage, wallpaper_changed) = self.scene_damage(&elements);
        if self.scene.scheme != self.scheme {
            self.scene.scheme = self.scheme;
            damage.extend(
                elements
                    .iter()
                    .filter(|element| element.glass.is_some())
                    .map(|element| element.bounds()),
            );
        }
        self.scene.elements = elements;
        self.enter_new_surfaces();
        let uploads: Vec<ObjectId> = self
            .surfaces
            .iter()
            .filter(|(_, surface)| matches!(surface.attached, Some(Attached::Shm(_))))
            .map(|(id, _)| id.clone())
            .collect();
        if damage.is_empty() && uploads.is_empty() && !snapshotting {
            return Ok(());
        }
        if !snapshotting {
            self.renderer.begin()?;
        }
        for id in uploads {
            self.upload(&id)?;
        }
        let scale = self.output.scale as f32;
        let shade = self.scheme.glass_shade();
        let items: Vec<DrawItem> = self
            .scene
            .elements
            .iter()
            .map(|element| {
                let shape = element.look.and_then(|look| look.shape(element.motion));
                DrawItem {
                    texture: element.texture,
                    destination: element.shown().scale(scale),
                    source: element.source,
                    opacity: element.motion.opacity,
                    background: element.background,
                    glass: element.glass.as_ref().map(|(material, pieces)| GlassDraw {
                        material: *material,
                        pieces: pieces
                            .iter()
                            .map(|piece| GlassPiece {
                                rect: element
                                    .motion
                                    .apply(Area::of(piece.rect))
                                    .scale(scale)
                                    .bounds(),
                                radius: piece.radius * scale,
                                round: piece.round,
                            })
                            .collect(),
                        shade,
                    }),
                    shape: shape.map(|shape| scaled_shape(shape, scale)),
                    shadow: element
                        .look
                        .filter(|_| element.shadow)
                        .and_then(|look| look.shadow(element.motion))
                        .map(|shadow| scaled_shadow(shadow, scale)),
                }
            })
            .collect();
        let damage: Vec<_> = damage
            .into_iter()
            .map(|rect| self.output.damage_to_physical(rect))
            .collect();
        let (presentation, fence) =
            self.renderer
                .render(&items, &damage, CLEAR, wallpaper_changed)?;
        self.track_frame(fence)?;
        for target in self.renderer.take_new_targets() {
            host.add_buffer(
                target.id,
                Dmabuf {
                    size: target.size,
                    fourcc: target.fourcc,
                    modifier: target.modifier,
                    planes: target
                        .planes
                        .iter()
                        .map(|plane| (plane.offset, plane.stride))
                        .collect(),
                    fd: target.memory,
                },
                target.timeline,
            );
        }
        for id in self.renderer.take_retired() {
            host.remove_buffer(id);
        }
        if let Some(presentation) = presentation {
            host.present(
                presentation.target,
                presentation.acquire,
                presentation.release,
                &presentation.damage,
            );
        }
        Ok(())
    }

    fn upload(&mut self, id: &ObjectId) -> Result<(), Error> {
        let Some(surface) = self.surfaces.get_mut(id) else {
            return Ok(());
        };
        let Some(Attached::Shm(buffer)) = surface.attached.take() else {
            return Ok(());
        };
        let damage = std::mem::take(&mut surface.upload);
        if let (Some(content), Some(BufferData::Shm(shm))) =
            (surface.content, buffer.data::<BufferData>())
            && !damage.is_empty()
        {
            let renderer = &mut self.renderer;
            shm.pool.with_bytes(|bytes| {
                renderer.upload(
                    content.texture,
                    &ShmUpload {
                        pixels: &bytes[shm.offset..],
                        stride: shm.stride,
                        damage: &damage,
                    },
                )
            })?;
        }
        buffer.release();
        Ok(())
    }

    fn track_frame(&mut self, fence: OwnedFd) -> Result<(), Error> {
        let token = self.poller.own(fence.try_clone()?)?;
        self.frame_tokens.insert(token);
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
        self.poller.forget(token);
        self.release_finished();
        true
    }

    pub(crate) fn send_frame_callbacks(&mut self) {
        let time = self.now();
        for element in &self.scene.elements {
            if let Some(surface) = self.surfaces.get_mut(&element.surface) {
                for callback in surface.callbacks.drain(..) {
                    callback.done(time);
                }
            }
        }
    }

    pub(crate) fn wants_frame(&self) -> bool {
        self.animating()
            || self.scene.elements.iter().any(|element| {
                self.surfaces
                    .get(&element.surface)
                    .is_some_and(|surface| !surface.callbacks.is_empty())
            })
    }

    fn enter_new_surfaces(&mut self) {
        let scale = self.output.integer_scale();
        for element in &self.scene.elements {
            let Some(surface) = self.surfaces.get_mut(&element.surface) else {
                continue;
            };
            if surface.entered {
                continue;
            }
            surface.entered = true;
            for output in &self.output.resources {
                if output.id().same_client_as(&surface.resource.id()) {
                    surface.resource.enter(output);
                }
            }
            if surface.resource.version() >= 6 {
                surface.resource.preferred_buffer_scale(scale);
            }
        }
    }

    pub(crate) fn output_changed(
        &mut self,
        size: (u32, u32),
        physical: (u32, u32),
        scale_120: u32,
    ) -> Result<(), Error> {
        let scale_changed = scale_120 != self.output.scale_120;
        self.output.size = (size.0 as i32, size.1 as i32);
        self.output.physical = (physical.0 as i32, physical.1 as i32);
        self.output.scale_120 = scale_120;
        self.output.scale = f64::from(scale_120) / 120.0;
        self.renderer.resize(physical)?;
        self.output.changed();
        if scale_changed {
            let scale = self.output.integer_scale();
            for surface in self.surfaces.values() {
                if let Some(fractional) = &surface.fractional_scale {
                    fractional.preferred_scale(scale_120);
                }
                if surface.entered && surface.resource.version() >= 6 {
                    surface.resource.preferred_buffer_scale(scale);
                }
            }
        }
        self.arrange();
        self.fit_windows();
        self.damaged = true;
        Ok(())
    }
}
