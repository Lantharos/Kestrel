use wayland_server::backend::ObjectId;
use xkbcommon::xkb::{Keysym, keysyms};

use super::{EDGE_BOTTOM, EDGE_RIGHT, Grab, Snapped};
use crate::rect::Rect;
use crate::shortcuts::CONTROL;
use crate::state::State;

pub(crate) struct KeyboardGrab {
    original: Rect,
    snapped: Option<Snapped>,
    pub(super) delta: (f64, f64),
}

impl State {
    pub(crate) fn start_window_keys(&mut self, id: &ObjectId, resize: bool) {
        if self.windows.grab.is_some() || self.lock.locked {
            return;
        }
        let Some(window) = self.windows.window(id) else {
            return;
        };
        if !window.visible() || window.fullscreen || window.maximized {
            return;
        }
        let Some(original) = self.windows.frame(window, &self.surfaces) else {
            return;
        };
        let snapped = window.snapped;
        if resize {
            self.start_resize(id, EDGE_RIGHT | EDGE_BOTTOM);
        } else {
            if let Some(window) = self.windows.window_mut(id) {
                window.snapped = None;
            }
            self.start_move(id);
        }
        if self.windows.grab.is_none() {
            return;
        }
        self.windows.keyboard_grab = Some(KeyboardGrab {
            original,
            snapped,
            delta: (0., 0.),
        });
    }

    pub(crate) fn key_grab(&mut self, symbol: Keysym, modifiers: u8) -> bool {
        let Some(keyboard) = self.windows.keyboard_grab.as_ref() else {
            return false;
        };
        let Some(grab) = self.windows.grab.as_ref() else {
            return false;
        };
        let id = grab.window().clone();
        let step = if modifiers & CONTROL != 0 { 1 } else { 10 };
        let resize = matches!(grab, Grab::Resize { .. });
        let (mut w, mut h) = (step, step);
        if resize && let Some(window) = self.windows.window(&id) {
            let (cw, ch) = window.grid.increment;
            if cw > 1 {
                w = cw
            }
            if ch > 1 {
                h = ch
            }
        }
        let (x, y) = match symbol.raw() {
            keysyms::KEY_Left | keysyms::KEY_KP_Left => (-w, 0),
            keysyms::KEY_Right | keysyms::KEY_KP_Right => (w, 0),
            keysyms::KEY_Up | keysyms::KEY_KP_Up => (0, -h),
            keysyms::KEY_Down | keysyms::KEY_KP_Down => (0, h),
            keysyms::KEY_Escape => {
                let (original, snapped) = (keyboard.original, keyboard.snapped);
                if let Some(window) = self.windows.window_mut(&id) {
                    window.size = (original.width(), original.height());
                    window.position = (original.x0, original.y0);
                    window.snapped = snapped;
                }
                self.end_grab();
                if !resize {
                    self.configure_window(&id);
                }
                self.damaged = true;
                return false;
            }
            keysyms::KEY_Return | keysyms::KEY_KP_Enter | keysyms::KEY_space => {
                self.end_grab();
                return false;
            }
            _ => return false,
        };
        if let Some(keyboard) = &mut self.windows.keyboard_grab {
            keyboard.delta.0 += f64::from(x);
            keyboard.delta.1 += f64::from(y);
        }
        self.update_grab();
        true
    }
}
