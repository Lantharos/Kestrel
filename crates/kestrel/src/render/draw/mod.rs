mod frost;
mod glass;
mod readback;
mod rina;
mod shadow;
mod snapshot;
mod spin;
mod turn;

pub(crate) use spin::{Picture, Spin};
pub(crate) use turn::Turn;

use ash::vk;

use crate::gpu::color_range;
use crate::rect::{Area, Rect};
use crate::render::blur::BlurImages;
use crate::render::pipeline::{SOLID, SurfaceDraw, UNCLIPPED};
use crate::render::readback::Target;
use crate::render::texture::{Layout, PendingCopy, Source, TextureId};
use crate::render::{DrawItem, Renderer, Shape};
use glass::GlassCut;

pub(crate) struct Access {
    layout: vk::ImageLayout,
    stage: vk::PipelineStageFlags2,
    access: vk::AccessFlags2,
    family: u32,
}

pub(super) const fn access(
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
    pub(super) capturing: bool,
    renderer: &'a mut Renderer,
    cmd: vk::CommandBuffer,
    output: (u32, u32),
    size: (u32, u32),
    blur: Option<&'a mut BlurImages>,
}

pub(crate) struct TargetDraw {
    pub(crate) image: vk::Image,
    pub(crate) view: vk::ImageView,
    pub(crate) fresh: bool,
    pub(crate) readbacks: Vec<Target>,
}

impl TargetDraw {
    fn acquire(&self, family: u32) -> (Access, Access) {
        if self.fresh {
            let fresh = access(
                vk::ImageLayout::UNDEFINED,
                SHARED.stage,
                SHARED.access,
                vk::QUEUE_FAMILY_IGNORED,
            );
            (fresh, attachment(vk::QUEUE_FAMILY_IGNORED))
        } else {
            (SHARED, attachment(family))
        }
    }
}

pub(super) const SHARED: Access = access(
    vk::ImageLayout::GENERAL,
    vk::PipelineStageFlags2::NONE,
    vk::AccessFlags2::NONE,
    vk::QUEUE_FAMILY_FOREIGN_EXT,
);

pub(super) fn attachment(family: u32) -> Access {
    access(
        ATTACHMENT.layout,
        ATTACHMENT.stage,
        ATTACHMENT.access,
        family,
    )
}

pub(crate) const SAMPLED: Access = access(
    vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
    vk::PipelineStageFlags2::FRAGMENT_SHADER,
    vk::AccessFlags2::SHADER_SAMPLED_READ,
    vk::QUEUE_FAMILY_IGNORED,
);

pub(super) const ATTACHMENT: Access = access(
    vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
    vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT,
    vk::AccessFlags2::from_raw(
        vk::AccessFlags2::COLOR_ATTACHMENT_READ.as_raw()
            | vk::AccessFlags2::COLOR_ATTACHMENT_WRITE.as_raw(),
    ),
    vk::QUEUE_FAMILY_IGNORED,
);

impl<'a> Draw<'a> {
    pub(crate) fn new(
        renderer: &'a mut Renderer,
        size: (u32, u32),
        blur: Option<&'a mut BlurImages>,
    ) -> Self {
        let cmd = renderer.frames[renderer.current].cmd;
        Self {
            renderer,
            cmd,
            capturing: false,
            output: size,
            size,
            blur,
        }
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
        items: &[DrawItem],
        target: TargetDraw,
        region: Rect,
        clear: [f32; 4],
    ) {
        let family = self.renderer.gpu.family;
        let (from, to) = target.acquire(family);
        self.barrier(target.image, &from, &to);
        self.paint(items, target.image, target.view, region, clear);
        let size = self.size;
        self.read_back(target.image, size, &attachment(family), &target.readbacks);
        self.barrier(target.image, &attachment(family), &SHARED);
    }

    pub(super) fn paint(
        &mut self,
        items: &[DrawItem],
        image: vk::Image,
        view: vk::ImageView,
        region: Rect,
        clear: [f32; 4],
    ) {
        let sampled: Vec<&DrawItem> = items
            .iter()
            .filter(|item| {
                !self.capturing || item.bar || item.effect.as_ref().is_none_or(|e| e.captured)
            })
            .filter(|item| !item.bounds().intersect(region).is_empty())
            .collect();
        let mut imported: Vec<TextureId> = sampled
            .iter()
            .map(|item| item.texture)
            .filter(|&id| self.renderer.textures.get(id).source == Source::Dmabuf)
            .collect();
        imported.sort_unstable();
        imported.dedup();
        for &id in &imported {
            self.acquire(id);
        }
        self.draw(image, view, &sampled, region, clear);
        for &id in &imported {
            self.release(id);
        }
        let serial = self.renderer.serial;
        for item in &sampled {
            self.renderer.textures.get_mut(item.texture).last_used = serial;
            if let Some(effect) = &item.effect {
                for &id in &effect.pictures {
                    self.renderer.textures.get_mut(id).last_used = serial;
                }
            }
        }
    }

