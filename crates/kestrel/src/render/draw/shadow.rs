use ash::vk;

use crate::render::ShadowDraw;
use crate::render::draw::Draw;
use crate::render::pipeline::ShadowPass;

impl Draw<'_> {
    pub(super) fn shadow(&self, shadow: ShadowDraw) {
        unsafe {
            self.renderer.gpu.device.cmd_bind_pipeline(
                self.cmd,
                vk::PipelineBindPoint::GRAPHICS,
                self.renderer.pipelines.shadow,
            )
        };
        self.push(bytemuck::bytes_of(&ShadowPass {
            output: [self.output.0 as f32, self.output.1 as f32],
            blur: shadow.blur,
            alpha: shadow.alpha,
            destination: shadow.extent().array(),
            shape: shadow.caster().array(),
            hole: shadow.frame.array(),
            radius: shadow.radius,
            padding: [0.0; 3],
        }));
    }
}
