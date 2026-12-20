use super::State;
use crate::backend::TouchEvent;

#[derive(Default)]
pub(super) struct Touches {
    points: Vec<(i32, f64, f64)>,
    taken: bool,
    vertical: f64,
    fingers: usize,
}
impl Touches {
    fn geometry(&self) -> (f64, f64, f64) {
        let n = self.points.len() as f64;
        let x = self.points.iter().map(|p| p.1).sum::<f64>() / n;
        let y = self.points.iter().map(|p| p.2).sum::<f64>() / n;
        let r = self
            .points
            .iter()
            .map(|p| (p.1 - x).hypot(p.2 - y))
            .sum::<f64>()
            / n;
        (x, y, r)
    }
}

impl State {
    pub(crate) fn board_touch(&mut self, event: TouchEvent) -> bool {
        if self.lock.locked || matches!(event, TouchEvent::Cancel) {
            self.boards.touches = Default::default();
            self.boards.input.drag = None;
            return false;
        }
        if !self.boards.enabled && self.boards.touches.points.is_empty() {
            return false;
        }
        let t = &mut self.boards.touches;
        match event {
            TouchEvent::Down {
                slot, x, y, time, ..
            } => {
                t.points.push((slot, x, y));
                t.fingers = t.fingers.max(t.points.len());
                if t.fingers == 1 {
                    let taken = self.board_button(time, 272, true, (x, y));
                    self.boards.touches.taken = taken;
                    return taken;
                }
                if t.fingers == 4 || self.boards.active && t.fingers >= 3 {
                    if !t.taken {
                        t.taken = true;
                        self.cancel_client_touches();
                    }
                    self.boards.input.drag = None;
                    return true;
                }
                t.taken
            }
            TouchEvent::Motion { slot, x, y, .. } => {
                if t.points.is_empty() {
                    return false;
                }
                let (cx, cy, r) = t.geometry();
                let Some(point) = t.points.iter_mut().find(|p| p.0 == slot) else {
                    return false;
                };
                *point = (slot, x, y);
                if !t.taken {
                    return false;
                }
                if t.fingers != t.points.len() {
                    return true;
                }
                let (nx, ny, nr) = t.geometry();
                match t.fingers {
                    4 => t.vertical += ny - cy,
                    2 | 3 if self.boards.active => {
                        if t.fingers == 2 && r > 8. && nr > 8. {
                            self.zoom_at((cx, cy), (nr / r) as f32)
                        }
                        self.board_pan(nx - cx, ny - cy)
                    }
                    1 => {
                        self.board_drag((x, y));
                    }
                    _ => {}
                }
                true
            }
            TouchEvent::Up { slot, time } => {
                let Some(index) = t.points.iter().position(|p| p.0 == slot) else {
                    return false;
                };
                let (_, x, y) = t.points.swap_remove(index);
                if !t.points.is_empty() {
                    return t.taken;
                }
                let finished = std::mem::take(t);
                if finished.taken {
                    if finished.fingers == 4 && finished.vertical.abs() > 60. {
                        self.set_board(finished.vertical < 0.)
                    } else if finished.fingers == 1 {
                        self.board_button(time, 272, false, (x, y));
                    }
                    self.boards.input.drag = None;
                }
                finished.taken
            }
            _ => false,
        }
    }
}