    fn draw(
        &mut self,
        image: vk::Image,
        view: vk::ImageView,
        items: &[&DrawItem],
        region: Rect,
        clear: [f32; 4],
    ) {
        let size = self.size;
        self.begin(view, size, region, Some(clear));
        for item in items {
            if let Some(shadow) = item.shadow {
                self.shadow(shadow);
            }
            if let Some(glass) = &item.glass {
                let pieces: Vec<GlassCut> = glass
                    .pieces
                    .iter()
                    .filter_map(|piece| {
                        let rect = piece.rect.intersect(region);
                        let shape = if piece.radius > 0.0 {
                            Some(Shape {
                                area: Area::of(piece.rect),
                                radius: piece.radius,
                                outline: 0.0,
                                round: piece.round,
                            })
                        } else {
                            item.shape
                        };
                        (!rect.is_empty()).then_some(GlassCut {
                            rect,
                            shape,
                            shade: piece.shade,
                        })
                    })
                    .collect();
                if !pieces.is_empty() {
                    self.glass(image, view, glass, &pieces, region);
                }
            }
            if item
                .effect
                .as_ref()
                .is_some_and(|e| e.backdrop.is_some() && (!self.capturing || e.captured))
            {
                let effect = item.effect.as_ref().expect("filter");
                let work = if effect.clips.is_empty() {
                    region
                } else {
                    let visible = effect
                        .clips
                        .iter()
                        .map(|clip| clip.intersect(region))
                        .fold(Rect::default(), Rect::union);
                    if visible.is_empty() {
                        continue;
                    }
                    visible
                        .grow(effect.backdrop.unwrap_or_default())
                        .intersect(region)
                };
                let source = if item.bar {
                    self.renderer.textures.get(item.texture).view
                } else {
                    self.filter_source(image, view, region, work)
                };
                let mut previous = [source; 8];
                for (index, (divisor, stage)) in effect.passes.iter().enumerate() {
                    let level =
                        &self.blur.as_ref().expect("filter images").filters[&(index, *divisor)];
                    let (image, dest, size) = (level.image, level.view, level.size);
                    unsafe {
                        self.renderer.gpu.device.cmd_end_rendering(self.cmd);
                    }
                    self.barrier(image, &glass::RELEASED, &ATTACHMENT);
                    let partial = work.scale_down(*divisor as i32).intersect(Rect::new(
                        0,
                        0,
                        size.0 as i32,
                        size.1 as i32,
                    ));
                    self.begin(dest, size, partial, Some([0.; 4]));
                    self.textured(item, source, &previous[..index], true, Some(stage));
                    unsafe {
                        self.renderer.gpu.device.cmd_end_rendering(self.cmd);
                    }
                    self.barrier(image, &ATTACHMENT, &SAMPLED);
                    previous[index] = dest;
                    self.begin(view, self.size, region, None);
                }
                let paint = || {
                    self.textured(
                        item,
                        source,
                        &previous[..effect.passes.len()],
                        true,
                        Some(effect),
                    )
                };
                if effect.clips.is_empty() {
                    paint();
                } else {
                    for rect in &effect.clips {
                        let clip = rect.intersect(region);
                        if !clip.is_empty() {
                            self.scissor(clip);
                            paint();
                        }
                    }
                    self.scissor(region);
                }
            } else {
                self.texture(item);
            }
        }
        unsafe { self.renderer.gpu.device.cmd_end_rendering(self.cmd) };
    }

