use ash::vk;

use crate::render::draw::{Access, Draw, SHARED, access};
use crate::render::readback::Target;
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

pub(in crate::render::draw) const DISCARDED: Access = access(
    vk::ImageLayout::UNDEFINED,
    vk::PipelineStageFlags2::NONE,
    vk::AccessFlags2::NONE,
    vk::QUEUE_FAMILY_IGNORED,
);

pub(in crate::render::draw) const LAYERS: vk::ImageSubresourceLayers = vk::ImageSubresourceLayers {
    aspect_mask: vk::ImageAspectFlags::COLOR,
    mip_level: 0,
    base_array_layer: 0,
    layer_count: 1,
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
        targets: &[Target],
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
        let whole = [0, 0, size.0, size.1];
        for &target in targets {
            match target {
                Target::Memory(buffer, row_length, region) => {
                    self.copy_to_memory(image, buffer, row_length, region.unwrap_or(whole))
                }
                Target::Image(into, region) => {
                    self.copy_to_image(image, into, region.unwrap_or(whole))
                }
            }
        }
        if targets
            .iter()
            .any(|target| matches!(target, Target::Memory(..)))
        {
            unsafe {
                self.renderer.gpu.device.cmd_pipeline_barrier2(
                    self.cmd,
                    &vk::DependencyInfo::default().memory_barriers(&[HOST]),
                )
            };
        }
        self.barrier(image, &source, from);
    }

    fn copy_to_memory(
        &self,
        image: vk::Image,
        buffer: vk::Buffer,
        row_length: u32,
        region: [u32; 4],
    ) {
        let region = vk::BufferImageCopy::default()
            .buffer_row_length(row_length)
            .image_subresource(LAYERS)
            .image_offset(offset(region))
            .image_extent(extent(region));
        unsafe {
            self.renderer.gpu.device.cmd_copy_image_to_buffer(
                self.cmd,
                image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                buffer,
                &[region],
            )
        };
    }

    fn copy_to_image(&self, image: vk::Image, into: vk::Image, region: [u32; 4]) {
        let writing = access(
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            vk::PipelineStageFlags2::COPY,
            vk::AccessFlags2::TRANSFER_WRITE,
            vk::QUEUE_FAMILY_IGNORED,
        );
        let written = access(
            writing.layout,
            writing.stage,
            writing.access,
            self.renderer.gpu.family,
        );
        self.barrier(into, &DISCARDED, &writing);
        let region = vk::ImageCopy::default()
            .src_subresource(LAYERS)
            .src_offset(offset(region))
            .dst_subresource(LAYERS)
            .extent(extent(region));
        unsafe {
            self.renderer.gpu.device.cmd_copy_image(
                self.cmd,
                image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                into,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[region],
            )
        };
        self.barrier(into, &written, &SHARED);
    }
}

fn offset([x, y, _, _]: [u32; 4]) -> vk::Offset3D {
    vk::Offset3D {
        x: x as i32,
        y: y as i32,
        z: 0,
    }
}

fn extent([_, _, width, height]: [u32; 4]) -> vk::Extent3D {
    vk::Extent3D {
        width,
        height,
        depth: 1,
    }
}
