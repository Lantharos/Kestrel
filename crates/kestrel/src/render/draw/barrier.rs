use ash::vk;

use crate::gpu::color_range;
use crate::render::draw::Draw;
use crate::render::texture::{Layout, PendingCopy, TextureId};

pub(crate) struct Access {
    pub(super) layout: vk::ImageLayout,
    pub(super) stage: vk::PipelineStageFlags2,
    pub(super) access: vk::AccessFlags2,
    pub(super) family: u32,
}

pub(in crate::render) const fn access(
    layout: vk::ImageLayout,
    stage: vk::PipelineStageFlags2,
    access: vk::AccessFlags2,
    family: u32,
) -> Access {
    Access {
        layout,
        stage,
        access,
        family,
    }
}

pub(in crate::render) const SHARED: Access = access(
    vk::ImageLayout::GENERAL,
    vk::PipelineStageFlags2::NONE,
    vk::AccessFlags2::NONE,
    vk::QUEUE_FAMILY_FOREIGN_EXT,
);

pub(in crate::render) fn attachment(family: u32) -> Access {
    access(
        ATTACHMENT.layout,
        ATTACHMENT.stage,
        ATTACHMENT.access,
        family,
    )
}

pub(crate) const SAMPLED: Access = access(
    vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
    vk::PipelineStageFlags2::from_raw(
        vk::PipelineStageFlags2::VERTEX_SHADER.as_raw()
            | vk::PipelineStageFlags2::FRAGMENT_SHADER.as_raw(),
    ),
    vk::AccessFlags2::SHADER_SAMPLED_READ,
    vk::QUEUE_FAMILY_IGNORED,
);

pub(in crate::render) const ATTACHMENT: Access = access(
    vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
    vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT,
    vk::AccessFlags2::from_raw(
        vk::AccessFlags2::COLOR_ATTACHMENT_READ.as_raw()
            | vk::AccessFlags2::COLOR_ATTACHMENT_WRITE.as_raw(),
    ),
    vk::QUEUE_FAMILY_IGNORED,
);

impl Draw<'_> {
    pub(crate) fn record_copies(&mut self, copies: &[PendingCopy]) {
        if copies.is_empty() {
            return;
        }
        let family = self.renderer.gpu.family;
        let sampled = access(
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            SAMPLED.stage,
            vk::AccessFlags2::SHADER_SAMPLED_READ,
            family,
        );
        let transfer = access(
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            vk::PipelineStageFlags2::COPY,
            vk::AccessFlags2::TRANSFER_WRITE,
            family,
        );
        let fresh = access(
            vk::ImageLayout::UNDEFINED,
            vk::PipelineStageFlags2::NONE,
            vk::AccessFlags2::NONE,
            family,
        );
        let mut barriers = Vec::with_capacity(copies.len());
        for copy in copies {
            let texture = self.renderer.textures.get(copy.texture);
            let from = if texture.layout == Layout::Fresh {
                &fresh
            } else {
                &sampled
            };
            barriers.extend(
                texture
                    .images()
                    .map(|image| image_barrier(image, from, &transfer)),
            );
        }
        self.barriers(&barriers);
        barriers.clear();
        for copy in copies {
            let texture = self.renderer.textures.get(copy.texture);
            for (image, regions) in texture.images().zip(&copy.regions) {
                unsafe {
                    self.renderer.gpu.device.cmd_copy_buffer_to_image(
                        self.cmd,
                        copy.buffer,
                        image,
                        vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                        regions,
                    )
                };
                barriers.push(image_barrier(image, &transfer, &sampled));
            }
            self.renderer.textures.get_mut(copy.texture).layout = Layout::Sampled;
        }
        self.barriers(&barriers);
    }

    pub(super) fn acquire_all(&mut self, ids: &[TextureId]) {
        if ids.is_empty() {
            return;
        }
        let family = self.renderer.gpu.family;
        let from = access(
            vk::ImageLayout::GENERAL,
            vk::PipelineStageFlags2::NONE,
            vk::AccessFlags2::NONE,
            vk::QUEUE_FAMILY_FOREIGN_EXT,
        );
        let to = access(
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            SAMPLED.stage,
            vk::AccessFlags2::SHADER_SAMPLED_READ,
            family,
        );
        let barriers: Vec<_> = ids
            .iter()
            .flat_map(|&id| self.renderer.textures.get(id).images())
            .map(|image| image_barrier(image, &from, &to))
            .collect();
        self.barriers(&barriers);
    }

    pub(super) fn release_all(&mut self, ids: &[TextureId]) {
        if ids.is_empty() {
            return;
        }
        let family = self.renderer.gpu.family;
        let from = access(
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            SAMPLED.stage,
            vk::AccessFlags2::SHADER_SAMPLED_READ,
            family,
        );
        let to = access(
            vk::ImageLayout::GENERAL,
            vk::PipelineStageFlags2::NONE,
            vk::AccessFlags2::NONE,
            vk::QUEUE_FAMILY_FOREIGN_EXT,
        );
        let barriers: Vec<_> = ids
            .iter()
            .flat_map(|&id| self.renderer.textures.get(id).images())
            .map(|image| image_barrier(image, &from, &to))
            .collect();
        self.barriers(&barriers);
        for &id in ids {
            self.renderer.textures.get_mut(id).layout = Layout::Foreign;
        }
    }

    pub(super) fn barrier(&self, image: vk::Image, from: &Access, to: &Access) {
        let barrier = [image_barrier(image, from, to)];
        self.barriers(&barrier);
    }

    fn barriers(&self, barriers: &[vk::ImageMemoryBarrier2<'_>]) {
        if barriers.is_empty() {
            return;
        }
        unsafe {
            self.renderer.gpu.device.cmd_pipeline_barrier2(
                self.cmd,
                &vk::DependencyInfo::default().image_memory_barriers(barriers),
            )
        };
    }
}

fn image_barrier<'a>(image: vk::Image, from: &Access, to: &Access) -> vk::ImageMemoryBarrier2<'a> {
    vk::ImageMemoryBarrier2::default()
        .src_stage_mask(from.stage)
        .src_access_mask(from.access)
        .dst_stage_mask(to.stage)
        .dst_access_mask(to.access)
        .old_layout(from.layout)
        .new_layout(to.layout)
        .src_queue_family_index(from.family)
        .dst_queue_family_index(to.family)
        .image(image)
        .subresource_range(color_range())
}
