use ash::vk;
use wayland_server::protocol::wl_output::Transform;

use super::{ATTACHMENT, Draw, SAMPLED, SHARED, TargetDraw, access, attachment};
use crate::rect::Rect;
use crate::render::DrawItem;
use crate::render::blur::Level;
use crate::render::pipeline::{SOLID, SurfaceDraw, UNCLIPPED, UPRIGHT};

pub(crate) struct Turn {
    pub(crate) transform: Transform,
    pub(crate) tone: Option<vk::ImageView>,
    pub(crate) region: Rect,
    pub(crate) size: (u32, u32),
}

impl Draw<'_> {
    pub(crate) fn record_canvas(
        &mut self,
        items: &[DrawItem],
        canvas: &Level,
        fresh: bool,
        region: Rect,
        clear: [f32; 4],
    ) {
        let from = if fresh {
            access(
                vk::ImageLayout::UNDEFINED,
                vk::PipelineStageFlags2::NONE,
                vk::AccessFlags2::NONE,
                vk::QUEUE_FAMILY_IGNORED,
            )
        } else {
            SAMPLED
        };
        self.barrier(canvas.image, &from, &ATTACHMENT);
        self.paint(items, canvas.image, canvas.view, region, clear);
        self.barrier(canvas.image, &ATTACHMENT, &SAMPLED);
    }

    pub(crate) fn turn(&mut self, canvas: &Level, target: TargetDraw, turn: Turn) {
        let size = self.size;
        self.read_back(canvas.image, size, &SAMPLED, &target.readbacks);
        let family = self.renderer.gpu.family;
        let (from, to) = target.acquire(family);
        self.barrier(target.image, &from, &to);
        self.begin(target.view, turn.size, turn.region, None);
        self.bind_canvas(canvas.view, turn.tone);
        self.push(bytemuck::bytes_of(&SurfaceDraw {
            output: [turn.size.0 as f32, turn.size.1 as f32],
            opacity: 1.0,
            ignore_alpha: 1.0,
            destination: [0.0, 0.0, turn.size.0 as f32, turn.size.1 as f32],
            source: [0.0, 0.0, 1.0, 1.0],
            shape: [0.0; 4],
            radius: -1.0,
            outline: 0.0,
            round: 0.0,
            turn: turn.transform.into(),
            spin: UPRIGHT,
            clip: UNCLIPPED,
            see_through: [0.0; 2],
            sample: SOLID,
            dim: 0.0,
            padding: 0.0,
        }));
        unsafe { self.renderer.gpu.device.cmd_end_rendering(self.cmd) };
        self.barrier(target.image, &attachment(family), &SHARED);
    }
}

impl Draw<'_> {
    pub(super) fn bind_canvas(&self, view: vk::ImageView, tone: Option<vk::ImageView>) {
        match tone {
            Some(tone) => self.bind_toned(view, tone),
            None => self.bind_source(self.renderer.pipelines.surface, view),
        }
    }

    fn bind_toned(&self, view: vk::ImageView, tone: vk::ImageView) {
        let device = &self.renderer.gpu.device;
        let pipelines = &self.renderer.pipelines;
        let sampled = |view| {
            [vk::DescriptorImageInfo::default()
                .image_view(view)
                .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)]
        };
        let (image, tone) = (sampled(view), sampled(tone));
        let sampler = [vk::DescriptorImageInfo::default().sampler(pipelines.sampler)];
        unsafe {
            device.cmd_bind_pipeline(self.cmd, vk::PipelineBindPoint::GRAPHICS, pipelines.finish);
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
                        .image_info(&tone),
                ],
            );
        }
    }
}
