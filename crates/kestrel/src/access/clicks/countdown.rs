use crate::{
    Error,
    rect::Rect,
    render::texture::{ClientFormat, ShmUpload},
    scene::{Element, Motion},
    state::State,
};
use std::time::Instant;
use wayland_server::backend::ObjectId;

const WIDTH: usize = 60;
const ROW: usize = 8;
const STEPS: usize = ROW * ROW;

fn frames() -> Vec<u8> {
    let mut pixels = vec![0; WIDTH * WIDTH * STEPS * 4];
    for y in 0..WIDTH {
        for x in 0..WIDTH {
            let dx = x as f32 + 0.5 - WIDTH as f32 / 2.;
            let dy = y as f32 + 0.5 - WIDTH as f32 / 2.;
            let distance = WIDTH as f32 / 2. - dx.hypot(dy);
            if distance <= 0. {
                continue;
            }
            let start = (dx.atan2(-dy).rem_euclid(std::f32::consts::TAU) * STEPS as f32
                / std::f32::consts::TAU) as usize;
            let alpha = (distance.min(1.) * 255.) as u8;
            let color = if distance <= 1. {
                [0, 0, 0, alpha]
            } else if distance <= 3. {
                [alpha; 4]
            } else {
                [65, 65, 65, 95]
            };
            for step in start..STEPS {
                let offset = ((step / ROW * WIDTH + y) * ROW * WIDTH + step % ROW * WIDTH + x) * 4;
                pixels[offset..offset + 4].copy_from_slice(&color);
            }
        }
    }
    pixels
}

impl State {
    pub(crate) fn forget_countdown(&mut self) {
        self.access.clicks.texture = None;
    }

    pub(crate) fn prepare_countdown(&mut self) -> Result<(), Error> {
        let clicks = &mut self.access.clicks;
        if clicks.texture.is_some()
            || clicks
                .waiting
                .as_ref()
                .is_none_or(|c| c.start > Instant::now())
        {
            return Ok(());
        }
        let side = (ROW * WIDTH) as u32;
        let format = ClientFormat::from_fourcc(u32::from_le_bytes(*b"AR24")).unwrap();
        let texture = self.renderer.create_shm_texture((side, side), format)?;
        self.renderer.begin()?;
        self.renderer.upload(
            texture,
            &ShmUpload {
                pixels: &frames(),
                stride: 4 * side,
                damage: &[Rect::new(0, 0, side as i32, side as i32)],
            },
        )?;
        clicks.texture = Some(texture);
        Ok(())
    }

    pub(crate) fn click_countdown(&self) -> Option<Element> {
        let c = self.access.clicks.waiting.as_ref()?;
        let elapsed = Instant::now().checked_duration_since(c.start)?;
        let ratio = elapsed.as_secs_f32() / c.end.duration_since(c.start).as_secs_f32();
        let step = ((ratio * STEPS as f32) as usize).min(STEPS - 1);
        let dim = WIDTH as i32;
        let unit = 1. / ROW as f32;
        Some(Element {
            surface: ObjectId::null(),
            window: None,
            rect: Rect::new(
                c.at.0.floor() as i32 - dim / 2,
                c.at.1.floor() as i32 - dim / 2,
                dim,
                dim,
            ),
            texture: self.access.clicks.texture?,
            source: [
                (step % ROW) as f32 * unit,
                (step / ROW) as f32 * unit,
                unit,
                unit,
            ],
            input: false,
            crop_offset: (0, 0),
            glass: None,
            look: None,
            shadow: false,
            motion: Motion {
                opacity: (ratio * 4.).min(1.),
                ..Motion::default()
            },
            copy: None,
            lane: None,
            board: false,
            edge: None,
            piece: 0,
            shaped: None,
            dim: 0.,
        })
    }
}
