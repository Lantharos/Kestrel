mod barrier;
mod effect;
mod glass;
mod shadow;
mod surface;
mod target;
mod visible;

pub(super) use barrier::{ATTACHMENT, SHARED, access, attachment};
pub(crate) use barrier::{Access, SAMPLED};
pub(crate) use target::{Blend, Picture, Spin, TargetDraw, Turn};
pub(super) use visible::cut;

use ash::vk;

use crate::rect::{Area, Rect};
use crate::render::glass::{BlurImages, Pane};
use crate::render::texture::{Source, TextureId};
use crate::render::{DrawItem, Renderer, Shape};
use glass::GlassCut;
use surface::Alpha;

pub(crate) struct Draw<'a> {
    pub(super) capturing: bool,
    pub(super) panes: &'a [Pane],
    renderer: &'a mut Renderer,
    cmd: vk::CommandBuffer,
    output: (u32, u32),
    size: (u32, u32),
    blur: Option<&'a mut BlurImages>,
    bound_pipeline: vk::Pipeline,
}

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
            panes: &[],
            output: size,
            size,
            blur,
            bound_pipeline: vk::Pipeline::null(),
        }
    }

    pub(super) fn bind_pipeline(&mut self, pipeline: vk::Pipeline) {
        if self.bound_pipeline != pipeline {
            unsafe {
                self.renderer.gpu.device.cmd_bind_pipeline(
                    self.cmd,
                    vk::PipelineBindPoint::GRAPHICS,
                    pipeline,
                );
            }
            self.bound_pipeline = pipeline;
        }
    }

    pub(crate) fn record(
        &mut self,
        items: &[DrawItem],
        target: TargetDraw,
        regions: &[Rect],
        clear: [f32; 4],
    ) {
        let family = self.renderer.gpu.family;
        let (from, to) = target.acquire(family);
        self.barrier(target.image, &from, &to);
        self.paint(items, target.image, target.view, regions, clear);
        let size = self.size;
        self.read_back(target.image, size, &attachment(family), &target.readbacks);
        self.finish_target(target, regions);
    }

    pub(super) fn paint(
        &mut self,
        items: &[DrawItem],
        image: vk::Image,
        view: vk::ImageView,
        regions: &[Rect],
        clear: [f32; 4],
    ) {
        let visible: Vec<(Rect, Vec<(usize, &DrawItem)>)> = regions
            .iter()
            .map(|&region| (region, self.visible(items, region)))
            .collect();
        let sampled = || {
            visible
                .iter()
                .flat_map(|(_, items)| items.iter().map(|(_, item)| item))
        };
        let mut imported: Vec<TextureId> = sampled()
            .flat_map(|item| item.textures())
            .filter(|&id| self.renderer.textures.get(id).source == Source::Dmabuf)
            .collect();
        imported.sort_unstable();
        imported.dedup();
        self.acquire_all(&imported);
        for (region, items) in &visible {
            self.draw(image, view, items, *region, clear);
        }
        self.release_all(&imported);
        let serial = self.renderer.serial;
        for item in sampled() {
            for id in item.textures() {
                self.renderer.textures.get_mut(id).last_used = serial;
            }
        }
    }

    fn draw(
        &mut self,
        image: vk::Image,
        view: vk::ImageView,
        items: &[(usize, &DrawItem)],
        region: Rect,
        clear: [f32; 4],
    ) {
        let size = self.size;
        self.begin(view, size, region, Some(clear));
        for (index, (place, item)) in items.iter().enumerate() {
            if item
                .effect
                .as_ref()
                .is_some_and(|effect| effect.bar_mask.is_some())
            {
                continue;
            }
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
                                profile: piece.round.into(),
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
                    self.glass(image, view, glass, &pieces, region, *place);
                    if item.bar && glass.wallpaper {
                        self.bar_layers(&items[..index], &pieces, region);
                    }
                }
            }
            match item
                .effect
                .as_ref()
                .filter(|e| e.backdrop.is_some() && (!self.capturing || e.captured))
            {
                Some(effect) => self.filtered(image, view, item, effect, region),
                None if item.solid_within(region) => {
                    let view = self.renderer.textures.get(item.texture).view;
                    self.textured(item, view, &[], Alpha::Solid, None);
                }
                None => self.texture(item),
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

    pub(super) fn bind_source(&mut self, pipeline: vk::Pipeline, view: vk::ImageView) {
        self.bind_sources(pipeline, view, view, false);
    }

    pub(super) fn bind_sources(
        &mut self,
        pipeline: vk::Pipeline,
        view: vk::ImageView,
        second: vk::ImageView,
        pixelated: bool,
    ) {
        self.bind_pipeline(pipeline);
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

    pub(super) fn bind_tone(&self, view: vk::ImageView) {
        let image = [vk::DescriptorImageInfo::default()
            .image_view(view)
            .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
        unsafe {
            self.renderer.gpu.device.cmd_push_descriptor_set(
                self.cmd,
                vk::PipelineBindPoint::GRAPHICS,
                self.renderer.pipelines.layout,
                0,
                &[vk::WriteDescriptorSet::default()
                    .dst_binding(4)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .image_info(&image)],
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
}