    pub(super) fn begin(
        &mut self,
        view: vk::ImageView,
        size: (u32, u32),
        area: Rect,
        clear: Option<[f32; 4]>,
    ) {
        self.output = size;
        let device = &self.renderer.gpu.device;
        let rect = vk::Rect2D {
            offset: vk::Offset2D {
                x: area.x0,
                y: area.y0,
            },
            extent: vk::Extent2D {
                width: area.width() as u32,
                height: area.height() as u32,
            },
        };
        let attachments = [vk::RenderingAttachmentInfo::default()
            .image_view(view)
            .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .load_op(match clear {
                Some(_) => vk::AttachmentLoadOp::CLEAR,
                None => vk::AttachmentLoadOp::LOAD,
            })
            .store_op(vk::AttachmentStoreOp::STORE)
            .clear_value(vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: clear.unwrap_or_default(),
                },
            })];
        unsafe {
            device.cmd_begin_rendering(
                self.cmd,
                &vk::RenderingInfo::default()
                    .render_area(rect)
                    .layer_count(1)
                    .color_attachments(&attachments),
            );
            device.cmd_set_viewport(
                self.cmd,
                0,
                &[vk::Viewport {
                    x: 0.0,
                    y: 0.0,
                    width: size.0 as f32,
                    height: size.1 as f32,
                    min_depth: 0.0,
                    max_depth: 1.0,
                }],
            );
            device.cmd_set_scissor(self.cmd, 0, &[rect]);
        }
    }

    pub(super) fn scissor(&self, area: Rect) {
        unsafe {
            self.renderer.gpu.device.cmd_set_scissor(
                self.cmd,
                0,
                &[vk::Rect2D {
                    offset: vk::Offset2D {
                        x: area.x0,
                        y: area.y0,
                    },
                    extent: vk::Extent2D {
                        width: area.width() as u32,
                        height: area.height() as u32,
                    },
                }],
            )
        };
    }

    pub(super) fn bind_source(&self, pipeline: vk::Pipeline, view: vk::ImageView) {
        self.bind_sources(pipeline, view, view, false);
    }

    pub(super) fn bind_sources(
        &self,
        pipeline: vk::Pipeline,
        view: vk::ImageView,
        second: vk::ImageView,
        pixelated: bool,
    ) {
        let device = &self.renderer.gpu.device;
        let pipelines = &self.renderer.pipelines;
        let sampled = |view| {
            [vk::DescriptorImageInfo::default()
                .image_view(view)
                .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)]
        };
        let (image, second) = (sampled(view), sampled(second));
        let sampler = [vk::DescriptorImageInfo::default().sampler(if pixelated {
            pipelines.pixelated
        } else {
            pipelines.sampler
        })];
        unsafe {
            device.cmd_bind_pipeline(self.cmd, vk::PipelineBindPoint::GRAPHICS, pipeline);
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
                    vk::WriteDescriptorSet::default()
                        .dst_binding(2)
                        .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                        .image_info(&second),
                ],
            );
        }
    }

    pub(super) fn push(&self, constants: &[u8]) {
        let device = &self.renderer.gpu.device;
        unsafe {
            device.cmd_push_constants(
                self.cmd,
                self.renderer.pipelines.layout,
                vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
                0,
                constants,
            );
            device.cmd_draw(self.cmd, 4, 1, 0, 0);
        }
    }

    pub(super) fn texture(&self, item: &DrawItem) {
        let texture = self.renderer.textures.get(item.texture);
        self.textured(
            item,
            texture.view,
            &[],
            texture.format.opaque,
            item.effect
                .as_ref()
                .filter(|e| !self.capturing || e.captured),
        )
    }
    fn textured(
        &self,
        item: &DrawItem,
        view: vk::ImageView,
        previous: &[vk::ImageView],
        opaque: bool,
        effect: Option<&crate::render::Effect>,
    ) {
        let (shape, see_through) = (item.shape, item.see_through);
        let size = self.output;
        let pipeline = effect.map_or(self.renderer.pipelines.surface, |effect| effect.pipeline);
        self.bind_sources(pipeline, view, view, item.pixelated);
        if let Some(effect) = effect {
            let mut samples = [vk::DescriptorImageInfo::default(); 8];
            let count = previous.len() + effect.pictures.len();
            if count > 0 {
                let views = previous.iter().copied().chain(
                    effect
                        .pictures
                        .iter()
                        .map(|&id| self.renderer.textures.get(id).view),
                );
                for (sample, view) in samples.iter_mut().zip(views) {
                    *sample = sample
                        .image_view(view)
                        .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
                }
                let images = [vk::WriteDescriptorSet::default()
                    .dst_binding(4)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .image_info(&samples[..count])];
                unsafe {
                    self.renderer.gpu.device.cmd_push_descriptor_set(
                        self.cmd,
                        vk::PipelineBindPoint::GRAPHICS,
                        self.renderer.pipelines.layout,
                        0,
                        &images,
                    );
                }
            }
            let buffer = [effect.buffer];
            let descriptor = [vk::WriteDescriptorSet::default()
                .dst_binding(3)
                .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                .buffer_info(&buffer)];
            unsafe {
                self.renderer.gpu.device.cmd_push_descriptor_set(
                    self.cmd,
                    vk::PipelineBindPoint::GRAPHICS,
                    self.renderer.pipelines.layout,
                    0,
                    &descriptor,
                );
            }
        }
        self.push(bytemuck::bytes_of(&SurfaceDraw {
            output: [size.0 as f32, size.1 as f32],
            opacity: item.opacity,
            ignore_alpha: if opaque { 1.0 } else { 0.0 },
            destination: if effect.is_some() && (item.bar || size != self.size) {
                [0., 0., size.0 as f32, size.1 as f32]
            } else {
                item.destination.array()
            },
            source: if item.bar && effect.is_some() {
                [0., 0., 1., 1.]
            } else {
                item.source
            },
            shape: shape.map_or([0.0; 4], |shape| shape.area.array()),
            radius: shape.map_or(-1.0, |shape| shape.radius),
            outline: shape.map_or(0.0, |shape| shape.outline),
            round: shape.is_some_and(|shape| shape.round).into(),
            turn: 0,
            spin: item.spin,
            clip: UNCLIPPED,
            see_through: see_through.map_or([0.0; 2], |see| {
                [see.opacity, f32::from(u8::from(see.keep_text))]
            }),
            sample: see_through.map_or(SOLID, |see| see.sample),
            dim: item.dim,
            padding: 0.0,
        }));
    }

    fn acquire(&mut self, id: TextureId) {
        let family = self.renderer.gpu.family;
        let texture = self.renderer.textures.get(id);
        self.barrier(
            texture.image,
            &access(
                vk::ImageLayout::GENERAL,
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

    pub(super) fn barrier(&self, image: vk::Image, from: &Access, to: &Access) {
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
