use ash::vk;
use kestrel_protocols::glass::server::kestrel_glass_v1::DropSide;

use crate::rect::{Area, Rect};
use crate::render::draw::glass::{GlassCut, RELEASED, texel};
use crate::render::draw::{ATTACHMENT, Access, Draw, SAMPLED, access};
use crate::render::lens::LENS_BYTES;
use crate::render::pipeline::RinaPass;
use crate::render::{GlassDraw, GlassDrop, Lenses, Material};

const SHADING: f32 = 0.4;
const SATURATION: f32 = 1.1;
const BLUR_RADIUS: f32 = 3.0;

fn softness(glass: &GlassDraw) -> f32 {
    let variance = (BLUR_RADIUS * glass.scale * 0.25).powi(2);
    let filtered = if glass.wallpaper { 0.75 } else { 0.0 };
    let remaining = (variance - filtered).max(0.0);
    let pixel = remaining.sqrt().floor();
    pixel + (remaining - pixel * pixel) / (2.0 * pixel + 1.0)
}

const COPY_SOURCE: Access = access(
    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
    vk::PipelineStageFlags2::COPY,
    vk::AccessFlags2::TRANSFER_READ,
    vk::QUEUE_FAMILY_IGNORED,
);

const COPY_DESTINATION: Access = access(
    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
    vk::PipelineStageFlags2::COPY,
    vk::AccessFlags2::TRANSFER_WRITE,
    vk::QUEUE_FAMILY_IGNORED,
);

impl GlassDrop {
    fn geometry(self) -> ([f32; 4], [f32; 2]) {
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

fn slab_shape(pieces: &[GlassCut]) -> (f32, f32) {
    pieces
        .iter()
        .filter_map(|piece| piece.shape)
        .max_by(|a, b| a.radius.total_cmp(&b.radius))
        .map_or((0.0, 0.), |shape| (shape.radius, shape.profile))
}

impl Draw<'_> {
    pub(super) fn rina(
        &mut self,
        image: vk::Image,
        view: vk::ImageView,
        glass: &GlassDraw,
        pieces: &[GlassCut],
        region: Rect,
    ) {
        let size = self.size;
        let full = Rect::new(0, 0, size.0 as i32, size.1 as i32);
        let slab = glass.slab();
        let source = if glass.frost > 0.0 {
            let area = slab.grow(Material::Rina.reach(glass.frost)).intersect(full);
            self.barrier(image, &ATTACHMENT, &SAMPLED);
            self.blur_chain(view, size, area, area, 0..Material::Rina.levels());
            &SAMPLED
        } else {
            &ATTACHMENT
        };
        let blur = self
            .blur
            .as_ref()
            .expect("glass frames create blur images first");
        let (level, level_size) = (blur.levels[0].view, blur.levels[0].size);
        let clear = if glass.frost < 1.0 {
            let backdrop = blur
                .backdrop
                .as_ref()
                .expect("clear glass needs a backdrop");
            let (target, texture) = (backdrop.image, backdrop.view);
            self.barrier(image, source, &COPY_SOURCE);
            self.copy_backdrop(image, target, slab.intersect(full));
            self.barrier(image, &COPY_SOURCE, &ATTACHMENT);
            texture
        } else {
            self.barrier(image, source, &ATTACHMENT);
            level
        };
        self.begin(view, size, region, None);
        let frost = if glass.frost > 0.0 { level } else { clear };
        self.draw_rina(clear, frost, level_size, glass, pieces);
    }

    pub(super) fn draw_rina(
        &mut self,
        backdrop: vk::ImageView,
        frost: vk::ImageView,
        level_size: (u32, u32),
        glass: &GlassDraw,
        pieces: &[GlassCut],
    ) {
        let size = self.size;
        let (bridge, axis) = glass.drop.map(GlassDrop::geometry).unwrap_or_default();
        let slab = glass.slab();
        let lenses = glass.staged.expect("Rina glass stages its lenses");
        self.bind_rina(backdrop, frost, lenses);
        let [dim, lift, saturation] = glass.shade;
        let (radius, round) = match glass.drop {
            Some(_) => (glass.pieces[0].radius, glass.pieces[0].round.into()),
            None => slab_shape(pieces),
        };
        for piece in pieces.iter().filter(|piece| piece.shade.is_none()) {
            let rect = piece.rect;
            self.scissor(rect);
            self.push(bytemuck::bytes_of(&RinaPass {
                output: [size.0 as f32, size.1 as f32],
                texel: texel(level_size, 0.5),
                destination: Area::of(rect).array(),
                shade: [
                    dim * SHADING,
                    lift * SHADING,
                    SATURATION * (1.0 + (saturation - 1.0) * SHADING),
                    glass.opacity,
                ],
                slab: Area::of(slab).array(),
                bridge,
                radius,
                round,
                frost: glass.frost,
                scale: glass.scale,
                lenses: lenses.count,
                softness: softness(glass),
                axis,
            }));
        }
    }

    fn bind_rina(&self, backdrop: vk::ImageView, frost: vk::ImageView, lenses: Lenses) {
        let device = &self.renderer.gpu.device;
        let pipelines = &self.renderer.pipelines;
        let sampled = |view| {
            [vk::DescriptorImageInfo::default()
                .image_view(view)
                .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)]
        };
        let (backdrop, frost) = (sampled(backdrop), sampled(frost));
        let sampler = [vk::DescriptorImageInfo::default().sampler(pipelines.sampler)];
        let buffer = [vk::DescriptorBufferInfo::default()
            .buffer(lenses.buffer)
            .offset(lenses.offset)
            .range(LENS_BYTES)];
        unsafe {
            device.cmd_bind_pipeline(self.cmd, vk::PipelineBindPoint::GRAPHICS, pipelines.rina);
            device.cmd_push_descriptor_set(
                self.cmd,
                vk::PipelineBindPoint::GRAPHICS,
                pipelines.layout,
                0,
                &[
                    vk::WriteDescriptorSet::default()
                        .dst_binding(0)
                        .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                        .image_info(&backdrop),
                    vk::WriteDescriptorSet::default()
                        .dst_binding(1)
                        .descriptor_type(vk::DescriptorType::SAMPLER)
                        .image_info(&sampler),
                    vk::WriteDescriptorSet::default()
                        .dst_binding(2)
                        .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                        .image_info(&frost),
                    vk::WriteDescriptorSet::default()
                        .dst_binding(3)
                        .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                        .buffer_info(&buffer),
                ],
            );
        }
    }

