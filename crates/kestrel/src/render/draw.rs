use ash::vk;

use crate::gpu::color_range;
use crate::rect::Rect;
use crate::render::pipeline::SurfaceDraw;
use crate::render::texture::{Layout, PendingCopy, Source, TextureId};
use crate::render::{DrawItem, Renderer};

struct Access {
    layout: vk::ImageLayout,
    stage: vk::PipelineStageFlags2,
    access: vk::AccessFlags2,
    family: u32,
}

const fn access(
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

pub(crate) struct Draw<'a> {
    renderer: &'a mut Renderer,
    cmd: vk::CommandBuffer,
}

impl<'a> Draw<'a> {
    pub(crate) fn new(renderer: &'a mut Renderer) -> Self {
        let cmd = renderer.frames[renderer.current].cmd;
        Self { renderer, cmd }
    }

    pub(crate) fn record_copies(&mut self, copies: &[PendingCopy]) {
        let family = self.renderer.gpu.family;
        let sampled = access(
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            vk::PipelineStageFlags2::FRAGMENT_SHADER,
            vk::AccessFlags2::SHADER_SAMPLED_READ,
            family,
        );
        let transfer = access(
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            vk::PipelineStageFlags2::COPY,
            vk::AccessFlags2::TRANSFER_WRITE,
            family,
        );
        for copy in copies {
            let texture = self.renderer.textures.get(copy.texture);
            let image = texture.image;
            let from = if texture.layout == Layout::Fresh {
                access(
                    vk::ImageLayout::UNDEFINED,
                    vk::PipelineStageFlags2::NONE,
                    vk::AccessFlags2::NONE,
                    family,
                )
            } else {
                access(sampled.layout, sampled.stage, sampled.access, family)
            };
            self.barrier(image, &from, &transfer);
            unsafe {
                self.renderer.gpu.device.cmd_copy_buffer_to_image(
                    self.cmd,
                    copy.buffer,
                    image,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    &copy.regions,
                )
            };
            self.barrier(image, &transfer, &sampled);
            let serial = self.renderer.serial;
            let texture = self.renderer.textures.get_mut(copy.texture);
            texture.layout = Layout::Sampled;
            texture.last_used = serial;
        }
    }

    pub(crate) fn record(
        &mut self,
        copies: &[PendingCopy],
        items: &[DrawItem],
        target: usize,
        region: Rect,
        clear: [f32; 4],
    ) {
        self.record_copies(copies);
        let visible: Vec<&DrawItem> = items
            .iter()
            .filter(|item| !item.destination.intersect(region).is_empty())
            .collect();
        let mut imported: Vec<TextureId> = visible
            .iter()
            .map(|item| item.texture)
            .filter(|&id| self.renderer.textures.get(id).source == Source::Dmabuf)
            .collect();
        imported.sort_unstable();
        imported.dedup();
        for &id in &imported {
            self.acquire(id);
        }

        let family = self.renderer.gpu.family;
        let attachment = |family| {
            access(
                vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
                vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT,
                vk::AccessFlags2::COLOR_ATTACHMENT_READ | vk::AccessFlags2::COLOR_ATTACHMENT_WRITE,
                family,
            )
        };
        let shared = access(
            vk::ImageLayout::GENERAL,
            vk::PipelineStageFlags2::NONE,
            vk::AccessFlags2::NONE,
            vk::QUEUE_FAMILY_FOREIGN_EXT,
        );
        let output = &self.renderer.targets[target];
        let (image, view) = (output.image, output.view);
        if output.rendered.is_some() {
            self.barrier(image, &shared, &attachment(family));
        } else {
            let fresh = access(
                vk::ImageLayout::UNDEFINED,
                shared.stage,
                shared.access,
                vk::QUEUE_FAMILY_IGNORED,
            );
            self.barrier(image, &fresh, &attachment(vk::QUEUE_FAMILY_IGNORED));
        }

        self.draw(view, &visible, region, clear);
        self.barrier(image, &attachment(family), &shared);
        for &id in &imported {
            self.release(id);
        }
        let serial = self.renderer.serial;
        for item in &visible {
            self.renderer.textures.get_mut(item.texture).last_used = serial;
        }
    }

