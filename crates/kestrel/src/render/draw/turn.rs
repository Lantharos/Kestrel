use ash::vk;
use wayland_server::protocol::wl_output::Transform;

use super::{ATTACHMENT, Draw, SAMPLED, SHARED, TargetDraw, access, attachment};
use crate::rect::Rect;
use crate::render::DrawItem;
use crate::render::blur::Level;
use crate::render::pipeline::{SurfaceDraw, UNCLIPPED, UPRIGHT};

pub(crate) struct Turn {
    pub(crate) transform: Transform,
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
        self.bind_source(self.renderer.pipelines.surface, canvas.view);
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
        }));
        unsafe { self.renderer.gpu.device.cmd_end_rendering(self.cmd) };
        self.barrier(target.image, &attachment(family), &SHARED);
    }
}
