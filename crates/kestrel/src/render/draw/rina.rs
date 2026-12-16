use ash::vk;

use crate::rect::{Area, Rect};
use crate::render::draw::glass::{GlassCut, RELEASED, texel};
use crate::render::draw::{ATTACHMENT, Access, Draw, SAMPLED, access};
use crate::render::pipeline::RinaPass;
use crate::render::{GlassDraw, Material};

const SHADING: f32 = 0.4;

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

fn open_edges(slab: Rect, full: Rect) -> [f32; 4] {
    [
        slab.x0 > full.x0,
        slab.y0 > full.y0,
        slab.x1 < full.x1,
        slab.y1 < full.y1,
    ]
    .map(f32::from)
}

fn slab_shape(pieces: &[GlassCut]) -> (f32, bool) {
    pieces
        .iter()
        .filter_map(|piece| piece.shape)
        .max_by(|a, b| a.radius.total_cmp(&b.radius))
        .map_or((0.0, false), |shape| (shape.radius, shape.round))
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
        let copied = slab.intersect(full);
        let frosted = glass.frost > 0.0;
        if frosted {
            self.barrier(image, &ATTACHMENT, &SAMPLED);
            self.blur_chain(
                view,
                size,
                slab.grow(Material::Rina.reach(glass.frost)).intersect(full),
                Material::Rina.levels(),
            );
            self.barrier(image, &SAMPLED, &COPY_SOURCE);
        } else {
            self.barrier(image, &ATTACHMENT, &COPY_SOURCE);
        }
        let blur = self
            .blur
            .as_ref()
            .expect("glass frames create blur images first");
        let backdrop = blur
            .backdrop
            .as_ref()
            .expect("frames with Rina glass create a backdrop first");
        let (backdrop_image, backdrop_view) = (backdrop.image, backdrop.view);
        let (level, level_size) = (blur.levels[0].view, blur.levels[0].size);
        self.copy_backdrop(image, backdrop_image, copied);
        self.barrier(image, &COPY_SOURCE, &ATTACHMENT);
        self.begin(view, size, region, None);
        let frost = if frosted { level } else { backdrop_view };
        self.bind_sources(self.renderer.pipelines.rina, backdrop_view, frost);
        let [dim, lift, saturation] = glass.shade;
        let (radius, round) = slab_shape(pieces);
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
                    1.0 + (saturation - 1.0) * SHADING,
                    glass.opacity,
                ],
                slab: Area::of(slab).array(),
                open: open_edges(slab, full),
                radius,
                round: round.into(),
                frost: glass.frost,
                scale: glass.scale,
            }));
        }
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
