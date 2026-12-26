use crate::Error;
use crate::gpu::unless_lost;
use crate::rect::Rect;
use crate::render::draw::Draw;
use crate::render::output::View;
use crate::render::{DrawItem, Renderer, TextureId, Wallpaper, glass};

impl Renderer {
    pub(crate) fn snapshot(
        &mut self,
        items: &[DrawItem],
        size: (u32, u32),
    ) -> Result<TextureId, Error> {
        let texture = self.textures.create_snapshot(&self.gpu, size)?;
        self.flush_copies();
        Draw::new(self, size, None).snapshot(items, texture);
        Ok(texture)
    }

    pub(crate) fn redraw_snapshot(
        &mut self,
        items: &[DrawItem],
        size: (u32, u32),
        texture: &mut TextureId,
    ) -> Result<(), Error> {
        if self.textures.get(*texture).size != size {
            let redrawn = self.snapshot(items, size)?;
            self.textures.remove(std::mem::replace(texture, redrawn));
        } else {
            self.flush_copies();
            Draw::new(self, size, None).snapshot(items, *texture);
        }
        Ok(())
    }

    pub(crate) fn freeze(
        &mut self,
        id: u32,
        items: &[DrawItem],
        wallpaper: &Wallpaper,
        clear: [f32; 4],
    ) -> Result<Option<TextureId>, Error> {
        let mut view = self.views.remove(&id).expect("outputs keep their view");
        let frozen = self.freeze_view(&mut view, items, wallpaper, clear);
        self.views.insert(id, view);
        frozen
    }

    fn freeze_view(
        &mut self,
        view: &mut View,
        items: &[DrawItem],
        wallpaper: &Wallpaper,
        clear: [f32; 4],
    ) -> Result<Option<TextureId>, Error> {
        if view.targets.is_empty() {
            return Ok(None);
        }
        let logical = view.logical();
        let Ok(texture) = unless_lost(self.textures.create_snapshot(&self.gpu, logical))? else {
            return Ok(None);
        };
        self.flush_copies();
        let glass = self.ready_glass(view, items, wallpaper, clear)?;
        let full = Rect::new(0, 0, logical.0 as i32, logical.1 as i32);
        let panes = glass::panes(&self.textures, items, full, clear);
        let mut draw = Draw::new(self, logical, view.blur.as_mut().filter(|_| glass));
        draw.panes = &panes;
        draw.freeze(items, texture, clear);
        Ok(Some(texture))
    }
}
