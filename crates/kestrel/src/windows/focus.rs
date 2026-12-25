use wayland_server::backend::ObjectId;

use crate::motion::Kind;
use crate::state::State;
use crate::windows::{KEYBOARD_EXCLUSIVE, KEYBOARD_ON_DEMAND, LAYER_TOP, Windows};

impl Windows {
    pub(crate) fn exclusive_focus(&self) -> Option<&ObjectId> {
        let popup = self
            .popups
            .iter()
            .rev()
            .find(|popup| popup.grabbed && popup.mapped)
            .map(|popup| &popup.surface);
        popup.or_else(|| self.exclusive_layer())
    }

    pub(crate) fn exclusive_layer(&self) -> Option<&ObjectId> {
        self.layers
            .iter()
            .rev()
            .find(|layer| {
                layer.mapped
                    && layer.current.layer >= LAYER_TOP
                    && layer.current.keyboard == KEYBOARD_EXCLUSIVE
            })
            .map(|layer| &layer.surface)
    }

    pub(crate) fn restack(&mut self) {
        self.stack.sort_by_key(|window| {
            (
                window.always_on_top,
                window.floating.is_none() || window.maximized || window.fullscreen,
            )
        });
    }
}

impl State {
    pub(crate) fn set_always_on_top(&mut self, id: &ObjectId, on: bool) {
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        let on = on && !window.maximized && !window.fullscreen;
        if window.always_on_top == on {
            return;
        }
        window.always_on_top = on;
        self.windows.restack();
        self.window_state_changed(id);
        self.damaged = true;
    }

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
            self.windows.restack();
            self.damaged = true;
        }
        if let Some(id) = &window {
            self.set_urgent(id, false);
        }
        self.windows.focused_layer = None;
        let previous = std::mem::replace(&mut self.windows.focused, window.clone());
        if previous != window {
            let left = previous
                .as_ref()
                .and_then(|id| self.windows.window(id))
                .and_then(|window| window.pid);
            self.focus_left(left);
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

    pub(crate) fn open_behind_focus(&mut self, id: &ObjectId) {
        let Some(index) = self
            .windows
            .stack
            .iter()
            .position(|window| window.surface == *id)
        else {
            return;
        };
        let window = self.windows.stack.remove(index);
        let below = self
            .windows
            .focused
            .as_ref()
            .and_then(|focused| {
                self.windows
                    .stack
                    .iter()
                    .position(|window| window.surface == *focused)
            })
            .unwrap_or(self.windows.stack.len());
        self.windows.stack.insert(below, window);
        self.windows.restack();
        self.set_urgent(id, true);
    }

    pub(crate) fn activate_window(&mut self, id: &ObjectId) {
        self.come_to_workspace(id);
        self.raise_snap_group(id);
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        window.parked = false;
        let restored = std::mem::replace(&mut window.minimized, false);
        if restored {
            self.animate(id, Kind::Restore);
            self.window_state_changed(id);
        }
        self.focus(Some(id.clone()));
        self.check_alive(id);
    }

    pub(crate) fn minimize_window(&mut self, id: &ObjectId) {
        if crate::confinement::kiosk() {
            return;
        }
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        if window.minimized {
            return;
        }
        window.minimized = true;
        self.animate(id, Kind::Minimize);
        if self.windows.focused.as_ref() == Some(id) {
            self.focus(None);
        }
        self.window_state_changed(id);
    }

    pub(crate) fn refocus(&mut self) {
        if self.lock.locked {
            let target = self.lock_focus();
            self.set_keyboard_focus(target);
            return;
        }
        let windows = &self.windows;
        let chosen_layer = || {
            windows.focused_layer.clone().filter(|id| {
                windows.layers.iter().any(|layer| {
                    layer.surface == *id
                        && layer.mapped
                        && matches!(
                            layer.current.keyboard,
                            KEYBOARD_ON_DEMAND | KEYBOARD_EXCLUSIVE
                        )
                })
            })
        };
        let window = || {
            windows
                .focused
                .clone()
                .filter(|id| windows.window(id).is_some_and(|window| window.visible()))
        };
        let target = windows
            .exclusive_focus()
            .cloned()
            .or_else(chosen_layer)
            .or_else(window);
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
        let target = target.map(|target| self.sheet_focus(&target));
        self.set_keyboard_focus(target);
    }
}
