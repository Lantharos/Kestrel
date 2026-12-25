use std::ops::Range;

use ash::vk;
use kestrel_protocols::glass::server::kestrel_glass_v1::DropSide;

use crate::rect::{Area, Rect};
use crate::render::backdrop::Backdrop;
use crate::render::blur::{Level, MAX_LEVELS};
use crate::render::draw::{ATTACHMENT, Draw, SAMPLED, access};
use crate::render::pipeline::BlurPass;
use crate::render::{DrawItem, GlassDraw, GlassDrop, Material, Shape};

pub(super) const RELEASED: super::Access = access(
    vk::ImageLayout::UNDEFINED,
    vk::PipelineStageFlags2::FRAGMENT_SHADER,
    vk::AccessFlags2::NONE,
    vk::QUEUE_FAMILY_IGNORED,
);

pub(super) fn texel(size: (u32, u32), scale: f32) -> [f32; 2] {
    [scale / size.0 as f32, scale / size.1 as f32]
}

impl GlassDrop {
    pub(super) fn geometry(self) -> ([f32; 4], [f32; 2]) {
        let axis = match self.side {
            DropSide::Top => [0.0, -1.0],
            DropSide::Right => [1.0, 0.0],
            DropSide::Bottom => [0.0, 1.0],
            _ => [-1.0, 0.0],
        };
        let area = Area::of(self.rect);
        let (origin, width, depth) = if axis[0] == 0.0 {
            (area.x, area.width, area.height)
        } else {
            (area.y, area.height, area.width)
        };
        let half = width * 0.5;
        ([origin + half, half, depth, self.progress], axis)
    }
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
    pub(super) fn bar_layers(&mut self, below: &[&DrawItem], pieces: &[GlassCut], region: Rect) {
        for layer in below {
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
        source: vk::ImageView,
        source_size: (u32, u32),
        area: Rect,
        kept: Rect,
        levels: Range<usize>,
    ) {
        let (down, up) = (self.renderer.pipelines.down, self.renderer.pipelines.up);
        let mut areas = [Rect::default(); MAX_LEVELS];
        let mut from = (source, source_size);
        for index in levels.clone() {
            let BlurFrame { image, view, size } = self.blur_frame(index);
            let level_area = area
                .scale_down(1 << (index + 1))
                .grow(2)
                .intersect(Rect::new(0, 0, size.0 as i32, size.1 as i32));
            areas[index] = level_area;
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
                texel(from.1, 1.0),
                level_area,
                [0.0; 4],
                None,
            )));
            unsafe { self.renderer.gpu.device.cmd_end_rendering(self.cmd) };
            self.barrier(image, &ATTACHMENT, &SAMPLED);
            from = (view, size);
        }
        for index in (levels.start..levels.end - 1).rev() {
            let BlurFrame { image, view, size } = self.blur_frame(index);
            let level = index + 1;
            let needed = kept
                .grow(upsampled_reach(level))
                .scale_down(1 << level)
                .grow(2)
                .intersect(areas[index]);
            self.barrier(image, &SAMPLED, &ATTACHMENT);
            self.begin(view, size, needed, None);
            self.bind_source(up, from.0);
            self.push(bytemuck::bytes_of(&pass(
                size,
                texel(from.1, 0.5),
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
        backdrop: Option<Backdrop>,
    ) {
        if self.blur.is_none() {
            self.tint(glass, pieces);
            return;
        }
        if glass.wallpaper {
            self.frosted_glass(glass, pieces);
            self.scissor(region);
            return;
        }
        let cached = backdrop.as_ref().is_some_and(|saved| {
            self.blur
                .as_ref()
                .is_some_and(|blur| blur.retained.contains(saved))
        });
        if cached {
            if glass.material == Material::Rina {
                if glass.frost >= 1.0 {
                    let level = &self.blur.as_ref().expect("blur images").levels[0];
                    let (level_view, level_size) = (level.view, level.size);
                    self.draw_rina(level_view, level_view, level_size, glass, pieces);
                    self.scissor(region);
                    return;
                }
            } else {
                let level = &self.blur.as_ref().expect("blur images").levels[0];
                let (level_view, level_size) = (level.view, level.size);
                self.shade(level_view, level_size, glass, pieces);
                self.scissor(region);
                return;
            }
        }
        unsafe { self.renderer.gpu.device.cmd_end_rendering(self.cmd) };
        if glass.material == Material::Rina {
            self.rina(image, view, glass, pieces, region, cached);
            if !cached
                && let Some(saved) = backdrop
                && let Some(blur) = self.blur.as_mut()
            {
                blur.retained.push(saved);
            }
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

    fn tint(&self, glass: &GlassDraw, pieces: &[GlassCut]) {
        let [red, green, blue] = glass.tint;
        let color = vk::ClearAttachment::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .clear_value(vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: [red, green, blue, 1.0],
                },
            });
        let rects: Vec<_> = pieces
            .iter()
            .filter(|piece| piece.shade.is_none())
            .map(|piece| vk::ClearRect {
                rect: vk::Rect2D {
                    offset: vk::Offset2D {
                        x: piece.rect.x0,
                        y: piece.rect.y0,
                    },
                    extent: vk::Extent2D {
                        width: piece.rect.width() as u32,
                        height: piece.rect.height() as u32,
                    },
                },
                base_array_layer: 0,
                layer_count: 1,
            })
            .collect();
        unsafe {
            self.renderer
                .gpu
                .device
                .cmd_clear_attachments(self.cmd, &[color], &rects)
        };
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
        let (color, blend) = if let Some(edge) = glass.fade {
            let area = Area::of(glass.slab());
            let (axis, start) = match edge {
                DropSide::Top => ([0., -1. / area.height], 1.),
                DropSide::Right => ([1. / area.width, 0.], 0.),
                DropSide::Bottom => ([0., 1. / area.height], 0.),
                _ => ([-1. / area.width, 0.], 1.),
            };
            ([area.x, area.y, start], axis)
        } else {
            (color, blend)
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
        let fluid = glass.drop.map(|drop| {
            let (bridge, axis) = drop.geometry();
            let pane = glass.pieces[0];
            BlurPass {
                bridge,
                tip: drop.tip.unwrap_or(-1.0),
                axis,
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
            self.push(bytemuck::bytes_of(&params));
        }
        if glass.material == Material::Luca {
            self.outlines(level, texel, color, pieces, glass.wallpaper_shift);
        }
    }

    fn outlines(
        &mut self,
        level: vk::ImageView,
        texel: [f32; 2],
        color: [f32; 4],
        pieces: &[GlassCut],
        wallpaper_shift: f32,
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
                wallpaper_shift,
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
        tip: -1.0,
        scale: 0.0,
        axis: [0.0; 2],
        bridge: [0.0; 4],
    }
}
