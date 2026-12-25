use wayland_server::backend::ObjectId;

use crate::state::State;

impl State {
    pub(crate) fn move_to_display(&mut self, id: &ObjectId, direction: u32) {
        let Some((frame, own, from)) = self.windows.window(id).and_then(|window| {
            let frame = self.windows.frame(window, &self.surfaces)?;
            let output = self.output(self.window_output(window)?)?;
            Some((frame, output.rect(), output.usable))
        }) else {
            return;
        };
        let Some((key, to)) = self
            .outputs
            .iter()
            .find(|output| super::direction_to(own, output.rect()) == direction)
            .map(|output| (output.key(), output.usable))
        else {
            return;
        };
        let window = self.windows.window_mut(id).expect("checked above");
        window.carry(frame, from, to);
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
