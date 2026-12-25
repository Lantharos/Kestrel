use super::{Element, Error, Motion, ObjectId, Rect, State, TextureId};

fn triangle(x: f32, y: f32) -> f32 {
    let x = x - 4.;
    let y = y - 4.;
    let side = (0.33 * y - x).max(0.33 * x - y) * 0.95;
    let notch = (x.min(y) + 0.26 * x.max(y) - 10.8) * 0.968;
    side.max(notch)
}

fn coverage(distance: f32, unit: f32) -> f32 {
    (0.5 - distance * unit).clamp(0., 1.)
}

fn picture(size: u32, [r, g, b]: [u8; 3]) -> (u32, Vec<u8>) {
    let unit = size as f32 / 24.;
    let side = (32. * unit).round() as u32;
    let mut pixels = Vec::with_capacity((side * side * 4) as usize);
    for row in 0..side {
        for col in 0..side {
            let x = (col as f32 + 0.5) / unit;
            let y = (row as f32 + 0.5) / unit;
            let arrow = triangle(x, y);
            let ink = coverage(arrow, unit);
            let rim = coverage(arrow - 1.45, unit);
            let shadow = 0.48 * (1. - (triangle(x, y - 1.) - 1.).max(0.) / 3.).max(0.);
            let color = [b, g, r].map(f32::from);
            pixels.extend(color.map(|c| (c * ink + 255. * (rim - ink)).round() as u8));
            pixels.push((255. * (rim + shadow * (1. - rim))).round() as u8);
        }
    }
    (side, pixels)
}

#[derive(Default)]
pub(super) struct Pointer {
    pub(super) position: Option<(f64, f64)>,

    pub(super) image: Option<(u32, TextureId)>,
}

impl State {
    pub(crate) fn place_agent(&mut self, position: (f64, f64)) {
        self.damaged |= self.annotation.pointer.position.replace(position) != Some(position);
    }

    pub(crate) fn agent_position(&self) -> Option<(f64, f64)> {
        self.annotation.pointer.position
    }
    pub(crate) fn clear_agent(&mut self) {
        self.damaged |= self.annotation.pointer.position.take().is_some();
        self.leave_agent_seat();
    }

    pub(super) fn prepare_agent(&mut self) -> Result<(), Error> {
        let size = self.cursor_theme.size();
        let pointer = &mut self.annotation.pointer;
        if pointer.position.is_none() || pointer.image.is_some_and(|(old, _)| old == size) {
            return Ok(());
        }
        let (side, pixels) = picture(size * 2, self.annotation.accent.unwrap_or([76, 101, 255]));
        let texture = self.renderer.create_picture((side, side), &pixels)?;
        if let Some((_, old)) = self.annotation.pointer.image.replace((size, texture)) {
            self.renderer.textures.remove(old);
        }
        Ok(())
    }

    pub(super) fn draw_agent(
        &self,
        position: Option<(f64, f64)>,
        elements: &mut Vec<Element>,
        frame: Rect,
        motion: Motion,
    ) {
        let pointer = &self.annotation.pointer;
        let (Some((x, y)), Some((size, texture))) = (position, pointer.image) else {
            return;
        };
        if !frame.contains(x + f64::from(frame.x0), y + f64::from(frame.y0)) {
            return;
        }
        let unit = size as f64 / 24.;
        let hot = (4. * unit).round() as i32;
        let side = (32. * unit).round() as i32;
        elements.push(Element {
            board: false,
            surface: ObjectId::null(),
            window: None,
            rect: Rect::new(
                frame.x0 + x.floor() as i32 - hot,
                frame.y0 + y.floor() as i32 - hot,
                side,
                side,
            ),
            texture,
            source: [0., 0., 1., 1.],
            input: false,
            crop_offset: (0, 0),
            glass: None,
            look: None,
            shadow: false,
            lane: None,
            motion,
            copy: None,
            edge: None,
            piece: 0,
            shaped: None,
            dim: 0.,
        });
    }
}
