use super::{Canvas, ObjectId, State};
use crate::{
    backend::{Gesture, GestureEvent},
    seat::AxisEvent,
    shortcuts::CONTROL,
    windows::LAYER_TOP,
};

#[derive(Default)]
pub(super) struct Input {
    pub(super) drag: Option<Drag>,
    last: Option<(u32, (f64, f64))>,
    hold: Option<u32>,
    tapped: Option<u32>,
    gesture: Option<(Gesture, f64, f64)>,
}
pub(super) struct Drag {
    button: u32,
    window: Option<ObjectId>,
    origin: (f64, f64),
    moved: bool,
}

impl Canvas {
    fn free(&mut self) {
        self.entered = None;
        self.glide = None;
        self.overview = None;
    }
}

impl State {
    fn board_target(&self, p: (f64, f64)) -> Option<Option<ObjectId>> {
        if !self.boards.active || self.lock.locked || !self.main_output()?.rect().contains(p.0, p.1)
        {
            return None;
        }
        let Some(e) = self
            .scene
            .elements
            .iter()
            .rev()
            .find(|e| e.accepts_input(&self.surfaces, p))
        else {
            return Some(None);
        };
        if e.board {
            return Some(e.window.clone());
        }
        let root = self.root_surface(&e.surface);
        self.windows
            .layers
            .iter()
            .any(|layer| layer.surface == root && layer.current.layer < LAYER_TOP)
            .then_some(None)
    }

    pub(crate) fn board_fit(&mut self) {
        let c = self.boards.spaces.get_mut(&self.workspaces.active).unwrap();
        c.free();
        c.fit = true;
        c.animate = true;
        self.damaged = true;
    }

    pub(crate) fn board_zoom(&mut self, factor: f32) {
        let r = self.boards.spaces[&self.workspaces.active].viewport;
        self.zoom_at(
            (
                f64::from(r.x0 + r.width() / 2),
                f64::from(r.y0 + r.height() / 2),
            ),
            factor,
        );
    }

    pub(super) fn zoom_at(&mut self, p: (f64, f64), factor: f32) {
        let c = self.boards.spaces.get_mut(&self.workspaces.active).unwrap();
        c.free();
        c.view.zoom(p, factor);
        self.damaged = true;
    }

    pub(super) fn board_pan(&mut self, dx: f64, dy: f64) {
        let c = self.boards.spaces.get_mut(&self.workspaces.active).unwrap();
        c.free();
        c.view.x += dx as f32;
        c.view.y += dy as f32;
        self.damaged = true;
    }

    pub(crate) fn board_step(&mut self, dx: f32, dy: f32) {
        let c = &self.boards.spaces[&self.workspaces.active];
        if c.entered.is_none() {
            self.board_pan(f64::from(-dx * 320.), f64::from(-dy * 320.))
        } else if let Some(id) = c.neighbor(dx, dy) {
            self.board_enter(id);
        } else if dy < 0. {
            self.board_overview()
        }
    }

    pub(crate) fn board_button(
        &mut self,
        time: u32,
        button: u32,
        pressed: bool,
        p: (f64, f64),
    ) -> bool {
        if !self.boards.active || self.lock.locked || self.windows.grab.is_some() {
            return false;
        }
        if !pressed {
            if self
                .boards
                .input
                .drag
                .as_ref()
                .is_none_or(|d| d.button != button)
            {
                return false;
            }
            let drag = self.boards.input.drag.take().unwrap();
            if !drag.moved && button == 272 {
                if let Some(id) = drag.window {
                    self.board_enter(id);
                } else if self
                    .boards
                    .input
                    .last
                    .replace((time, p))
                    .is_some_and(|(t, q)| {
                        time.wrapping_sub(t) < 350 && (q.0 - p.0).hypot(q.1 - p.1) < 8.
                    })
                {
                    self.boards.input.last = None;
                    self.board_fit();
                }
            }
            return true;
        }
        let Some(target) = self.board_target(p) else {
            return false;
        };
        let c = &self.boards.spaces[&self.workspaces.active];
        if button != 274
            && (button != 272
                || target.is_some()
                    && (c.entered == target || c.view.scale >= 1. && c.entered.is_none()))
        {
            return false;
        }
        self.boards.input.drag = Some(Drag {
            button,
            window: if button == 274 { None } else { target },
            origin: p,
            moved: false,
        });
        true
    }

    pub(crate) fn board_drag(&mut self, p: (f64, f64)) -> bool {
        let Some(d) = &mut self.boards.input.drag else {
            return false;
        };
        if self.lock.locked || !self.boards.active {
            return false;
        }
        let (dx, dy) = (p.0 - d.origin.0, p.1 - d.origin.1);
        if !d.moved && dx.hypot(dy) < 4. {
            return true;
        }
        d.moved = true;
        let Some(id) = &d.window else {
            d.origin = p;
            self.board_pan(dx, dy);
            return true;
        };
        let c = self.boards.spaces.get_mut(&self.workspaces.active).unwrap();
        let Some(r) = c.boxes.get(id) else {
            return true;
        };
        let scale = f64::from(c.view.scale);
        let (x, y) = ((dx / scale).round() as i32, (dy / scale).round() as i32);
        if (x, y) == (0, 0) {
            return true;
        }
        let target = r.translate(x, y);
        c.move_window(id, target);
        d.origin.0 += f64::from(x) * scale;
        d.origin.1 += f64::from(y) * scale;
        self.damaged = true;
        true
    }

