mod frost;
mod glass;
mod readback;
mod rina;
mod shadow;
mod snapshot;
mod spin;
mod target;
mod turn;

pub(crate) use spin::{Picture, Spin};
pub(crate) use target::TargetDraw;
pub(crate) use turn::Turn;

use ash::vk;

use crate::gpu::color_range;
use crate::rect::{Area, Rect};
use crate::render::blur::BlurImages;
use crate::render::pipeline::{SOLID, SurfaceDraw, UNCLIPPED, UPRIGHT};
use crate::render::texture::{Layout, PendingCopy, Source, TextureId};
use crate::render::{DrawItem, Renderer, Shape};
use glass::GlassCut;

impl DrawItem {
    fn covers(&self, regions: &[Rect]) -> bool {
        let area = self.destination;
        self.opacity >= 1.0
            && self.spin == UPRIGHT
            && self.glass.is_none()
            && self.effect.is_none()
            && self.edge.is_none()
            && self.shape.is_none()
            && self.see_through.is_none()
            && regions.iter().all(|rect| {
                area.x <= rect.x0 as f32
                    && area.y <= rect.y0 as f32
                    && area.x + area.width >= rect.x1 as f32
                    && area.y + area.height >= rect.y1 as f32
            })
    }
}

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
    bound_pipeline: vk::Pipeline,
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
    vk::PipelineStageFlags2::from_raw(
        vk::PipelineStageFlags2::VERTEX_SHADER.as_raw()
            | vk::PipelineStageFlags2::FRAGMENT_SHADER.as_raw(),
    ),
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
            barriers.push(image_barrier(texture.image, from, &transfer));
        }
        self.barriers(&barriers);
        barriers.clear();
        for copy in copies {
            let image = self.renderer.textures.get(copy.texture).image;
            unsafe {
                self.renderer.gpu.device.cmd_copy_buffer_to_image(
                    self.cmd,
                    copy.buffer,
                    image,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    &copy.regions,
                )
            };
            barriers.push(image_barrier(image, &transfer, &sampled));
            self.renderer.textures.get_mut(copy.texture).layout = Layout::Sampled;
        }
        self.barriers(&barriers);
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
        let mut sampled = Vec::new();
        for (index, item) in items.iter().enumerate().rev() {
            if self.capturing
                && !item.bar
                && item.effect.as_ref().is_some_and(|effect| !effect.captured)
            {
                continue;
            }
            let bounds = item.bounds();
            if regions
                .iter()
                .all(|&area| bounds.intersect(area).is_empty())
                || !self.filled(item)
            {
                continue;
            }
            sampled.push(item);
            if index != 0
                && item.covers(regions)
                && self.renderer.textures.get(item.texture).format.opaque
            {
                break;
            }
        }
        sampled.reverse();
        let mut imported: Vec<TextureId> = sampled
            .iter()
            .flat_map(|item| item.textures())
            .filter(|&id| self.renderer.textures.get(id).source == Source::Dmabuf)
            .collect();
        imported.sort_unstable();
        imported.dedup();
        self.acquire_all(&imported);
        if let [region] = regions {
            self.draw(image, view, &sampled, *region, clear);
        } else {
            let mut visible = Vec::with_capacity(sampled.len());
            for &region in regions {
                visible.clear();
                visible.extend(
                    sampled
                        .iter()
                        .copied()
                        .filter(|item| !item.bounds().intersect(region).is_empty()),
                );
                self.draw(image, view, &visible, region, clear);
            }
        }
        self.release_all(&imported);
        let serial = self.renderer.serial;
        for item in &sampled {
            for id in item.textures() {
                self.renderer.textures.get_mut(id).last_used = serial;
            }
            if let Some(effect) = &item.effect {
                for &id in &effect.pictures {
                    self.renderer.textures.get_mut(id).last_used = serial;
                }
            }
        }
    }

    fn filled(&self, item: &DrawItem) -> bool {
        item.textures().all(|id| self.renderer.textures.filled(id))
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
        for (index, item) in items.iter().enumerate() {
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
                    let full = Rect::new(0, 0, self.size.0 as i32, self.size.1 as i32);
                    let backdrop = if glass.wallpaper
                        || (glass.material == crate::render::Material::Rina && glass.frost == 0.0)
                        || self.capturing
                    {
                        None
                    } else {
                        let area = if glass.material == crate::render::Material::Rina {
                            glass.slab().intersect(full)
                        } else {
                            glass::bounds(&pieces)
                        };
                        super::backdrop::Backdrop::behind(
                            &self.renderer.textures,
                            &items[..index],
                            item.shadow,
                            glass.material,
                            glass.frost,
                            area,
                            clear,
                        )
                    };
                    self.glass(image, view, glass, &pieces, region, backdrop);
                    if item.bar && glass.wallpaper {
                        self.bar_layers(&items[..index], &pieces, region);
                    }
                }
            }
            if item
                .effect
                .as_ref()
                .is_some_and(|e| e.backdrop.is_some() && (!self.capturing || e.captured))
            {
                let effect = item.effect.as_ref().expect("filter");
                if self.blur.is_none() && (!item.bar || !effect.passes.is_empty()) {
                    if item.bar {
                        let texture = self.renderer.textures.get(item.texture);
                        let (view, opaque) = (texture.view, texture.format.opaque);
                        self.textured(item, view, &[], opaque, None);
                    }
                    continue;
                }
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
                let has_passes = !effect.passes.is_empty();
                let need_end = !item.bar || has_passes;
                if need_end {
                    unsafe {
                        self.renderer.gpu.device.cmd_end_rendering(self.cmd);
                    }
                }
                let source = if item.bar {
                    self.renderer.textures.get(item.texture).view
                } else {
                    self.filter_source(image, work)
                };
                let mut previous = [source; 8];
                for (index, (divisor, stage)) in effect.passes.iter().enumerate() {
                    let level = self
                        .blur
                        .as_ref()
                        .expect("filter images")
                        .filter(index, *divisor);
                    let (level_image, dest, size) = (level.image, level.view, level.size);
                    self.barrier(level_image, &glass::RELEASED, &ATTACHMENT);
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
                    self.barrier(level_image, &ATTACHMENT, &SAMPLED);
                    previous[index] = dest;
                }
                if need_end {
                    self.begin(view, self.size, region, None);
                }
                let pass_count = effect.passes.len();
                if effect.clips.is_empty() {
                    self.textured(item, source, &previous[..pass_count], true, Some(effect));
                } else {
                    for rect in &effect.clips {
                        let clip = rect.intersect(region);
                        if !clip.is_empty() {
                            self.scissor(clip);
                            self.textured(
                                item,
                                source,
                                &previous[..pass_count],
                                true,
                                Some(effect),
                            );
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

    pub(super) fn texture(&mut self, item: &DrawItem) {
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
        &mut self,
        item: &DrawItem,
        view: vk::ImageView,
        previous: &[vk::ImageView],
        opaque: bool,
        effect: Option<&crate::render::Effect>,
    ) {
        let (shape, see_through) = (item.shape, item.see_through);
        let size = self.output;
        let edge = item.edge.filter(|_| effect.is_none());
        let pipeline = effect.map_or(self.renderer.pipelines.surface, |effect| effect.pipeline);
        if let Some(effect) = effect {
            self.bind_pipeline(pipeline);
            let pipelines = &self.renderer.pipelines;
            let image = [vk::DescriptorImageInfo::default()
                .image_view(view)
                .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
            let sampler = [
                vk::DescriptorImageInfo::default().sampler(if item.pixelated {
                    pipelines.pixelated
                } else {
                    pipelines.sampler
                }),
            ];
            let buffer = [effect.buffer];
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
            }
            let mut writes = [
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
                    .image_info(&image),
                vk::WriteDescriptorSet::default()
                    .dst_binding(3)
                    .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                    .buffer_info(&buffer),
                vk::WriteDescriptorSet::default(),
            ];
            let write_count = if count > 0 {
                writes[4] = vk::WriteDescriptorSet::default()
                    .dst_binding(4)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .image_info(&samples[..count]);
                5
            } else {
                4
            };
            unsafe {
                self.renderer.gpu.device.cmd_push_descriptor_set(
                    self.cmd,
                    vk::PipelineBindPoint::GRAPHICS,
                    pipelines.layout,
                    0,
                    &writes[..write_count],
                );
            }
        } else if let Some(edge) = edge {
            let background = self.renderer.textures.get(edge.texture);
            self.bind_sources(
                self.renderer.pipelines.titlebar,
                view,
                background.view,
                false,
            );
        } else {
            self.bind_sources(pipeline, view, view, item.pixelated);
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
            round: shape.map_or(0., |shape| shape.profile),
            turn: 0,
            spin: item.spin,
            clip: UNCLIPPED,
            see_through: see_through.map_or([0.0; 2], |see| {
                [see.opacity, f32::from(u8::from(see.keep_text))]
            }),
            sample: if let Some(edge) = edge {
                let [u, v, width] = edge.uv;
                let opaque = self.renderer.textures.get(edge.texture).format.opaque;
                [u, v, width, f32::from(u8::from(opaque))]
            } else {
                see_through.map_or(SOLID, |see| see.sample)
            },
            dim: item.dim,
            padding: 0.0,
        }));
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
            .map(|&id| image_barrier(self.renderer.textures.get(id).image, &from, &to))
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
            .map(|&id| image_barrier(self.renderer.textures.get(id).image, &from, &to))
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
