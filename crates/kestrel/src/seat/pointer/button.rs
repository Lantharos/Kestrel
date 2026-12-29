use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_pointer::ButtonState;

use crate::state::State;
use crate::windows::{KEYBOARD_EXCLUSIVE, KEYBOARD_ON_DEMAND};

impl State {
    pub(crate) fn pointer_button(&mut self, time: u32, button: u32, pressed: bool) {
        if button == 0x111 && self.point_for_tandem(pressed) {
            return;
        }
        if pressed {
            if self.seat.buttons == 0 {
                self.abandon_x11_drag();
            }
            self.corners.cancel();
            self.activation.pressed();
            self.access_button();
            if !self.lock.locked {
                self.seat.strikes.click();
            }
        }
        if self.pointer_dragging() && !self.dragging_from_x11() {
            if pressed {
                self.seat.buttons += 1;
                if self.windows.keyboard_grab.is_some() {
                    self.end_grab();
                    self.seat.swallowed.push(button);
                    return;
                }
            } else {
                self.seat.buttons = self.seat.buttons.saturating_sub(1);
                if self.seat.buttons == 0 {
                    self.drop_drag();
                }
            }
            return;
        }
        if self.board_button(time, button, pressed, self.seat.position) {
            return;
        }
        if button == 272
            && self.visual_pointer(
                0,
                time,
                self.seat.position,
                if pressed { "down" } else { "up" },
            )
        {
            return;
        }
        if pressed {
            self.cancel_held_shortcuts();
            self.seat.buttons += 1;
            if self.windows.keyboard_grab.is_some() {
                self.end_grab();
                self.seat.swallowed.push(button);
                return;
            }
            if let Some(edge) = self.seat.edge.clone() {
                self.focus(Some(edge.window.clone()));
                self.start_resize(&edge.window, edge.edges);
                return;
            }
            if self.protected_menu().is_some_and(|target| {
                self.seat
                    .pointer_focus
                    .as_ref()
                    .is_some_and(|focus| self.windows.root_of(&self.root_surface(focus)) == *target)
            }) {
                self.seat.swallowed.push(button);
                return;
            }
            if button == 0x110
                && let Some(focus) = &self.seat.pointer_focus
                && let Some(popup) = self.popup_over_layer(focus)
            {
                self.send_pointer_button(time, button, true);
                self.popup_parent_pressed(&popup);
                return;
            }
            let focus = self.seat.pointer_focus.clone();
            let borrowed = focus
                .as_ref()
                .is_some_and(|focus| self.seat.borrowed_by_agent(focus));
            if self.activate_under(focus) || borrowed {
                self.seat.swallowed.push(button);
                return;
            }
        } else {
            self.seat.buttons = self.seat.buttons.saturating_sub(1);
            if let Some(index) = self.seat.swallowed.iter().position(|&held| held == button) {
                self.seat.swallowed.swap_remove(index);
                if self.seat.buttons == 0 {
                    self.refocus_pointer();
                }
                return;
            }
            if self.end_grab() {
                self.refocus_pointer();
                return;
            }
        }
        self.send_pointer_button(time, button, pressed);
        if !pressed && self.seat.buttons == 0 {
            self.follow_x11_drag();
            self.refocus_pointer();
        }
    }

    fn send_pointer_button(&mut self, time: u32, button: u32, pressed: bool) {
        if let Some(focus) = self.seat.pointer_focus.clone() {
            let serial = self.next_serial();
            if pressed && self.agent_clipboard(&focus) {
                self.route_input(None)
            }
            let state = if pressed {
                ButtonState::Pressed
            } else {
                ButtonState::Released
            };
            if let Ok(client) = self.display.get_client(focus.clone()) {
                self.activation.delivered(serial, client.id());
            }
            for pointer in self.seat.pointers_for(&focus) {
                pointer.button(serial, time, button, state);
            }
        }
    }

    pub(crate) fn activate_under(&mut self, focus: Option<ObjectId>) -> bool {
        let Some(focus) = focus else {
            return self.dismiss_grabbed_popups();
        };
        let surface = self.root_surface(&focus);
        let root = self.windows.root_of(&surface);
        if self.lock.surface(&root).is_some() {
            self.set_keyboard_focus(Some(root));
            return false;
        }
        let grabbing_client = self
            .windows
            .popups
            .iter()
            .find(|popup| popup.holds_input())
            .map(|popup| popup.surface.clone());
        let dismissed = grabbing_client.is_some_and(|popup| {
            !popup.same_client_as(&focus) || self.windows.popup(&surface).is_none()
        }) && self.dismiss_grabbed_popups();
        if self.windows.window(&root).is_some() {
            let blocked = surface == root && self.windows.blocking_dialog(&root).is_some();
            if self.windows.focused.as_ref() != Some(&root)
                || self.windows.stack.last().map(|window| &window.surface) != Some(&root)
            {
                self.focus(Some(root.clone()));
            }
            if self.windows.focused_layer.take().is_some() {
                self.refocus();
            }
            self.check_alive(&root);
            return dismissed || blocked;
        }
        if let Some(layer) = self.windows.layer_mut(&root)
            && matches!(
                layer.current.keyboard,
                KEYBOARD_ON_DEMAND | KEYBOARD_EXCLUSIVE
            )
        {
            self.windows.focused_layer = Some(root.clone());
            self.set_keyboard_focus(Some(root));
        }
        dismissed
    }
}