    fn draw(&self, view: vk::ImageView, items: &[&DrawItem], region: Rect, clear: [f32; 4]) {
        let device = &self.renderer.gpu.device;
        let pipelines = &self.renderer.pipelines;
        let area = vk::Rect2D {
            offset: vk::Offset2D {
                x: region.x0,
                y: region.y0,
            },
            extent: vk::Extent2D {
                width: region.width() as u32,
                height: region.height() as u32,
            },
        };
        let attachments = [vk::RenderingAttachmentInfo::default()
            .image_view(view)
            .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .load_op(vk::AttachmentLoadOp::CLEAR)
            .store_op(vk::AttachmentStoreOp::STORE)
            .clear_value(vk::ClearValue {
                color: vk::ClearColorValue { float32: clear },
            })];
        let (width, height) = (self.renderer.size.0 as f32, self.renderer.size.1 as f32);
        unsafe {
            device.cmd_begin_rendering(
                self.cmd,
                &vk::RenderingInfo::default()
                    .render_area(area)
                    .layer_count(1)
                    .color_attachments(&attachments),
            );
            device.cmd_set_viewport(
                self.cmd,
                0,
                &[vk::Viewport {
                    x: 0.0,
                    y: 0.0,
                    width,
                    height,
                    min_depth: 0.0,
                    max_depth: 1.0,
                }],
            );
            device.cmd_set_scissor(self.cmd, 0, &[area]);
            device.cmd_bind_pipeline(self.cmd, vk::PipelineBindPoint::GRAPHICS, pipelines.surface);
        }
        for item in items {
            let texture = self.renderer.textures.get(item.texture);
            let destination = item.destination;
            let constants = SurfaceDraw {
                output: [width, height],
                opacity: item.opacity,
                ignore_alpha: if texture.format.opaque { 1.0 } else { 0.0 },
                destination: [
                    destination.x0 as f32,
                    destination.y0 as f32,
                    destination.width() as f32,
                    destination.height() as f32,
                ],
                source: item.source,
            };
            let image = [vk::DescriptorImageInfo::default()
                .image_view(texture.view)
                .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
            let sampler = [vk::DescriptorImageInfo::default().sampler(pipelines.sampler)];
            unsafe {
                device.cmd_push_descriptor_set(
                    self.cmd,
                    vk::PipelineBindPoint::GRAPHICS,
                    pipelines.layout,
                    0,
                    &[
                        vk::WriteDescriptorSet::default()
                            .dst_binding(0)
                            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                            .image_info(&image),
                        vk::WriteDescriptorSet::default()
                            .dst_binding(1)
                            .descriptor_type(vk::DescriptorType::SAMPLER)
                            .image_info(&sampler),
                    ],
                );
                device.cmd_push_constants(
                    self.cmd,
                    pipelines.layout,
                    vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
                    0,
                    bytemuck::bytes_of(&constants),
                );
                device.cmd_draw(self.cmd, 4, 1, 0, 0);
            }
        }
        unsafe { device.cmd_end_rendering(self.cmd) };
    }

    fn acquire(&mut self, id: TextureId) {
        let family = self.renderer.gpu.family;
        let texture = self.renderer.textures.get(id);
        let from_layout = if texture.layout == Layout::Fresh {
            vk::ImageLayout::PREINITIALIZED
        } else {
            vk::ImageLayout::GENERAL
        };
        self.barrier(
            texture.image,
            &access(
                from_layout,
                vk::PipelineStageFlags2::NONE,
                vk::AccessFlags2::NONE,
                vk::QUEUE_FAMILY_FOREIGN_EXT,
            ),
            &access(
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                vk::PipelineStageFlags2::FRAGMENT_SHADER,
                vk::AccessFlags2::SHADER_SAMPLED_READ,
                family,
            ),
        );
    }

    fn release(&mut self, id: TextureId) {
        let family = self.renderer.gpu.family;
        let texture = self.renderer.textures.get(id);
        self.barrier(
            texture.image,
            &access(
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                vk::PipelineStageFlags2::FRAGMENT_SHADER,
                vk::AccessFlags2::SHADER_SAMPLED_READ,
                family,
            ),
            &access(
                vk::ImageLayout::GENERAL,
                vk::PipelineStageFlags2::NONE,
                vk::AccessFlags2::NONE,
                vk::QUEUE_FAMILY_FOREIGN_EXT,
            ),
        );
        self.renderer.textures.get_mut(id).layout = Layout::Foreign;
    }

    fn barrier(&self, image: vk::Image, from: &Access, to: &Access) {
        let barrier = [vk::ImageMemoryBarrier2::default()
            .src_stage_mask(from.stage)
            .src_access_mask(from.access)
            .dst_stage_mask(to.stage)
            .dst_access_mask(to.access)
            .old_layout(from.layout)
            .new_layout(to.layout)
            .src_queue_family_index(from.family)
            .dst_queue_family_index(to.family)
            .image(image)
            .subresource_range(color_range())];
        unsafe {
            self.renderer.gpu.device.cmd_pipeline_barrier2(
                self.cmd,
                &vk::DependencyInfo::default().image_memory_barriers(&barrier),
            )
        };
    }
}
