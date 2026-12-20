use super::{Canvas, ObjectId, State, View};
use crate::{
    backend::{Gesture, GestureEvent},
    seat::AxisEvent,
    shortcuts::{CONTROL, SHIFT, SUPER},
    windows::LAYER_TOP,
};

#[derive(Default)]
pub(super) struct Input {
    pub(super) drag: Option<Drag>,
    last: Option<Click>,
    hold: Option<u32>,
    tapped: Option<u32>,
    pinch: Option<(View, Option<ObjectId>, Option<View>)>,
    gesture: Option<(Gesture, f64, f64)>,
}
struct Click {
    time: u32,
    point: (f64, f64),
    note: Option<u32>,
    workspace: u64,
}

pub(super) struct Drag {
    note: Option<u32>,
    button: u32,
    window: Option<ObjectId>,
    origin: (f64, f64),
    moved: bool,
}

impl Canvas {
    fn free(&mut self) {
        self.entered = None;
        self.coast = None;
        self.glide = None;
        self.overview = None;
    }
}

impl State {
    pub(super) fn board_target(&self, p: (f64, f64)) -> Option<Option<ObjectId>> {
        if !self.boards.active
            || self.lock.locked
            || !self.outputs.iter().any(|o| o.rect().contains(p.0, p.1))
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
            return e.window.clone().map(Some);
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
        self.boards
            .spaces
            .get_mut(&self.workspaces.active)
            .unwrap()
            .animate = true;
    }

