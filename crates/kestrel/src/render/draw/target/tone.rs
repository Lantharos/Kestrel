use crate::rect::Rect;
use crate::render::TitlebarEdge;
use crate::render::draw::{ATTACHMENT, Draw, SAMPLED};
use crate::render::pipeline::{SurfaceDraw, UPRIGHT};
use crate::render::texture::{Source, TextureId};

#[derive(Clone, Copy)]
pub(crate) struct Blend {
    pub(crate) toward: f32,
    pub(crate) release: f32,
}

impl Draw<'_> {
    pub(crate) fn tone(&mut self, edge: TitlebarEdge, into: TextureId, blend: Blend) {
        let textures = &self.renderer.textures;
        let (above, before) = (textures.get(edge.texture), textures.get(edge.tone).view);
        let target = textures.get(into);
        let (image, view, size) = (target.image, target.view, target.size);
        let (picture, sample) = (above.view, edge.sample(textures));
        let imported: &[TextureId] = match above.source {
            Source::Dmabuf => &[edge.texture],
            Source::Shm | Source::Snapshot => &[],
        };
        self.acquire_all(imported);
        self.barrier(image, &SAMPLED, &ATTACHMENT);
        let area = Rect::new(0, 0, size.0 as i32, size.1 as i32);
        self.begin(view, size, area, Some([0.0; 4]));
        self.bind_sources(self.renderer.pipelines.tone, before, picture, false);
        self.push(bytemuck::bytes_of(&SurfaceDraw {
            output: [size.0 as f32, size.1 as f32],
            destination: [0.0, 0.0, size.0 as f32, size.1 as f32],
            source: [0.0, 0.0, 1.0, 1.0],
            spin: UPRIGHT,
            opacity: blend.toward,
            dim: blend.release,
            sample,
            ..bytemuck::Zeroable::zeroed()
        }));
        unsafe { self.renderer.gpu.device.cmd_end_rendering(self.cmd) };
        self.barrier(image, &ATTACHMENT, &SAMPLED);
        self.release_all(imported);
        let serial = self.renderer.serial;
        self.renderer.textures.changed(into);
        for id in [edge.texture, edge.tone, into] {
            self.renderer.textures.get_mut(id).last_used = serial;
        }
    }
}
