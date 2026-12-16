use wayland_server::backend::ObjectId;

use crate::motion::Kind;
use crate::rect::Rect;
use crate::state::State;
use crate::windows::{KEYBOARD_EXCLUSIVE, LAYER_TOP, Windows};

const ICON_FALLBACK: i32 = 48;

impl Windows {
    pub(crate) fn restack(&mut self) {
        self.stack.sort_by_key(|window| window.always_on_top);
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
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        let restored = std::mem::replace(&mut window.minimized, false);
        if restored {
            let icon = self.icon_of(id);
            self.animate(id, Kind::Restore(icon));
            self.window_state_changed(id);
        }
        self.focus(Some(id.clone()));
        self.check_alive(id);
    }

    pub(crate) fn minimize_window(&mut self, id: &ObjectId) {
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        if window.minimized {
            return;
        }
        window.minimized = true;
        let icon = self.icon_of(id);
        self.animate(id, Kind::Minimize(icon));
        if self.windows.focused.as_ref() == Some(id) {
            self.focus(None);
        }
        self.window_state_changed(id);
    }

    fn icon_of(&self, id: &ObjectId) -> Rect {
        let usable = self
            .windows
            .window(id)
            .map_or_else(Rect::default, |window| self.window_rects(window).1);
        let fallback = Rect::new(
            usable.x0 + usable.width() / 2 - ICON_FALLBACK / 2,
            usable.y1 - ICON_FALLBACK,
            ICON_FALLBACK,
            ICON_FALLBACK,
        );
        self.windows
            .window(id)
            .and_then(|window| window.icon.as_ref())
            .and_then(|(surface, rect)| {
                let origin = self.windows.geometry_origin(surface)?;
                Some(rect.translate(origin.0, origin.1))
            })
            .unwrap_or(fallback)
    }

    pub(crate) fn refocus(&mut self) {
        if self.lock.locked {
            let target = self.lock_focus();
            self.set_keyboard_focus(target);
            return;
        }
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
        let chosen_layer = || {
            windows.focused_layer.clone().filter(|id| {
                windows
                    .layers
                    .iter()
                    .any(|layer| layer.surface == *id && layer.mapped)
            })
        };
        let window = || {
            windows
                .focused
                .clone()
                .filter(|id| windows.window(id).is_some_and(|window| window.visible()))
        };
        let target = popup.or_else(layer).or_else(chosen_layer).or_else(window);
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
