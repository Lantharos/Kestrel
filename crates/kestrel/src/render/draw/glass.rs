use ash::vk;

use crate::rect::{Area, Rect};
use crate::render::blur::{LUCA_LEVELS, LUCA_REACH, MARIS_LEVELS, MARIS_SURFACE, Material};
use crate::render::draw::{ATTACHMENT, Draw, SAMPLED, access};
use crate::render::pipeline::BlurPass;
use crate::render::{DrawItem, GlassDraw, Shape};

const RELEASED: super::Access = access(
    vk::ImageLayout::UNDEFINED,
    vk::PipelineStageFlags2::FRAGMENT_SHADER,
    vk::AccessFlags2::NONE,
    vk::QUEUE_FAMILY_IGNORED,
);

const TRANSFER_SOURCE: super::Access = access(
    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
    vk::PipelineStageFlags2::COPY,
    vk::AccessFlags2::TRANSFER_READ,
    vk::QUEUE_FAMILY_IGNORED,
);

const TRANSFER_DESTINATION: super::Access = access(
    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
    vk::PipelineStageFlags2::COPY,
    vk::AccessFlags2::TRANSFER_WRITE,
    vk::QUEUE_FAMILY_IGNORED,
);

fn normalized(rect: Rect, size: (u32, u32)) -> [f32; 4] {
    let (width, height) = (size.0 as f32, size.1 as f32);
    [
        rect.x0 as f32 / width,
        rect.y0 as f32 / height,
        rect.width() as f32 / width,
        rect.height() as f32 / height,
    ]
}

fn texel(size: (u32, u32), scale: f32) -> [f32; 2] {
    [scale / size.0 as f32, scale / size.1 as f32]
}

pub(super) struct GlassCut {
    pub(super) rect: Rect,
    pub(super) shape: Option<Shape>,
    pub(super) shade: Option<f32>,
}

fn bounds(pieces: &[GlassCut]) -> Rect {
    pieces
        .iter()
        .fold(Rect::default(), |all, piece| all.union(piece.rect))
}