    pub(super) fn zoom_at(&mut self, p: (f64, f64), factor: f32) {
        let c = self.boards.spaces.get_mut(&self.workspaces.active).unwrap();
        c.free();
        c.view.zoom(p, factor);
        self.workspaces.defer_board_scale();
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
            self.board_pan(
                f64::from(-dx * c.viewport.width() as f32 / 3.),
                f64::from(-dy * c.viewport.height() as f32 / 3.),
            );
            self.boards
                .spaces
                .get_mut(&self.workspaces.active)
                .unwrap()
                .animate = true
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
                    .replace(Click {
                        time,
                        point: p,
                        note: drag.note,
                        workspace: self.workspaces.active,
                    })
                    .is_some_and(|last| {
                        last.note == drag.note
                            && last.workspace == self.workspaces.active
                            && time.wrapping_sub(last.time) < 400
                            && (last.point.0 - p.0).hypot(last.point.1 - p.1) < 8.
                    })
                {
                    self.boards.input.last = None;
                    self.edit_board_note(drag.note, p);
                }
            }
            return true;
        }
        let Some(target) = self.board_target(p) else {
            return false;
        };
        let c = &self.boards.spaces[&self.workspaces.active];
        if button == 272 && target.is_none() && self.seat.edge.is_some() {
            return false;
        }
        if button != 274
            && (button != 272
                || target.is_some()
                    && (c.entered == target || c.view.scale >= 1. && c.entered.is_none()))
        {
            return false;
        }
        let note = if button == 272 && target.is_none() {
            self.note_at(p)
        } else {
            None
        };
        self.boards.input.drag = Some(Drag {
            note,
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
        self.boards.input.last = None;
        if let Some(id) = d.note {
            d.origin = p;
            let scale = self.boards.spaces[&self.workspaces.active].shown_view.scale;
            self.boards
                .notes
                .translate(id, dx as f32 / scale, dy as f32 / scale);
            self.damaged = true;
            return true;
        }
        let Some(id) = &d.window else {
            d.origin = p;
            self.board_pan(dx, dy);
            return true;
        };
        let c = self.boards.spaces.get_mut(&self.workspaces.active).unwrap();
        let Some(&r) = c.boxes.get(id) else {
            return true;
        };
        let scale = f64::from(c.view.scale);
        let (x, y) = ((dx / scale).round() as i32, (dy / scale).round() as i32);
        if (x, y) == (0, 0) {
            return true;
        }
        let target = c.snap(id, r.translate(x, y));
        c.move_window(id, target);
        d.origin.0 += f64::from(target.x0 - r.x0) * scale;
        d.origin.1 += f64::from(target.y0 - r.y0) * scale;
        self.damaged = true;
        true
    }

    pub(crate) fn board_axis(&mut self, event: &AxisEvent) -> bool {
        let p = self.seat.position;
        let Some(window) = self.board_target(p) else {
            return false;
        };
        let modifiers = self
            .shortcuts
            .symbols
            .as_ref()
            .map_or(0, |s| s.modifiers(self.seat.modifiers));
        let ctrl = modifiers & CONTROL != 0;
        if !ctrl && modifiers & SUPER != 0 {
            return false;
        }
        let c = &self.boards.spaces[&self.workspaces.active];
        if window.is_some()
            && (c.view.scale >= 1. || c.entered == window)
            && !(ctrl && modifiers & SUPER != 0)
        {
            return false;
        }
        if let AxisEvent::Stop { time, .. } = *event {
            self.coast(time)
        }
        if let AxisEvent::Value { time, axis, value } = *event {
            if ctrl {
                self.zoom_at(p, (-value as f32 * 0.02).exp())
            } else if axis == 0 && modifiers & SHIFT == 0 {
                self.sample_pan(time, 0., -value)
            } else {
                self.sample_pan(time, -value, 0.)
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
                        .is_some_and(|t| time.wrapping_sub(t) < 400)
                    && let Some(Some(id)) = self.board_target(p)
                {
                    self.boards.input.drag = Some(Drag {
                        note: None,
                        window: Some(id),
                        origin: p,
                        button: 0,
                        moved: true,
                    });
                }
                let canvas = self.boards.spaces.get_mut(&self.workspaces.active).unwrap();
                canvas.coast = None;
                if gesture == Gesture::Pinch {
                    self.boards.input.pinch =
                        Some((canvas.shown_view, canvas.entered.clone(), canvas.overview));
                    canvas.view = canvas.shown_view;
                    canvas.glide = None;
                }
                self.boards.velocity = Default::default();
                self.boards.velocity.record(time, 0., 0.);
                self.boards.input.gesture =
                    Some((gesture, if gesture == Gesture::Pinch { 1. } else { 0. }, 0.));
            }
            GestureEvent::Swipe { time, dx, dy, .. } => {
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
                    self.sample_pan(time, dx, dy)
                }
            }
            GestureEvent::Pinch { scale, dx, dy, .. } => {
                let Some((Gesture::Pinch, old, travel)) = &mut self.boards.input.gesture else {
                    return false;
                };
                let ratio = scale / *old;
                *old = scale;
                *travel += dx.hypot(dy);
                self.zoom_at(p, ratio as f32);
                self.board_pan(dx, dy);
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
            GestureEvent::End {
                time, cancelled, ..
            } => {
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
                if kind == Gesture::Pinch {
                    self.finish_pinch(p, x, y, cancelled);
                } else if !cancelled {
                    self.finish_board_swipe(time, x, y)
                }
            }
        }
        true
    }

    pub(super) fn finish_board_swipe(&mut self, time: u32, x: f64, y: f64) {
        if self.boards.spaces[&self.workspaces.active]
            .entered
            .is_none()
        {
            self.coast(time)
        } else if x.hypot(y) > 48. {
            if x.abs() > y.abs() {
                self.board_step(-x.signum() as f32, 0.)
            } else {
                self.board_step(0., -y.signum() as f32)
            }
        }
    }

    fn finish_pinch(&mut self, p: (f64, f64), scale: f64, travel: f64, cancelled: bool) {
        let Some((start, entered, overview)) = self.boards.input.pinch.take() else {
            return;
        };
        let target = self.board_target(p).flatten();
        let c = self.boards.spaces.get_mut(&self.workspaces.active).unwrap();
        if cancelled {
            c.view = start;
            c.entered = entered;
            c.overview = overview;
            c.animate = true;
        } else if travel >= 24. && (1. / 1.08..1.08).contains(&scale) {
            return;
        } else if scale > 1.15
            && let Some(id) = target
        {
            c.overview = Some(overview.unwrap_or(start));
            self.board_enter(id);
        } else if let Some(id) = entered {
            c.overview = overview;
            if scale < 1. / 1.15 {
                self.board_overview()
            } else {
                self.board_enter(id);
            }
        } else if (c.view.scale - 1.).abs() < 0.06 {
            c.view.zoom(p, 1. / c.view.scale);
            c.animate = true;
        }
        self.damaged = true;
    }
}
