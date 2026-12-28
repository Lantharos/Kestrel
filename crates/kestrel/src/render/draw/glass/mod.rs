mod frost;
mod rina;

use ash::vk;
use kestrel_protocols::glass::server::kestrel_glass_v1::DropSide;

use crate::rect::{Area, Rect};
use crate::render::draw::{ATTACHMENT, Access, Draw, SAMPLED, access};
use crate::render::glass::{Blurring, Level, MAX_LEVELS};
use crate::render::glass::{Pane, blurred_area, stale};
use crate::render::pipeline::BlurPass;
use crate::render::{DrawItem, DropFoot, GlassDraw, GlassDrop, Material, Shape};

pub(super) const RELEASED: Access = access(
    vk::ImageLayout::UNDEFINED,
    vk::PipelineStageFlags2::FRAGMENT_SHADER,
    vk::AccessFlags2::NONE,
    vk::QUEUE_FAMILY_IGNORED,
);

pub(super) fn texel(size: (u32, u32), scale: f32) -> [f32; 2] {
    [scale / size.0 as f32, scale / size.1 as f32]
}

impl GlassDrop {
    pub(super) fn bridge(self) -> [f32; 4] {
        let area = Area::of(self.rect);
        let (origin, width, reach) = match self.side {
            DropSide::Top | DropSide::Bottom => (area.x, area.width, area.height),
            _ => (area.y, area.height, area.width),
        };
        let half = width * 0.5;
        [origin + half, half, reach, self.progress]
    }

    /// The side the drop is on and the edge it hangs on, as `unpack_base` in
    /// the drop shader reads them.
    pub(super) fn base(self) -> [u32; 2] {
        let DropFoot {
            before,
            after,
            thickness,
            radius,
            round,
            ..
        } = self.foot;
        let ends = fixed(before, 8.0, 16) | fixed(after, 8.0, 16) << 16;
        let look = u32::from(self.side)
            | u32::from(round) << 2
            | fixed(thickness, 4.0, 13) << 3
            | fixed(radius, 16.0, 16) << 16;
        [ends, look]
    }

    /// Where a pointer's drop ends, or how far past its edge any other reaches.
    pub(super) fn tip(self) -> f32 {
        self.tip.unwrap_or(-1.0 - self.foot.past)
    }
}

fn fixed(value: f32, steps: f32, bits: u32) -> u32 {
    ((value * steps).round() as u32).min((1 << bits) - 1)
}

pub(super) struct GlassCut {
    pub(super) rect: Rect,
    pub(super) shape: Option<Shape>,
    pub(super) shade: Option<f32>,
}

pub(super) struct BlurFrame {
    pub(super) image: vk::Image,
    pub(super) view: vk::ImageView,
    pub(super) size: (u32, u32),
}

impl From<&Level> for BlurFrame {
    fn from(level: &Level) -> Self {
        Self {
            image: level.image,
            view: level.view,
            size: level.size,
        }
    }
}