impl Draw<'_> {
    pub(super) fn wants_wallpaper(&self, items: &[DrawItem]) -> bool {
        let ready = self.blur.as_ref().is_none_or(|blur| blur.wallpaper_ready);
        !ready
            && items.iter().any(|item| {
                item.glass
                    .as_ref()
                    .is_some_and(|glass| glass.material == Material::Maris)
            })
    }

    pub(super) fn prepare_wallpaper(&mut self, items: &[DrawItem], clear: [f32; 4]) {
        let blur = self
            .blur
            .as_ref()
            .expect("glass frames create blur images first");
        let size = self.size;
        let full = Rect::new(0, 0, size.0 as i32, size.1 as i32);
        let (wallpaper, wallpaper_view) = (blur.wallpaper.image, blur.wallpaper.view);
        self.barrier(wallpaper, &RELEASED, &ATTACHMENT);
        self.begin(wallpaper_view, size, full, Some(clear));
        for item in items.iter().filter(|item| item.background) {
            let texture = self.renderer.textures.get(item.texture);
            self.texture(
                texture.view,
                item.destination,
                item.source,
                item.opacity,
                texture.format.opaque,
                item.shape,
            );
        }
        unsafe { self.renderer.gpu.device.cmd_end_rendering(self.cmd) };
        self.barrier(wallpaper, &ATTACHMENT, &SAMPLED);
        self.blur_chain(wallpaper_view, size, full, MARIS_LEVELS);

        let blur = self.blur.as_mut().expect("checked above");
        blur.wallpaper_ready = true;
        let (level, result, extent) = (
            blur.levels[0].image,
            blur.wallpaper_blur.image,
            blur.levels[0].size,
        );
        self.barrier(level, &SAMPLED, &TRANSFER_SOURCE);
        self.barrier(result, &RELEASED, &TRANSFER_DESTINATION);
        let layers = vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            mip_level: 0,
            base_array_layer: 0,
            layer_count: 1,
        };
        unsafe {
            self.renderer.gpu.device.cmd_copy_image(
                self.cmd,
                level,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                result,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[vk::ImageCopy {
                    src_subresource: layers,
                    dst_subresource: layers,
                    extent: vk::Extent3D {
                        width: extent.0,
                        height: extent.1,
                        depth: 1,
                    },
                    ..Default::default()
                }],
            )
        };
        self.barrier(level, &TRANSFER_SOURCE, &SAMPLED);
        self.barrier(result, &TRANSFER_DESTINATION, &SAMPLED);
    }

    fn blur_chain(
        &mut self,
        source: vk::ImageView,
        source_size: (u32, u32),
        area: Rect,
        levels: usize,
    ) {
        let blur = self
            .blur
            .as_ref()
            .expect("glass frames create blur images first");
        let chain: Vec<(vk::Image, vk::ImageView, (u32, u32))> = blur.levels[..levels]
            .iter()
            .map(|level| (level.image, level.view, level.size))
            .collect();
        let (down, up) = (self.renderer.pipelines.down, self.renderer.pipelines.up);
        let mut areas = Vec::with_capacity(levels);
        let mut from = (source, source_size);
        for (index, &(image, view, size)) in chain.iter().enumerate() {
            let level_area = area
                .scale_down(1 << (index + 1))
                .grow(2)
                .intersect(Rect::new(0, 0, size.0 as i32, size.1 as i32));
            areas.push(level_area);
            self.barrier(image, &RELEASED, &ATTACHMENT);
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
        for index in (0..levels - 1).rev() {
            let (image, view, size) = chain[index];
            let (_, larger_view, larger_size) = chain[index + 1];
            self.barrier(image, &SAMPLED, &ATTACHMENT);
            self.begin(view, size, areas[index], None);
            self.bind_source(up, larger_view);
            self.push(bytemuck::bytes_of(&pass(
                size,
                texel(larger_size, 0.5),
                areas[index],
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
    ) {
        let size = self.size;
        match glass.material {
            Material::Luca => {
                let full = Rect::new(0, 0, size.0 as i32, size.1 as i32);
                unsafe { self.renderer.gpu.device.cmd_end_rendering(self.cmd) };
                self.barrier(image, &ATTACHMENT, &SAMPLED);
                self.blur_chain(
                    view,
                    size,
                    bounds(pieces).grow(LUCA_REACH).intersect(full),
                    LUCA_LEVELS,
                );
                self.barrier(image, &SAMPLED, &ATTACHMENT);
                self.begin(view, size, region, None);
                let blur = self
                    .blur
                    .as_ref()
                    .expect("glass frames create blur images first");
                let (level, level_size) = (blur.levels[0].view, blur.levels[0].size);
                let [dim, lift, saturation] = glass.shade;
                let color = [dim, lift, saturation, glass.opacity];
                let texel = texel(level_size, 0.5);
                self.bind_source(self.renderer.pipelines.glass, level);
                for piece in pieces.iter().filter(|piece| piece.shade.is_none()) {
                    self.scissor(piece.rect);
                    self.push(bytemuck::bytes_of(&pass(
                        size,
                        texel,
                        piece.rect,
                        color,
                        piece.shape,
                    )));
                }
                if pieces.iter().any(|piece| piece.shade.is_some()) {
                    self.bind_source(self.renderer.pipelines.outline, level);
                }
                for piece in pieces {
                    let Some(shade) = piece.shade else {
                        continue;
                    };
                    self.scissor(piece.rect);
                    self.push(bytemuck::bytes_of(&BlurPass {
                        shade,
                        ..pass(size, texel, piece.rect, color, None)
                    }));
                }
            }
            Material::Maris => {
                let blur = self
                    .blur
                    .as_ref()
                    .expect("glass frames create blur images first");
                let wallpaper = blur.wallpaper_blur.view;
                let [red, green, blue, alpha] = MARIS_SURFACE;
                let colour = [red * alpha, green * alpha, blue * alpha, alpha];
                for piece in pieces.iter().filter(|piece| piece.shade.is_none()) {
                    let (rect, shape) = (piece.rect, piece.shape);
                    self.scissor(rect);
                    self.texture(
                        wallpaper,
                        Area::of(rect),
                        normalized(rect, size),
                        1.0,
                        true,
                        shape,
                    );
                    self.bind_source(self.renderer.pipelines.solid, wallpaper);
                    self.push(bytemuck::bytes_of(&pass(
                        size, [0.0; 2], rect, colour, shape,
                    )));
                }
            }
        }
        self.scissor(region);
    }
}

fn pass(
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
        round: shape.is_some_and(|shape| shape.round).into(),
        shade: 0.0,
        padding: 0.0,
    }
}
