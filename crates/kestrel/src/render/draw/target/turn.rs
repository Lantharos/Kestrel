use ash::vk;
use wayland_server::protocol::wl_output::Transform;

use crate::rect::Rect;
use crate::render::DrawItem;
use crate::render::draw::{ATTACHMENT, Draw, SAMPLED, TargetDraw, access};
use crate::render::glass::Level;
use crate::render::pipeline::{SOLID, SurfaceDraw, UNCLIPPED, UPRIGHT};

pub(crate) struct Turn<'a> {
    pub(crate) transform: Transform,
    pub(crate) tone: Option<vk::ImageView>,
    pub(crate) regions: &'a [Rect],
    pub(crate) size: (u32, u32),
}

impl Draw<'_> {
    pub(crate) fn record_canvas(
        &mut self,
        items: &[DrawItem],
        canvas: &Level,
        fresh: bool,
        regions: &[Rect],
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
        self.paint(items, canvas.image, canvas.view, regions, clear);
        self.barrier(canvas.image, &ATTACHMENT, &SAMPLED);
    }

    pub(crate) fn turn(&mut self, canvas: &Level, target: TargetDraw, turn: Turn<'_>) {
        let size = self.size;
        self.read_back(canvas.image, size, &SAMPLED, &target.readbacks);
        let family = self.renderer.gpu.family;
        let (from, to) = target.acquire(family);
        self.barrier(target.image, &from, &to);
        for &region in turn.regions {
            self.begin(target.view, turn.size, region, None);
            self.bind_canvas(canvas.view, turn.tone, false);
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
        }
        self.finish_target(target, turn.regions);
    }
}

impl Draw<'_> {
    pub(in crate::render::draw) fn bind_canvas(
        &mut self,
        view: vk::ImageView,
        tone: Option<vk::ImageView>,
        blend: bool,
    ) {
        match tone {
            Some(tone) => {
                let pipeline = if blend {
                    self.renderer.pipelines.finish_blend
                } else {
                    self.renderer.pipelines.finish
                };
                self.bind_sources(pipeline, view, tone, false);
            }
            None => self.bind_source(self.renderer.pipelines.surface, view),
        }
    }
}
