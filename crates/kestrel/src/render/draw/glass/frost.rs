use crate::rect::Rect;
use crate::render::draw::glass::{BlurFrame, GlassCut, RELEASED, pass, texel};
use crate::render::draw::{ATTACHMENT, Draw, SAMPLED};
use crate::render::glass::{Blurring, Level};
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
        let whole_frost = [
            (frosted.luca.as_ref(), Material::Luca),
            (frosted.maris.as_ref(), Material::Maris),
        ];
        let blurred: Vec<(BlurFrame, Blurring)> = whole_frost
            .into_iter()
            .filter_map(|(level, material)| Some((level?, material.blurring(1.0))))
            .chain(
                frosted
                    .rina
                    .iter()
                    .map(|(frost, level)| (level, Material::Rina.blurring(*frost))),
            )
            .map(|(level, blurring)| (BlurFrame::from(level), blurring))
            .collect();
        let whole = Rect::new(0, 0, wallpaper.size.0 as i32, wallpaper.size.1 as i32);
        self.barrier(wallpaper.image, &RELEASED, &ATTACHMENT);
        self.paint(items, wallpaper.image, wallpaper.view, &[whole], clear);
        self.barrier(wallpaper.image, &ATTACHMENT, &SAMPLED);
        let output = Rect::new(0, 0, whole.width() * 2, whole.height() * 2);
        for (target, blurring) in blurred {
            let (source, source_size) = if blurring.levels > 1 {
                self.blur_chain(
                    (wallpaper.view, wallpaper.size),
                    output,
                    output,
                    1,
                    blurring,
                );
                let blur = self.blur.as_ref().expect("frosting needs blur images");
                (blur.levels[1].view, blur.levels[1].size)
            } else {
                (wallpaper.view, wallpaper.size)
            };
            self.barrier(target.image, &RELEASED, &ATTACHMENT);
            self.begin(target.view, target.size, whole, None);
            self.bind_source(self.renderer.pipelines.up, source);
            self.push(bytemuck::bytes_of(&pass(
                target.size,
                texel(source_size, 0.5 * blurring.spread),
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
                    level(frosted.rina(glass.frost)).0
                } else {
                    clear
                };
                self.draw_rina(clear, frost, size, glass, pieces);
            }
        }
    }
}
