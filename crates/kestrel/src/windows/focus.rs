use wayland_server::backend::ObjectId;

use crate::state::State;
use crate::windows::{KEYBOARD_EXCLUSIVE, LAYER_TOP};

impl State {
    pub(crate) fn focus(&mut self, window: Option<ObjectId>) {
        if let Some(id) = &window
            && let Some(index) = self
                .windows
                .stack
                .iter()
                .position(|window| window.surface == *id)
        {
            let raised = self.windows.stack.remove(index);
            self.windows.stack.push(raised);
            self.damaged = true;
        }
        let previous = std::mem::replace(&mut self.windows.focused, window.clone());
        if previous != window {
            for (id, activated) in [(previous, false), (window, true)] {
                let Some(id) = id else {
                    continue;
                };
                if let Some(window) = self.windows.window_mut(&id)
                    && window.activated != activated
                {
                    window.activated = activated;
                    if window.configured {
                        self.configure_window(&id);
                    }
                    self.window_state_changed(&id);
                }
            }
        }
        self.refocus();
    }

    pub(crate) fn activate_window(&mut self, id: &ObjectId) {
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        let restored = std::mem::replace(&mut window.minimized, false);
        if restored {
            self.window_state_changed(id);
        }
        self.focus(Some(id.clone()));
    }

    pub(crate) fn minimize_window(&mut self, id: &ObjectId) {
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        if window.minimized {
            return;
        }
        window.minimized = true;
        self.damaged = true;
        if self.windows.focused.as_ref() == Some(id) {
            self.focus(None);
        }
        self.window_state_changed(id);
    }

    pub(crate) fn refocus(&mut self) {
        let windows = &self.windows;
        let popup = windows
            .popups
            .iter()
            .rev()
            .find(|popup| popup.grabbed && popup.mapped)
            .map(|popup| popup.surface.clone());
        let layer = || {
            windows
                .layers
                .iter()
                .rev()
                .find(|layer| {
                    layer.mapped
                        && layer.current.layer >= LAYER_TOP
                        && layer.current.keyboard == KEYBOARD_EXCLUSIVE
                })
                .map(|layer| layer.surface.clone())
        };
        let window = || {
            windows
                .focused
                .clone()
                .filter(|id| windows.window(id).is_some_and(|window| window.visible()))
        };
        let target = popup.or_else(layer).or_else(window);
        if target.is_none()
            && let Some(top) = self
                .windows
                .stack
                .iter()
                .rev()
                .find(|window| window.visible())
                .map(|window| window.surface.clone())
        {
            self.focus(Some(top));
            return;
        }
        self.set_keyboard_focus(target);
    }
}
