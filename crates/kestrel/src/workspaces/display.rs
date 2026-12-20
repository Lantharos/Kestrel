use wayland_server::backend::ObjectId;

use crate::rect::Rect;
use crate::state::State;
use crate::workspaces::{DOWN, LEFT, RIGHT, UP};

impl State {
    pub(crate) fn move_to_display(&mut self, id: &ObjectId, direction: u32) {
        let Some(own) = self
            .windows
            .window(id)
            .and_then(|window| self.window_output(window))
            .and_then(|key| self.output(key))
            .map(|output| output.rect())
        else {
            return;
        };
        let Some((key, next)) = self
            .outputs
            .iter()
            .map(|output| (output.key(), output.rect()))
            .find(|&(_, other)| other != own && super::direction_to(own, other) == direction)
        else {
            return;
        };
        let carry = |rect: Rect| {
            let x = rect.x0 - own.x0;
            let y = rect.y0 - own.y0;
            let (x, y) = match direction {
                LEFT | RIGHT => (x * next.width() / own.width().max(1), y),
                UP | DOWN => (x, y * next.height() / own.height().max(1)),
                _ => (x, y),
            };
            rect.translate(next.x0 + x - rect.x0, next.y0 + y - rect.y0)
        };
        let window = self.windows.window_mut(id).expect("checked above");
        let (x, y) = window.position;
        let moved = carry(Rect::new(x, y, window.size.0, window.size.1));
        window.position = (moved.x0, moved.y0);
        window.restore = window.restore.map(carry);
        window.floating = window.floating.map(carry);
        window.tile_output = None;
        if window.fullscreen {
            self.set_fullscreen(id, true, Some(key));
            return;
        }
        self.fit_windows();
        self.configure_window(id);
        self.workspaces.dirty = true;
        self.recovery.windows_changed();
        self.damaged = true;
    }
}
