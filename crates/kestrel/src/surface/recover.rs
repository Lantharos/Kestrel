use std::collections::HashSet;

use wayland_server::Resource;

use crate::Error;
use crate::backend::Backend;
use crate::rect::Rect;
use crate::render::TextureId;
use crate::render::texture::{LostTexture, Source};
use crate::state::State;
use crate::surface::{Attached, BufferData};

impl State {
    pub(crate) fn recover_gpu(&mut self, backend: &mut Backend) -> Result<(), Error> {
        eprintln!("kestrel: starting over on a new GPU device");
        self.health.set_recovering(true);
        self.finish_writing();
        let lost = self.renderer.recover()?;
        for id in self.renderer.take_retired() {
            backend.remove_target(id);
        }
        let gone: HashSet<TextureId> = lost
            .iter()
            .filter(|texture| !self.restore_texture(texture))
            .map(|texture| texture.id)
            .collect();
        for &texture in &gone {
            self.renderer.textures.forget(texture);
        }
        self.motions.ghosts.clear();
        self.motions.morphs.clear();
        self.dmabufs.retain(|texture, _| !gone.contains(texture));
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
                    surface.stalled = false;
                }
                _ => {}
            }
            if let Some(content) = surface.content {
                self.renderer
                    .textures
                    .orient(content.texture, content.laid(surface.transform));
            }
        }
        self.scene.forget(&gone);
        self.forget_countdown();
        self.tile_preview.forget_picture();
        self.flash.forget_picture();
        self.boards.forget_grid();
        self.annotation.forget_pictures();
        self.orientation.forget_turning();
        self.visuals.forget_pictures();
        self.upload_software_cursor_again();
        self.draw_pointers_again();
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

    fn restore_texture(&mut self, texture: &LostTexture) -> bool {
        match texture.source {
            Source::Shm => {
                (self.holds_shm(texture.id) || self.software_cursor_texture() == Some(texture.id))
                    && self.renderer.restore_shm(texture).is_ok()
            }
            Source::Dmabuf => self.dmabufs.get(&texture.id).is_some_and(|dmabuf| {
                self.renderer
                    .restore_dmabuf(texture.id, &dmabuf.params)
                    .inspect_err(|error| {
                        eprintln!("kestrel: could not import a window again: {error}")
                    })
                    .is_ok()
            }),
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
