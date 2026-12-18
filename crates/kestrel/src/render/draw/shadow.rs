use crate::render::ShadowDraw;
use crate::render::draw::Draw;
use crate::render::pipeline::ShadowPass;

impl Draw<'_> {
    pub(super) fn shadow(&mut self, shadow: ShadowDraw) {
        self.bind_pipeline(self.renderer.pipelines.shadow);
        let extent = shadow.extent();
        let mut pass = ShadowPass {
            output: [self.output.0 as f32, self.output.1 as f32],
            blur: shadow.blur,
            alpha: shadow.alpha,
            destination: extent.array(),
            shape: shadow.caster().array(),
            hole: shadow.frame.array(),
            radius: shadow.radius,
            padding: [0.0; 3],
        };
        let inset = shadow.radius.max(0.0) + 1.0;
        let hole_x0 = (shadow.frame.x + inset).max(extent.x);
        let hole_y0 = (shadow.frame.y + inset).max(extent.y);
        let hole_x1 = (shadow.frame.x + shadow.frame.width - inset).min(extent.x + extent.width);
        let hole_y1 = (shadow.frame.y + shadow.frame.height - inset).min(extent.y + extent.height);
        if hole_x1 <= hole_x0 || hole_y1 <= hole_y0 {
            self.push(bytemuck::bytes_of(&pass));
            return;
        }
        let ex0 = extent.x;
        let ey0 = extent.y;
        let ex1 = extent.x + extent.width;
        let ey1 = extent.y + extent.height;
        let strips = [
            [ex0, ey0, ex1 - ex0, hole_y0 - ey0],
            [ex0, hole_y1, ex1 - ex0, ey1 - hole_y1],
            [ex0, hole_y0, hole_x0 - ex0, hole_y1 - hole_y0],
            [hole_x1, hole_y0, ex1 - hole_x1, hole_y1 - hole_y0],
        ];
        for strip in strips {
            if strip[2] > 0.0 && strip[3] > 0.0 {
                pass.destination = strip;
                self.push(bytemuck::bytes_of(&pass));
            }
        }
    }
}
