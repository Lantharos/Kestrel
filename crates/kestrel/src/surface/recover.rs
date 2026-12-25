use std::collections::{HashMap, HashSet};

use wayland_server::Resource;
use wayland_server::protocol::wl_buffer::WlBuffer;

use crate::Error;
use crate::backend::Backend;
use crate::rect::Rect;
use crate::render::TextureId;
use crate::render::texture::{LostTexture, Source};
use crate::state::State;
use crate::surface::{Attached, BufferData};

impl State {
    pub(crate) fn recover_gpu(&mut self, backend: &mut Backend) -> Result<(), Error> {
        eprintln!("kestrel: the GPU was reset, starting over on a new device");
        self.health.set_recovering(true);
        let lost = self.renderer.recover()?;
        for id in self.renderer.take_retired() {
            backend.remove_target(id);
        }
        let buffers: HashMap<TextureId, WlBuffer> = self
            .dmabuf_textures
            .iter()
            .filter_map(|(id, &texture)| {
                Some((texture, WlBuffer::from_id(&self.display, id.clone()).ok()?))
            })
            .collect();
        let gone: HashSet<TextureId> = lost
            .iter()
            .filter(|texture| !self.restore_texture(texture, &buffers))
            .map(|texture| texture.id)
            .collect();
        for &texture in &gone {
            self.renderer.textures.forget(texture);
        }
        self.motions.ghosts.clear();
        self.motions.morphs.clear();
        self.dmabuf_textures
            .retain(|_, texture| !gone.contains(texture));
        self.orphaned_textures
            .retain(|texture| !gone.contains(texture));
        for surface in self.surfaces.values_mut() {
            if surface
                .shm_texture
                .is_some_and(|texture| gone.contains(&texture))
            {
                surface.shm_texture = None;
            }
            match surface.content {
                Some(content) if gone.contains(&content.texture) => surface.content = None,
                Some(content) if matches!(surface.attached, Some(Attached::Shm(_))) => {
                    let (width, height) = content.buffer_size;
                    surface.upload = vec![Rect::new(0, 0, width as i32, height as i32)];
                }
                _ => {}
            }
            if let Some(content) = surface.content {
                self.renderer
                    .textures
                    .orient(content.texture, surface.transform);
            }
        }
        self.forget_countdown();
        self.upload_software_cursor_again();
        self.frame_fences.clear();
        self.release_finished();
        for output in &mut self.outputs {
            output.damage_all();
        }
        self.color.redo();
        self.damaged = true;
        self.health.set_recovering(false);
        Ok(())
    }

    fn restore_texture(
        &mut self,
        texture: &LostTexture,
        buffers: &HashMap<TextureId, WlBuffer>,
    ) -> bool {
        match texture.source {
            Source::Shm => {
                (self.holds_shm(texture.id) || self.software_cursor_texture() == Some(texture.id))
                    && self.renderer.restore_shm(texture).is_ok()
            }
            Source::Dmabuf => match buffers
                .get(&texture.id)
                .and_then(|buffer| buffer.data::<BufferData>())
            {
                Some(BufferData::Dmabuf(dmabuf)) => self
                    .renderer
                    .restore_dmabuf(texture.id, &dmabuf.params)
                    .inspect_err(|error| {
                        eprintln!("kestrel: could not import a window again: {error}")
                    })
                    .is_ok(),
                _ => false,
            },
            Source::Snapshot => false,
        }
    }

    fn holds_shm(&self, texture: TextureId) -> bool {
        self.surfaces.values().any(|surface| {
            surface.content.is_some_and(|content| content.texture == texture)
                && matches!(&surface.attached, Some(Attached::Shm(buffer)) if buffer.data::<BufferData>().is_some())
        })
    }
}