impl Draw<'_> {
    pub(super) fn bar_layers(
        &mut self,
        below: &[(usize, &DrawItem)],
        pieces: &[GlassCut],
        region: Rect,
    ) {
        for (_, layer) in below {
            if let Some((_, mask)) = layer.effect.as_ref().and_then(|effect| effect.bar_mask) {
                for piece in pieces.iter().filter(|piece| piece.shade.is_none()) {
                    let clip = mask.rect.intersect(piece.rect);
                    if !clip.is_empty() {
                        self.scissor(clip);
                        self.texture(layer);
                    }
                }
            }
        }
        self.scissor(region);
    }

    fn blur_frame(&self, index: usize) -> BlurFrame {
        let blur = self
            .blur
            .as_ref()
            .expect("glass frames create blur images first");
        BlurFrame::from(&blur.levels[index])
    }

    pub(super) fn blur_chain(
        &mut self,
        source: (vk::ImageView, (u32, u32)),
        area: Rect,
        kept: Rect,
        first: usize,
        blurring: Blurring,
    ) {
        let (down, up) = (self.renderer.pipelines.down, self.renderer.pipelines.up);
        let mut areas = [Rect::default(); MAX_LEVELS];
        let mut from = source;
        for (index, kept_area) in areas
            .iter_mut()
            .enumerate()
            .take(blurring.levels)
            .skip(first)
        {
            let BlurFrame { image, view, size } = self.blur_frame(index);
            let level_area =
                blurred_area(area, index).intersect(Rect::new(0, 0, size.0 as i32, size.1 as i32));
            *kept_area = level_area;
            let previous = if index == 0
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
                texel(from.1, blurring.spread),
                level_area,
                [0.0; 4],
                None,
            )));
            unsafe { self.renderer.gpu.device.cmd_end_rendering(self.cmd) };
            self.barrier(image, &ATTACHMENT, &SAMPLED);
            from = (view, size);
        }
        for index in (first..blurring.levels - 1).rev() {
            let BlurFrame { image, view, size } = self.blur_frame(index);
            let level = index + 1;
            let needed = kept
                .grow(blurring.widened(upsampled_reach(level)))
                .scale_down(1 << level)
                .grow(2)
                .intersect(areas[index]);
            self.barrier(image, &SAMPLED, &ATTACHMENT);
            self.begin(view, size, needed, None);
            self.bind_source(up, from.0);
            self.push(bytemuck::bytes_of(&pass(
                size,
                texel(from.1, 0.5 * blurring.spread),
                needed,
                [0.0; 4],
                None,
            )));
            unsafe { self.renderer.gpu.device.cmd_end_rendering(self.cmd) };
            self.barrier(image, &ATTACHMENT, &SAMPLED);
            from = (view, size);
        }
    }

    pub(super) fn glass(
        &mut self,
        image: vk::Image,
        view: vk::ImageView,
        glass: &GlassDraw,
        pieces: &[GlassCut],
        region: Rect,
        item: usize,
    ) {
        let Some(blur) = &self.blur else {
            self.tint(glass, pieces);
            self.scissor(region);
            return;
        };
        if glass.wallpaper {
            self.frosted_glass(glass, pieces);
            self.scissor(region);
            return;
        }
        let retained = if self.capturing {
            &[][..]
        } else {
            &blur.retained
        };
        let stale = stale(self.panes, item, region, retained);
        let level = &blur.levels[0];
        let (level_view, level_size) = (level.view, level.size);
        match glass.material {
            Material::Rina if stale.is_empty() && glass.material.veils(glass.frost) => {
                self.draw_rina(level_view, level_view, level_size, glass, pieces);
            }
            Material::Rina => {
                unsafe { self.renderer.gpu.device.cmd_end_rendering(self.cmd) };
                self.rina(image, view, glass, pieces, region, stale.is_empty());
            }
            Material::Luca | Material::Maris => {
                if !stale.is_empty() {
                    let kept = Pane::within(&stale, region);
                    unsafe { self.renderer.gpu.device.cmd_end_rendering(self.cmd) };
                    self.blurred(image, view, glass, kept, region);
                }
                self.shade(level_view, level_size, glass, pieces);
            }
        }
        if !self.capturing
            && let Some(blur) = &mut self.blur
        {
            blur.retained.extend(
                stale
                    .iter()
                    .filter(|pane| pane.rect.intersect(region) == pane.rect)
                    .filter_map(|pane| pane.backdrop.clone()),
            );
        }
        self.scissor(region);
    }

    fn tint(&mut self, glass: &GlassDraw, pieces: &[GlassCut]) {
        let [red, green, blue] = glass.tint;
        self.bind_pipeline(self.renderer.pipelines.tint);
        self.panes(
            glass,
            pieces,
            [0.0; 2],
            [red, green, blue, glass.opacity],
            [0.0; 2],
        );
    }

    fn blurred(
        &mut self,
        image: vk::Image,
        view: vk::ImageView,
        glass: &GlassDraw,
        kept: Rect,
        region: Rect,
    ) {
        let size = self.size;
        let full = Rect::new(0, 0, size.0 as i32, size.1 as i32);
        let reach = glass.material.reach(glass.frost);
        self.barrier(image, &ATTACHMENT, &SAMPLED);
        self.blur_chain(
            (view, size),
            kept.grow(reach).intersect(full),
            kept,
            0,
            glass.material.blurring(glass.frost),
        );
        self.barrier(image, &SAMPLED, &ATTACHMENT);
        self.begin(view, size, region, None);
    }

    pub(super) fn shade(
        &mut self,
        level: vk::ImageView,
        level_size: (u32, u32),
        glass: &GlassDraw,
        pieces: &[GlassCut],
    ) {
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
        self.panes(glass, pieces, texel, color, blend);
        if glass.material == Material::Luca {
            self.outlines(level, texel, color, pieces, glass);
        }
    }

    fn panes(
        &self,
        glass: &GlassDraw,
        pieces: &[GlassCut],
        texel: [f32; 2],
        color: [f32; 4],
        blend: [f32; 2],
    ) {
        let size = self.size;
        let fluid = glass.drop.map(|drop| {
            let pane = glass.pieces[0];
            BlurPass {
                bridge: drop.bridge(),
                tip: drop.tip(),
                base: drop.base(),
                scale: glass.scale,
                shape: Area::of(glass.slab()).array(),
                radius: pane.radius,
                round: pane.round.into(),
                ..pass(size, texel, Rect::default(), color, None)
            }
        });
        for piece in pieces.iter().filter(|piece| piece.shade.is_none()) {
            self.scissor(piece.rect);
            let mut params = match fluid {
                Some(params) => BlurPass {
                    destination: Area::of(piece.rect).array(),
                    ..params
                },
                None => pass(size, texel, piece.rect, color, piece.shape),
            };
            params.blend = blend;
            params.wallpaper_shift = glass.wallpaper_shift;
            params.wallpaper_stretch = glass.wallpaper_stretch;
            self.push(bytemuck::bytes_of(&params));
        }
    }

    fn outlines(
        &mut self,
        level: vk::ImageView,
        texel: [f32; 2],
        color: [f32; 4],
        pieces: &[GlassCut],
        glass: &GlassDraw,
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
                wallpaper_shift: glass.wallpaper_shift,
                wallpaper_stretch: glass.wallpaper_stretch,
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
        wallpaper_shift: 0.,
        wallpaper_stretch: 0.,
        tip: -1.0,
        scale: 0.0,
        base: [0; 2],
        bridge: [0.0; 4],
    }
}