    pub(super) fn filter_source(
        &mut self,
        image: vk::Image,
        view: vk::ImageView,
        region: Rect,
        work: Rect,
    ) -> vk::ImageView {
        unsafe {
            self.renderer.gpu.device.cmd_end_rendering(self.cmd);
        }
        self.barrier(image, &ATTACHMENT, &COPY_SOURCE);
        let backdrop = self
            .blur
            .as_ref()
            .and_then(|blur| blur.backdrop.as_ref())
            .expect("screen filter backdrop");
        let (source, texture) = (backdrop.image, backdrop.view);
        self.copy_backdrop(image, source, work);
        self.barrier(image, &COPY_SOURCE, &ATTACHMENT);
        self.begin(view, self.size, region, None);
        texture
    }

    fn copy_backdrop(&mut self, image: vk::Image, backdrop: vk::Image, area: Rect) {
        self.barrier(backdrop, &RELEASED, &COPY_DESTINATION);
        let layers = vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            mip_level: 0,
            base_array_layer: 0,
            layer_count: 1,
        };
        let offset = vk::Offset3D {
            x: area.x0,
            y: area.y0,
            z: 0,
        };
        unsafe {
            self.renderer.gpu.device.cmd_copy_image(
                self.cmd,
                image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                backdrop,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[vk::ImageCopy {
                    src_subresource: layers,
                    src_offset: offset,
                    dst_subresource: layers,
                    dst_offset: offset,
                    extent: vk::Extent3D {
                        width: area.width() as u32,
                        height: area.height() as u32,
                        depth: 1,
                    },
                }],
            )
        };
        self.barrier(backdrop, &COPY_DESTINATION, &SAMPLED);
    }
}
