use std::ops::Range;

use ash::vk;

use crate::rect::{Area, Rect};
use crate::render::backdrop::Backdrop;
use crate::render::draw::{ATTACHMENT, Draw, SAMPLED, access};
use crate::render::pipeline::BlurPass;
use crate::render::{GlassDraw, Material, Shape};

pub(super) const RELEASED: super::Access = access(
    vk::ImageLayout::UNDEFINED,
    vk::PipelineStageFlags2::FRAGMENT_SHADER,
    vk::AccessFlags2::NONE,
    vk::QUEUE_FAMILY_IGNORED,
);

pub(super) fn texel(size: (u32, u32), scale: f32) -> [f32; 2] {
    [scale / size.0 as f32, scale / size.1 as f32]
}

pub(super) struct GlassCut {
    pub(super) rect: Rect,
    pub(super) shape: Option<Shape>,
    pub(super) shade: Option<f32>,
}

pub(super) fn bounds(pieces: &[GlassCut]) -> Rect {
    pieces
        .iter()
        .fold(Rect::default(), |all, piece| all.union(piece.rect))
}

impl Draw<'_> {
    pub(super) fn blur_chain(
        &mut self,
        source: vk::ImageView,
        source_size: (u32, u32),
        area: Rect,
        kept: Rect,
        levels: Range<usize>,
    ) {
        let blur = self
            .blur
            .as_ref()
            .expect("glass frames create blur images first");
        let first = levels.start;
        let chain: Vec<(vk::Image, vk::ImageView, (u32, u32))> = blur.levels[levels]
            .iter()
            .map(|level| (level.image, level.view, level.size))
            .collect();
        let (down, up) = (self.renderer.pipelines.down, self.renderer.pipelines.up);
        let mut areas = Vec::with_capacity(chain.len());
        let mut from = (source, source_size);
        for (index, &(image, view, size)) in chain.iter().enumerate() {
            let level_area = area
                .scale_down(1 << (first + index + 1))
                .grow(2)
                .intersect(Rect::new(0, 0, size.0 as i32, size.1 as i32));
            areas.push(level_area);
            let previous = if first + index == 0
                && let Some(blur) = self.blur.as_mut()
                && !blur.retained.is_empty()
            {
                blur.retained.retain(|saved| !saved.overlaps(level_area));
                &SAMPLED
            } else {
                &RELEASED
            };
            self.barrier(image, previous, &ATTACHMENT);
            self.begin(view, size, level_area, None);
            self.bind_source(down, from.0);
            self.push(bytemuck::bytes_of(&pass(
                size,
                texel(from.1, 1.0),
                level_area,
                [0.0; 4],
                None,
            )));
            unsafe { self.renderer.gpu.device.cmd_end_rendering(self.cmd) };
            self.barrier(image, &ATTACHMENT, &SAMPLED);
            from = (view, size);
        }
        for index in (0..chain.len() - 1).rev() {
            let (image, view, size) = chain[index];
            let (_, larger_view, larger_size) = chain[index + 1];
            let level = first + index + 1;
            let needed = kept
                .grow(upsampled_reach(level))
                .scale_down(1 << level)
                .grow(2)
                .intersect(areas[index]);
            self.barrier(image, &SAMPLED, &ATTACHMENT);
            self.begin(view, size, needed, None);
            self.bind_source(up, larger_view);
            self.push(bytemuck::bytes_of(&pass(
                size,
                texel(larger_size, 0.5),
                needed,
                [0.0; 4],
                None,
            )));
            unsafe { self.renderer.gpu.device.cmd_end_rendering(self.cmd) };
            self.barrier(image, &ATTACHMENT, &SAMPLED);
        }
    }

    pub(super) fn glass(
        &mut self,
        image: vk::Image,
        view: vk::ImageView,
        glass: &GlassDraw,
        pieces: &[GlassCut],
        region: Rect,
        backdrop: Option<Backdrop>,
    ) {
        if glass.wallpaper {
            self.frosted_glass(glass, pieces);
            self.scissor(region);
            return;
        }
        if let Some(saved) = &backdrop
            && let Some(blur) = &self.blur
            && blur.retained.contains(saved)
        {
            let level = &blur.levels[0];
            self.shade(level.view, level.size, glass, pieces);
            self.scissor(region);
            return;
        }
        unsafe { self.renderer.gpu.device.cmd_end_rendering(self.cmd) };
        if glass.material == Material::Rina {
            self.rina(image, view, glass, pieces, region);
        } else {
            self.blurred(image, view, glass, pieces, region);
            if let Some(saved) = backdrop
                && let Some(blur) = self.blur.as_mut()
            {
                blur.retained.push(saved);
            }
        }
        self.scissor(region);
    }

    fn blurred(
        &mut self,
        image: vk::Image,
        view: vk::ImageView,
        glass: &GlassDraw,
        pieces: &[GlassCut],
        region: Rect,
    ) {
        let size = self.size;
        let full = Rect::new(0, 0, size.0 as i32, size.1 as i32);
        let reach = glass.material.reach(glass.frost);
        let kept = bounds(pieces);
        self.barrier(image, &ATTACHMENT, &SAMPLED);
        self.blur_chain(
            view,
            size,
            kept.grow(reach).intersect(full),
            kept,
            0..glass.material.levels(),
        );
        self.barrier(image, &SAMPLED, &ATTACHMENT);
        self.begin(view, size, region, None);
        let blur = self
            .blur
            .as_ref()
            .expect("glass frames create blur images first");
        let level = &blur.levels[0];
        self.shade(level.view, level.size, glass, pieces);
    }

    pub(super) fn shade(
        &mut self,
        level: vk::ImageView,
        level_size: (u32, u32),
        glass: &GlassDraw,
        pieces: &[GlassCut],
    ) {
        let size = self.size;
        let (pipeline, color, blend) = match glass.material {
            Material::Maris => (self.renderer.pipelines.maris, glass.tint, glass.blend),
            _ => (self.renderer.pipelines.glass, glass.shade, [0.0; 2]),
        };
        let color = [color[0], color[1], color[2], glass.opacity];
        let texel = texel(level_size, 0.5);
        let grain = self.renderer.grain.expect("blurred glass has a grain tile");
        self.bind_sources(
            pipeline,
            level,
            self.renderer.textures.get(grain).view,
            false,
        );
        for piece in pieces.iter().filter(|piece| piece.shade.is_none()) {
            self.scissor(piece.rect);
            self.push(bytemuck::bytes_of(&BlurPass {
                blend,
                ..pass(size, texel, piece.rect, color, piece.shape)
            }));
        }
        if glass.material == Material::Luca {
            self.outlines(level, texel, color, pieces);
        }
    }

    fn outlines(
        &mut self,
        level: vk::ImageView,
        texel: [f32; 2],
        color: [f32; 4],
        pieces: &[GlassCut],
    ) {
        if !pieces.iter().any(|piece| piece.shade.is_some()) {
            return;
        }
        self.bind_source(self.renderer.pipelines.outline, level);
        for piece in pieces {
            let Some(shade) = piece.shade else {
                continue;
            };
            self.scissor(piece.rect);
            self.push(bytemuck::bytes_of(&BlurPass {
                shade,
                ..pass(self.size, texel, piece.rect, color, None)
            }));
        }
    }
}

fn upsampled_reach(level: usize) -> i32 {
    4 * ((1 << level) - 1)
}

pub(super) fn pass(
    output: (u32, u32),
    texel: [f32; 2],
    destination: Rect,
    color: [f32; 4],
    shape: Option<Shape>,
) -> BlurPass {
    BlurPass {
        output: [output.0 as f32, output.1 as f32],
        texel,
        destination: Area::of(destination).array(),
        color,
        shape: shape.map_or([0.0; 4], |shape| shape.area.array()),
        radius: shape.map_or(-1.0, |shape| shape.radius),
        round: shape.map_or(0., |shape| shape.profile),
        blend: [0.0; 2],
        shade: 0.0,
        padding: [0.0; 3],
    }
}