    pub(crate) fn board_axis(&mut self, event: &AxisEvent) -> bool {
        let p = self.seat.position;
        let Some(window) = self.board_target(p) else {
            return false;
        };
        let ctrl = self
            .shortcuts
            .symbols
            .as_ref()
            .is_some_and(|s| s.modifiers(self.seat.modifiers) & CONTROL != 0);
        let c = &self.boards.spaces[&self.workspaces.active];
        if !ctrl && window.is_some() && (c.view.scale >= 1. || c.entered == window) {
            return false;
        }
        if let AxisEvent::Value { axis, value, .. } = *event {
            if ctrl {
                self.zoom_at(p, (-value as f32 * 0.02).exp())
            } else if axis == 0 {
                self.board_pan(0., -value)
            } else {
                self.board_pan(-value, 0.)
            }
        }
        true
    }

    pub(crate) fn board_gesture(&mut self, event: &GestureEvent) -> bool {
        if !self.boards.active || self.lock.locked {
            return false;
        }
        let p = self.seat.position;
        match *event {
            GestureEvent::Begin {
                gesture,
                fingers,
                time,
                ..
            } => {
                if gesture == Gesture::Hold && fingers == 3 {
                    self.boards.input.hold = Some(time);
                    return true;
                }
                if !(gesture == Gesture::Swipe && fingers == 3
                    || gesture == Gesture::Pinch && fingers == 2)
                    || self.board_target(p).is_none()
                {
                    return false;
                }
                if gesture == Gesture::Swipe
                    && self
                        .boards
                        .input
                        .tapped
                        .take()
                        .is_some_and(|t| time.wrapping_sub(t) < 350)
                    && let Some(Some(id)) = self.board_target(p)
                {
                    self.boards.input.drag = Some(Drag {
                        window: Some(id),
                        origin: p,
                        button: 0,
                        moved: true,
                    });
                }
                self.boards.input.gesture =
                    Some((gesture, if gesture == Gesture::Pinch { 1. } else { 0. }, 0.));
            }
            GestureEvent::Swipe { dx, dy, .. } => {
                let Some((Gesture::Swipe, x, y)) = &mut self.boards.input.gesture else {
                    return false;
                };
                *x += dx;
                *y += dy;
                if self
                    .boards
                    .input
                    .drag
                    .as_ref()
                    .is_some_and(|d| d.button == 0)
                {
                    let point = (p.0 + *x, p.1 + *y);
                    return self.board_drag(point);
                }
                if self.boards.spaces[&self.workspaces.active]
                    .entered
                    .is_none()
                {
                    self.board_pan(dx, dy)
                }
            }
            GestureEvent::Pinch { scale, .. } => {
                let Some((Gesture::Pinch, old, _)) = &mut self.boards.input.gesture else {
                    return false;
                };
                let ratio = scale / *old;
                *old = scale;
                if self.boards.spaces[&self.workspaces.active]
                    .entered
                    .is_none()
                {
                    self.zoom_at(p, ratio as f32)
                }
            }
            GestureEvent::End {
                gesture: Gesture::Hold,
                time,
                ..
            } => {
                let Some(start) = self.boards.input.hold.take() else {
                    return false;
                };
                if time.wrapping_sub(start) < 250 {
                    self.boards.input.tapped = Some(time)
                }
            }
            GestureEvent::End { cancelled, .. } => {
                if self
                    .boards
                    .input
                    .drag
                    .as_ref()
                    .is_some_and(|d| d.button == 0)
                {
                    self.boards.input.drag = None;
                    self.boards.input.gesture = None;
                    return true;
                }
                let Some((kind, x, y)) = self.boards.input.gesture.take() else {
                    return false;
                };
                if cancelled {
                    return true;
                }
                if kind == Gesture::Pinch {
                    if x < 0.85
                        && self.boards.spaces[&self.workspaces.active]
                            .entered
                            .is_some()
                    {
                        self.board_overview()
                    } else if x > 1.15
                        && let Some(Some(id)) = self.board_target(p)
                    {
                        self.board_enter(id);
                    }
                } else if self.boards.spaces[&self.workspaces.active]
                    .entered
                    .is_some()
                    && x.hypot(y) > 40.
                {
                    if x.abs() > y.abs() {
                        self.board_step(-x.signum() as f32, 0.)
                    } else {
                        self.board_step(0., -y.signum() as f32)
                    }
                }
            }
        }
        true
    }
}
