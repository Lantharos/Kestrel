use wayland_server::Resource;
use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_output::Transform;

use crate::Error;
use crate::backend::Backend;
use crate::capture::Source;
use crate::output::Output;
use crate::rect::Area;
use crate::state::State;
use crate::surface::{Attached, BufferData};

const WHOLE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

impl State {
    pub(crate) fn alone_on(&self, output: &Output) -> Option<&ObjectId> {
        if output.transform != Transform::Normal || self.zoom().is_some() {
            return None;
        }
        let bounds = output.rect();
        let top = self
            .scene
            .elements
            .iter()
            .rev()
            .find(|element| !element.bounds().intersect(bounds).is_empty())?;
        let plain = top.rect == bounds
            && top.shown() == Area::of(top.rect)
            && top.motion.opacity >= 1.0
            && top.glass.is_none()
            && top.copy.is_none()
            && top.edge.is_none()
            && top.source == WHOLE
            && top.dim == 0.0
            && top
                .look
                .is_none_or(|look| !look.rounded() && look.see_through.is_none());
        if !plain {
            return None;
        }
        let surface = self.surfaces.get(&top.surface)?;
        if surface.content?.texture != top.texture {
            return None;
        }
        let opaque = self.renderer.textures.get(top.texture).format.opaque
            || surface.opaque.as_ref().is_some_and(|region| {
                let (x, y) = top.crop_offset;
                region.covers(crate::rect::Rect::new(
                    x,
                    y,
                    bounds.width(),
                    bounds.height(),
                ))
            });
        opaque.then_some(&top.surface)
    }

    pub(in crate::scene) fn scan_out(
        &mut self,
        backend: &mut Backend,
        index: usize,
    ) -> Result<bool, Error> {
        let output = &self.outputs[index];
        if !matches!(backend, Backend::Native(_))
            || self.visuals.above(output.key())
            || self.captures.watch(&Source::Output(output.key()))
            || self.color.drawn_by_shader(output.key())
        {
            return Ok(false);
        }
        let Some(surface) = self.alone_on(output).and_then(|id| self.surfaces.get(id)) else {
            return Ok(false);
        };
        let (Some(content), Some(Attached::Dmabuf { buffer, .. })) =
            (surface.content, &surface.attached)
        else {
            return Ok(false);
        };
        let Some(BufferData::Dmabuf(dmabuf)) = buffer.data::<BufferData>() else {
            return Ok(false);
        };
        if content.buffer_size != output.info.mode
            || !self.renderer.textures.lies_upright(content.texture)
        {
            return Ok(false);
        }
        let (key, view) = (output.key(), output.view);
        let buffer = content.texture.raw();
        if !backend.scan_out(key, buffer, &dmabuf.params, surface.tears)? {
            return Ok(false);
        }
        if !self.scanned.contains(&(key, buffer)) {
            self.scanned.push((key, buffer));
        }
        self.renderer.invalidate_view(view);
        self.queue_presentation(index, crate::health::FramePath::Scanout);
        let output = &mut self.outputs[index];
        output.damage.clear();
        output.recolored = false;
        output.lifted.clear();
        output.pace.direct = true;
        Ok(true)
    }

    pub(crate) fn on_screen(&self, attached: &Attached) -> Option<u64> {
        let Some(BufferData::Dmabuf(dmabuf)) = attached.buffer().data::<BufferData>() else {
            return None;
        };
        let key = dmabuf.texture.raw();
        self.scanned
            .iter()
            .any(|&(_, scanned)| scanned == key)
            .then_some(key)
    }

    pub(crate) fn left_screen(&mut self, output: u32, buffer: u64) {
        self.scanned.retain(|&scanned| scanned != (output, buffer));
        if self.scanned.iter().any(|&(_, scanned)| scanned == buffer) {
            return;
        }
        let (free, held) = std::mem::take(&mut self.held)
            .into_iter()
            .partition(|(key, ..)| *key == buffer);
        self.held = held;
        for (_, attached, last_used) in free {
            self.release(attached, last_used);
        }
        let orphaned = self
            .orphaned_textures
            .iter()
            .find(|texture| texture.raw() == buffer);
        if let Some(&texture) = orphaned {
            self.retire_texture(texture);
        }
    }

    pub(crate) fn scanned_off(&mut self, output: u32) {
        let buffers: Vec<u64> = self
            .scanned
            .iter()
            .filter(|&&(scanned, _)| scanned == output)
            .map(|&(_, buffer)| buffer)
            .collect();
        for buffer in buffers {
            self.left_screen(output, buffer);
        }
    }

    pub(in crate::scene) fn forget_scanouts(&mut self, backend: &mut Backend) {
        for buffer in self.forgotten_buffers.drain(..) {
            backend.forget_client(buffer);
        }
    }
}
