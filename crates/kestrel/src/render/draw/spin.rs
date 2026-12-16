use super::{Draw, SAMPLED, SHARED, TargetDraw, attachment};
use crate::rect::Rect;
use crate::render::blur::Level;
use crate::render::draw::Turn;
use crate::render::pipeline::{SOLID, SurfaceDraw};
use crate::render::texture::TextureId;

const BACKDROP: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

#[derive(Clone, Copy)]
pub(crate) struct Spin {
    pub(crate) angle: f32,
    pub(crate) layer: (f32, f32),
    pub(crate) scale: f32,
    pub(crate) picture: Option<Picture>,
}

#[derive(Clone, Copy)]
pub(crate) struct Picture {
    pub(crate) texture: TextureId,
    pub(crate) angle: f32,
    pub(crate) size: (f32, f32),
    pub(crate) opacity: f32,
}

impl Draw<'_> {
    pub(crate) fn spin(&mut self, canvas: &Level, target: TargetDraw, turn: Turn, spin: Spin) {
        let size = self.size;
        self.read_back(canvas.image, size, &SAMPLED, &target.readbacks);
        let family = self.renderer.gpu.family;
        let (from, to) = target.acquire(family);
        self.barrier(target.image, &from, &to);
        let screen = (turn.size.0 as f32, turn.size.1 as f32);
        let full = Rect::new(0, 0, turn.size.0 as i32, turn.size.1 as i32);
        self.begin(target.view, turn.size, full, Some(BACKDROP));
        let clip = [spin.layer.0 / 2.0, spin.layer.1 / 2.0];
        let quad = |size: (f32, f32), angle: f32, opacity: f32| SurfaceDraw {
            output: [screen.0, screen.1],
            opacity,
            ignore_alpha: 1.0,
            destination: [
                (screen.0 - size.0) / 2.0,
                (screen.1 - size.1) / 2.0,
                size.0,
                size.1,
            ],
            source: [0.0, 0.0, 1.0, 1.0],
            shape: [0.0; 4],
            radius: -1.0,
            outline: 0.0,
            round: 0.0,
            turn: turn.transform.into(),
            spin: [angle.cos(), angle.sin()],
            clip,
            see_through: [0.0; 2],
            dim: 0.0,
            padding: 0.0,
            sample: SOLID,
        };
        self.bind_canvas(canvas.view, turn.tone);
        let canvas_size = (screen.0 * spin.scale, screen.1 * spin.scale);
        self.push(bytemuck::bytes_of(&quad(canvas_size, spin.angle, 1.0)));
        if let Some(picture) = spin.picture {
            let texture = self.renderer.textures.get(picture.texture);
            self.bind_canvas(texture.view, turn.tone);
            self.push(bytemuck::bytes_of(&quad(
                picture.size,
                picture.angle,
                picture.opacity,
            )));
            self.renderer.textures.get_mut(picture.texture).last_used = self.renderer.serial;
        }
        unsafe { self.renderer.gpu.device.cmd_end_rendering(self.cmd) };
        self.barrier(target.image, &attachment(family), &SHARED);
    }
}
