use super::State;
use crate::backend::TouchEvent;

#[derive(Default)]
pub(super) struct Touches {
    points: Vec<(i32, f64, f64)>,
    taken: bool,
    fingers: usize,
    delta: (f64, f64),
    workspace: bool,
    tracking: bool,
    started_on_board: bool,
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
            let t = std::mem::take(&mut self.boards.touches);
            if t.workspace {
                self.swipe_ended(self.now(), 400., true)
            }
            if t.tracking {
                self.set_board(t.started_on_board)
            }
            if t.taken {
                self.boards.input.drag = None
            }
            return false;
        }
        if crate::confinement::kiosk() {
            return false;
        }
        let magnified = self.zoom_factor();
        let t = &mut self.boards.touches;
        match event {
            TouchEvent::Down {
                slot, x, y, time, ..
            } => {
                t.points.push((slot, x, y));
                t.fingers = t.fingers.max(t.points.len());
                t.delta = (0., 0.);
                if t.fingers == 1 {
                    t.started_on_board = self.boards.active;
                    let taken = self.board_button(time, 272, true, (x, y));
                    self.boards.touches.taken = taken;
                    return taken;
                }
                if t.fingers >= 3 {
                    self.boards.velocity = Default::default();
                    self.boards.velocity.record(time, 0., 0.);
                    self.boards.input.drag = None;
                    if t.workspace {
                        t.workspace = false;
                        self.swipe_ended(time, 400., true);
                    }
                    if !self.boards.touches.taken {
                        self.boards.touches.taken = true;
                        self.cancel_client_touches();
                    }
                    if self.touch_grab().is_some() {
                        self.finish_grab(true);
                    }
                    return true;
                }
                t.taken
            }
            TouchEvent::Motion {
                slot, x, y, time, ..
            } => {
                let Some(index) = t.points.iter().position(|p| p.0 == slot) else {
                    return false;
                };
                if !t.taken {
                    t.points[index] = (slot, x, y);
                    return false;
                }
                if t.fingers != t.points.len() {
                    return true;
                }
                let (cx, cy, r) = t.geometry();
                t.points[index] = (slot, x, y);
                let (nx, ny, nr) = t.geometry();
                let (dx, dy) = (nx - cx, ny - cy);
                t.delta.0 += dx * magnified;
                t.delta.1 += dy * magnified;
                match t.fingers {
                    4 if self.boards.enabled => {
                        let initial = f64::from(t.started_on_board);
                        let offset = t.delta.1;
                        t.tracking = true;
                        let distance = self
                            .main_output()
                            .map_or(400., |o| f64::from(o.rect().height()) * 0.55);
                        self.track_board(initial - offset / distance, None);
                    }
                    3 if self.boards.active => {
                        if self.boards.spaces[&self.workspaces.active]
                            .entered
                            .is_none()
                        {
                            self.sample_pan(time, dx, dy)
                        }
                    }
                    3 if !t.started_on_board => {
                        if t.workspace {
                            self.swipe_moved(time, (-dx * magnified) as f32, 400.)
                        } else if t.delta.0.abs() > 12. && t.delta.0.abs() > t.delta.1.abs() {
                            t.workspace = true;
                            let distance = -t.delta.0 as f32;
                            self.swipe_began(time);
                            self.swipe_moved(time, distance, 400.);
                        }
                    }
                    2 if self.boards.active => {
                        if r > 8. && nr > 8. {
                            self.zoom_at((cx, cy), (nr / r) as f32)
                        }
                        self.board_pan(dx, dy)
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
                if !finished.taken {
                    return false;
                }
                let (dx, dy) = finished.delta;
                if finished.workspace {
                    self.swipe_ended(time, 400., false)
                } else if finished.tracking {
                    self.set_board(if dy.abs() > 60. {
                        dy < 0.
                    } else {
                        finished.started_on_board
                    })
                } else if finished.fingers == 3 && self.boards.active {
                    self.finish_board_swipe(time, dx, dy);
                } else if finished.fingers == 1 {
                    self.board_button(time, 272, false, (x, y));
                }
                self.boards.input.drag = None;
                true
            }
            _ => false,
        }
    }
}
