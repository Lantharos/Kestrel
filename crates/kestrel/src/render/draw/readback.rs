use ash::vk;

use crate::render::draw::{Access, Draw, access};
use crate::render::texture::TextureId;

const HOST: vk::MemoryBarrier2 = vk::MemoryBarrier2 {
    s_type: vk::StructureType::MEMORY_BARRIER_2,
    p_next: std::ptr::null(),
    src_stage_mask: vk::PipelineStageFlags2::COPY,
    src_access_mask: vk::AccessFlags2::TRANSFER_WRITE,
    dst_stage_mask: vk::PipelineStageFlags2::HOST,
    dst_access_mask: vk::AccessFlags2::HOST_READ,
    _marker: std::marker::PhantomData,
};

impl Draw<'_> {
    pub(crate) fn image_of(&self, texture: TextureId) -> vk::Image {
        self.renderer.textures.get(texture).image
    }

    pub(crate) fn read_back(
        &mut self,
        image: vk::Image,
        size: (u32, u32),
        from: &Access,
        targets: &[(vk::Buffer, u32)],
    ) {
        if targets.is_empty() {
            return;
        }
        let source = access(
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            vk::PipelineStageFlags2::COPY,
            vk::AccessFlags2::TRANSFER_READ,
            from.family,
        );
        self.barrier(image, from, &source);
        let device = &self.renderer.gpu.device;
        for &(buffer, row_length) in targets {
            let region = vk::BufferImageCopy::default()
                .buffer_row_length(row_length)
                .image_subresource(vk::ImageSubresourceLayers {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    mip_level: 0,
                    base_array_layer: 0,
                    layer_count: 1,
                })
                .image_extent(vk::Extent3D {
                    width: size.0,
                    height: size.1,
                    depth: 1,
                });
            unsafe {
                device.cmd_copy_image_to_buffer(
                    self.cmd,
                    image,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    buffer,
                    &[region],
                )
            };
        }
        unsafe {
            device.cmd_pipeline_barrier2(
                self.cmd,
                &vk::DependencyInfo::default().memory_barriers(&[HOST]),
            )
        };
        self.barrier(image, &source, from);
    }
}
