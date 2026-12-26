use crate::rect::Rect;
use crate::render::draw::glass::{BlurFrame, GlassCut, RELEASED, pass, texel};
use crate::render::draw::{ATTACHMENT, Draw, SAMPLED};
use crate::render::glass::Level;
use crate::render::{DrawItem, GlassDraw, Material};

impl Draw<'_> {
    pub(crate) fn frost(&mut self, items: &[DrawItem], clear: [f32; 4]) {
        let frosted = &self
            .blur
            .as_ref()
            .expect("frosting needs blur images")
            .frosted;
        let wallpaper = BlurFrame::from(
            frosted
                .clear
                .as_ref()
                .expect("frosting has a clear wallpaper"),
        );
        let blurred = [
            (frosted.luca.as_ref().map(BlurFrame::from), Material::Luca),
            (frosted.maris.as_ref().map(BlurFrame::from), Material::Maris),
        ];
        let whole = Rect::new(0, 0, wallpaper.size.0 as i32, wallpaper.size.1 as i32);
        self.barrier(wallpaper.image, &RELEASED, &ATTACHMENT);
        self.paint(items, wallpaper.image, wallpaper.view, &[whole], clear);
        self.barrier(wallpaper.image, &ATTACHMENT, &SAMPLED);
        let output = Rect::new(0, 0, whole.width() * 2, whole.height() * 2);
        for (target, material) in blurred {
            let Some(target) = target else { continue };
            self.blur_chain(
                wallpaper.view,
                wallpaper.size,
                output,
                output,
                1..material.levels(),
            );
            let blur = self.blur.as_ref().expect("frosting needs blur images");
            let (source, source_size) = (blur.levels[1].view, blur.levels[1].size);
            self.barrier(target.image, &RELEASED, &ATTACHMENT);
            self.begin(target.view, target.size, whole, None);
            self.bind_source(self.renderer.pipelines.up, source);
            self.push(bytemuck::bytes_of(&pass(
                target.size,
                texel(source_size, 0.5),
                whole,
                [0.0; 4],
                None,
            )));
            unsafe { self.renderer.gpu.device.cmd_end_rendering(self.cmd) };
            self.barrier(target.image, &ATTACHMENT, &SAMPLED);
        }
    }

    pub(in crate::render::draw) fn frosted_glass(
        &mut self,
        glass: &GlassDraw,
        pieces: &[GlassCut],
    ) {
        let frosted = &self
            .blur
            .as_ref()
            .expect("glass frames create blur images first")
            .frosted;
        let level = |level: Option<&Level>| {
            let level = level.expect("wallpaper glass has its frosted wallpaper");
            (level.view, level.size)
        };
        match glass.material {
            Material::Luca => {
                let (view, size) = level(frosted.luca.as_ref());
                self.shade(view, size, glass, pieces);
            }
            Material::Maris => {
                let (view, size) = level(frosted.maris.as_ref());
                self.shade(view, size, glass, pieces);
            }
            Material::Rina => {
                let (clear, size) = level(frosted.clear.as_ref());
                let frost = if glass.frost > 0.0 {
                    level(frosted.luca.as_ref()).0
                } else {
                    clear
                };
                self.draw_rina(clear, frost, size, glass, pieces);
            }
        }
    }
}
