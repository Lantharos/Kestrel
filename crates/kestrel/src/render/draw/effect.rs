use ash::vk;

use crate::rect::Rect;
use crate::render::draw::{ATTACHMENT, Alpha, Draw, SAMPLED, glass};
use crate::render::{DrawItem, Effect};

impl Draw<'_> {
    pub(super) fn filtered(
        &mut self,
        image: vk::Image,
        view: vk::ImageView,
        item: &DrawItem,
        effect: &Effect,
        region: Rect,
    ) {
        if self.blur.is_none() && (!item.bar || !effect.passes.is_empty()) {
            if item.bar {
                let texture = self.renderer.textures.get(item.texture);
                let (view, alpha) = (texture.view, Alpha::of(texture.format));
                self.textured(item, view, &[], alpha, None);
            }
            return;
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
                return;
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
            self.textured(
                item,
                source,
                &previous[..index],
                Alpha::Ignored,
                Some(stage),
            );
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
            self.textured(
                item,
                source,
                &previous[..pass_count],
                Alpha::Ignored,
                Some(effect),
            );
        } else {
            for rect in &effect.clips {
                let clip = rect.intersect(region);
                if !clip.is_empty() {
                    self.scissor(clip);
                    self.textured(
                        item,
                        source,
                        &previous[..pass_count],
                        Alpha::Ignored,
                        Some(effect),
                    );
                }
            }
            self.scissor(region);
        }
    }

    pub(super) fn bind_effect(
        &mut self,
        item: &DrawItem,
        effect: &Effect,
        view: vk::ImageView,
        previous: &[vk::ImageView],
    ) {
        self.bind_pipeline(effect.pipeline);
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
    }
}
