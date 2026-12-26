use ash::vk;

use crate::rect::Rect;
use crate::render::DrawItem;
use crate::render::draw::{ATTACHMENT, Access, Draw, SAMPLED, SHARED, access, attachment};
use crate::render::texture::{Layout, Source, TextureId};

const FRESH: Access = access(
    vk::ImageLayout::UNDEFINED,
    vk::PipelineStageFlags2::NONE,
    vk::AccessFlags2::NONE,
    vk::QUEUE_FAMILY_IGNORED,
);

impl Draw<'_> {
    pub(crate) fn snapshot(&mut self, items: &[DrawItem], into: TextureId) {
        let target = self.renderer.textures.get(into);
        let (image, view, size) = (target.image, target.view, target.size);
        let before = if target.layout == Layout::Sampled {
            &SAMPLED
        } else {
            &FRESH
        };
        self.draw_items(items, image, view, size, (before, &ATTACHMENT, &SAMPLED));
        self.renderer.textures.changed(into);
        let snapshot = self.renderer.textures.get_mut(into);
        snapshot.layout = Layout::Sampled;
        snapshot.last_used = self.renderer.serial;
    }

    pub(crate) fn freeze(&mut self, items: &[DrawItem], into: TextureId, clear: [f32; 4]) {
        let target = self.renderer.textures.get(into);
        let (image, view, size) = (target.image, target.view, target.size);
        self.barrier(image, &FRESH, &ATTACHMENT);
        self.paint(
            items,
            image,
            view,
            &[Rect::new(0, 0, size.0 as i32, size.1 as i32)],
            clear,
        );
        self.barrier(image, &ATTACHMENT, &SAMPLED);
        let frozen = self.renderer.textures.get_mut(into);
        frozen.layout = Layout::Sampled;
        frozen.last_used = self.renderer.serial;
    }

    pub(crate) fn snapshot_into(
        &mut self,
        items: &[DrawItem],
        image: vk::Image,
        view: vk::ImageView,
        size: (u32, u32),
    ) {
        let drawn = attachment(self.renderer.gpu.family);
        self.draw_items(items, image, view, size, (&FRESH, &drawn, &SHARED));
    }

    fn draw_items(
        &mut self,
        items: &[DrawItem],
        image: vk::Image,
        view: vk::ImageView,
        size: (u32, u32),
        (before, drawn, after): (&Access, &Access, &Access),
    ) {
        let mut imported: Vec<TextureId> = items
            .iter()
            .flat_map(|item| item.textures())
            .filter(|&id| self.renderer.textures.get(id).source == Source::Dmabuf)
            .collect();
        imported.sort_unstable();
        imported.dedup();
        self.acquire_all(&imported);
        self.barrier(image, before, &ATTACHMENT);
        self.begin(
            view,
            size,
            Rect::new(0, 0, size.0 as i32, size.1 as i32),
            Some([0.0; 4]),
        );
        for item in items {
            if !self.filled(item) {
                continue;
            }
            if let Some(shadow) = item.shadow {
                self.shadow(shadow);
            }
            self.texture(item);
        }
        unsafe { self.renderer.gpu.device.cmd_end_rendering(self.cmd) };
        self.barrier(image, drawn, after);
        self.release_all(&imported);
        let serial = self.renderer.serial;
        for item in items {
            for id in item.textures() {
                self.renderer.textures.get_mut(id).last_used = serial;
            }
        }
    }
}
