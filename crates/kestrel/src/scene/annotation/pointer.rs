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

fn picture(size: u32) -> (u32, Vec<u8>) {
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
            let color = [255., 101., 76.];
            pixels.extend(color.map(|c| (c * ink + 255. * (rim - ink)).round() as u8));
            pixels.push((255. * (rim + shadow * (1. - rim))).round() as u8);
        }
    }
    (side, pixels)
}

#[derive(Default)]
pub(super) struct Pointer {
    pub(super) position: Option<(f64, f64)>,
    pub(super) active: bool,
    image: Option<(u32, TextureId)>,
}

impl State {
    pub(crate) fn agent_pointing(&self) -> bool {
        self.annotation.pointer.active
    }

    pub(crate) fn pointer_target(&self) -> (f64, f64) {
        let pointer = &self.annotation.pointer;
        pointer
            .position
            .filter(|_| pointer.active)
            .unwrap_or(self.seat.position)
    }

    pub(crate) fn move_agent(&mut self, time: u32, position: (f64, f64)) {
        if self.annotation.observer.is_none() || self.lock.locked {
            return;
        }
        let pointer = &mut self.annotation.pointer;
        self.damaged |= pointer.position.replace(position) != Some(position);
        pointer.active = true;
        self.seat.moved_at = time;
        if self.dragging() {
            self.drag_motion(time)
        } else {
            self.send_pointer_position()
        }
    }

    pub(crate) fn human_pointer(&mut self) {
        if self.annotation.pointer.active {
            self.annotation.pointer.active = false;
            self.seat.moved_at = self.now();
            self.surfaces_moved_under_pointer();
        }
    }

    pub(crate) fn clear_agent(&mut self) {
        self.damaged |= self.annotation.pointer.position.take().is_some();
        self.human_pointer();
    }

    pub(super) fn prepare_agent(&mut self) -> Result<(), Error> {
        let size = self.cursor_theme.size();
        let pointer = &mut self.annotation.pointer;
        if pointer.position.is_none() || pointer.image.is_some_and(|(old, _)| old == size) {
            return Ok(());
        }
        let (side, pixels) = picture(size * 2);
        let texture = self.annotation_texture(side, &pixels)?;
        if let Some((_, old)) = self.annotation.pointer.image.replace((size, texture)) {
            self.renderer.textures.remove(old);
        }
        Ok(())
    }

    pub(super) fn draw_agent(&self, elements: &mut Vec<Element>) {
        let pointer = &self.annotation.pointer;
        let (Some((x, y)), Some((size, texture))) = (pointer.position, pointer.image) else {
            return;
        };
        let unit = size as f64 / 24.;
        let hot = (4. * unit).round() as i32;
        let side = (32. * unit).round() as i32;
        elements.push(Element {
            surface: ObjectId::null(),
            window: None,
            rect: Rect::new(x.floor() as i32 - hot, y.floor() as i32 - hot, side, side),
            texture,
            source: [0., 0., 1., 1.],
            input: false,
            crop_offset: (0, 0),
            glass: None,
            look: None,
            shadow: false,
            lane: None,
            motion: Motion::default(),
            copy: None,
            piece: 0,
            shaped: None,
            dim: 0.,
        });
    }
}
