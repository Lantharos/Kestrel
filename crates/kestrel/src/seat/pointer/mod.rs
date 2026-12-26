mod axis;
mod button;
mod constraint;
mod corners;
mod focus;

use wayland_server::Resource;

pub(crate) use axis::AxisEvent;
pub(crate) use constraint::{Bound, Constraint, Motion};
pub(crate) use corners::Corners;

use crate::output::travel;
use crate::rect::Rect;
use crate::seat::Cursor;
use crate::state::State;

impl State {
    pub(crate) fn pointer_relative(&mut self, time: u32, motion: Motion) {
        self.send_relative_motion(motion);
        if self.pointer_locked() {
            return;
        }
        let (x, y) = self.seat.position;
        let (dx, dy) = motion.delta;
        let wanted = self.confine((x + dx, y + dy));
        if self
            .outputs
            .iter()
            .any(|output| output.rect().contains(wanted.0, wanted.1))
        {
            return self.pointer_moved(time, wanted);
        }
        let displays: Vec<Rect> = self.outputs.iter().map(|output| output.rect()).collect();
        if let Some(reached) = travel(&displays, (x, y), wanted) {
            self.pointer_moved(time, reached);
        }
    }

    pub(crate) fn pointer_absolute(&mut self, time: u32, (x, y): (f64, f64)) {
        let bounds = self.layout_bounds();
        if bounds.is_empty() {
            return;
        }
        let position = (
            f64::from(bounds.x0) + x * f64::from(bounds.width()),
            f64::from(bounds.y0) + y * f64::from(bounds.height()),
        );
        self.absolute_motion(time, position);
    }

    pub(crate) fn pointer_moved_on(&mut self, output: u32, time: u32, (x, y): (f64, f64)) {
        let Some(shown) = self.outputs.iter().find(|shown| shown.key() == output) else {
            return;
        };
        self.seat.outside_host = false;
        let position = (
            x / shown.scale + f64::from(shown.origin.0),
            y / shown.scale + f64::from(shown.origin.1),
        );
        self.absolute_motion(time, position);
    }

    pub(crate) fn pointer_at(&mut self, time: u32, position: (f64, f64)) {
        if !self.pointer_constrained() {
            return self.pointer_moved(time, position);
        }
        let (x, y) = self.seat.position;
        let delta = (position.0 - x, position.1 - y);
        self.pointer_relative(
            time,
            Motion {
                delta,
                raw: delta,
                micros: u64::from(time) * 1000,
            },
        );
    }

    pub(crate) fn absolute_motion(&mut self, time: u32, position: (f64, f64)) {
        let last = self.seat.host_position.replace(position);
        if !self.pointer_constrained() {
            return self.pointer_moved(time, position);
        }
        if let Some(last) = last {
            let delta = (position.0 - last.0, position.1 - last.1);
            self.pointer_relative(
                time,
                Motion {
                    delta,
                    raw: delta,
                    micros: u64::from(time) * 1000,
                },
            );
        }
    }

    pub(crate) fn pointer_moved(&mut self, time: u32, position: (f64, f64)) {
        self.zoom_follows(position);
        self.pointer_placed(time, position);
    }

    pub(super) fn pointer_placed(&mut self, time: u32, position: (f64, f64)) {
        self.move_held_click(position);
        let from = std::mem::replace(&mut self.seat.position, position);
        self.access_pointer_moved(time, from);
        self.seat.moved_at = time;
        self.cursor_moved = true;
        self.cursor_over_captures();
        if self.board_drag(position) {
            return;
        }
        self.update_constraints();
        if matches!(self.seat.cursor, Cursor::Surface { .. }) && !self.cursor_on_plane {
            self.damaged = true;
        }
        if self.update_selection() {
            return;
        }
        self.follow_x11_drag();
        if self.pointer_dragging() {
            self.drag_motion(time, position);
            if !self.dragging_from_x11() {
                return;
            }
        }
        if self.update_grab() {
            return;
        }
        if self.visual_pointer(0, time, position, "move") {
            return;
        }
        self.send_pointer_position();
        if let Some(focus) = self.seat.pointer_focus.clone() {
            let window = self.windows.root_of(&self.root_surface(&focus));
            self.check_alive(&window);
        }
    }

    pub(crate) fn surfaces_moved_under_pointer(&mut self) {
        self.send_pointer_position();
        if let Some(focus) = self.seat.pointer_focus.clone() {
            for pointer in self.seat.pointers_for(&focus) {
                if pointer.version() >= 5 {
                    pointer.frame();
                }
            }
        }
    }

    pub(crate) fn scene_changed_under_pointer(&mut self, damage: &[Rect]) {
        let (x, y) = self.seat.position;
        if self.seat.buttons == 0
            && !self.dragging()
            && damage.iter().any(|rect| rect.contains(x, y))
        {
            self.refocus_pointer();
        }
    }

    pub(crate) fn pointer_left(&mut self) {
        self.corners.cancel();
        self.cancel_click();
        self.seat.outside_host = true;
        self.seat.host_position = None;
        if self.seat.buttons != 0 {
            if self.pointer_dragging() {
                self.cancel_drag();
            }
            if self.touch_grab().is_none() && self.windows.keyboard_grab.is_none() {
                self.finish_grab(true);
            }
            self.seat.buttons = 0;
            self.seat.swallowed.clear();
        }
        self.set_pointer_focus(None);
    }
}
