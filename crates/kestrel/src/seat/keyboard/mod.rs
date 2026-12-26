mod insert;
mod strikes;

use std::os::fd::AsFd;

use wayland_server::Resource;
use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_keyboard::{KeyState, WlKeyboard};

pub(super) use insert::Insertion;
pub(crate) use strikes::Strikes;

use crate::seat::Keymap;
use crate::shortcuts::Symbols;
use crate::state::State;

impl State {
    pub(crate) fn set_keyboard_focus(&mut self, target: Option<ObjectId>) {
        if self.seat.keyboard_focus == target {
            return;
        }
        let serial = self.next_serial();
        self.keyboard_focus_moved(self.seat.keyboard_focus.as_ref(), target.as_ref());
        let old = self.seat.keyboard_focus.clone();
        self.text_focus_moved(old.as_ref(), target.as_ref());
        if let Some(old) = self.seat.keyboard_focus.take()
            && let Some(surface) = self.surfaces.get(&old)
        {
            for keyboard in self.seat.keyboards_for(&old) {
                keyboard.leave(serial, &surface.resource);
            }
        }
        if let Some(new) = &target
            && let Some(surface) = self.surfaces.get(new)
        {
            for keyboard in self.seat.keyboards_for(new) {
                self.enter_keyboard(keyboard, &surface.resource, serial);
            }
        }
        let focused = target.is_some();
        self.seat.keyboard_focus = target;
        self.input_source_focus_moved();
        self.update_constraints();
        self.pads_follow_focus();
        if focused {
            self.announce_selection();
            self.finish_insertion();
        }
    }

    pub(crate) fn enter_keyboard(
        &self,
        keyboard: &WlKeyboard,
        surface: &wayland_server::protocol::wl_surface::WlSurface,
        serial: u32,
    ) {
        let keys = self
            .seat
            .pressed
            .iter()
            .flat_map(|key| key.to_ne_bytes())
            .collect();
        keyboard.enter(serial, surface, keys);
        let [depressed, latched, locked, group] = self.seat.modifiers;
        keyboard.modifiers(serial, depressed, latched, locked, group);
    }

    pub(crate) fn configure_keyboard(&mut self, keyboard: &WlKeyboard) {
        if let Some(keymap) = &self.seat.keymap {
            send_keymap(keyboard, keymap);
        }
        if keyboard.version() >= 4 {
            keyboard.repeat_info(self.seat.repeat.0, self.seat.repeat.1);
        }
    }
    pub(crate) fn introduce_keyboard(&mut self, keyboard: &WlKeyboard) {
        self.configure_keyboard(keyboard);
        if let Some(focus) = self.seat.keyboard_focus.clone()
            && !self.seat.borrowed_by_agent(&focus)
            && focus.same_client_as(&keyboard.id())
        {
            let serial = self.next_serial();
            if let Some(surface) = self.surfaces.get(&focus) {
                self.enter_keyboard(keyboard, &surface.resource, serial);
            }
        }
    }

    pub(crate) fn keymap_changed(&mut self, keymap: Keymap) {
        self.remote.agent.keys = None;
        for keyboard in &self.remote.agent.keyboards {
            send_keymap(keyboard, &keymap);
        }
        for keyboard in &self.seat.keyboards {
            send_keymap(keyboard, &keymap);
        }
        self.shortcuts.symbols = Symbols::read(&keymap);
        self.seat.keymap = Some(keymap);
        self.announce_lock_keys();
        self.text.borrowed_keymap = None;
        self.grab_keymap();
        self.remote_keymap_changed();
    }

    pub(crate) fn key(&mut self, time: u32, key: u32, pressed: bool) {
        self.access_key(key, pressed);
        if pressed && !self.lock.locked {
            self.seat.strikes.key(key);
        }
        if pressed {
            self.corners.cancel();
            self.cancel_click();
            self.activation.pressed();
            if self.press_shortcut(time, key) {
                return;
            }
            self.seat.pressed.push(key);
        } else {
            if self.release_shortcut(time, key) {
                return;
            }
            self.seat.pressed.retain(|held| *held != key);
        }
        self.deliver_key(time, key, pressed);
    }

    pub(crate) fn send_key(&mut self, time: u32, key: u32, pressed: bool) {
        if pressed {
            self.seat.pressed.push(key);
        } else {
            self.seat.pressed.retain(|held| *held != key);
        }
        self.deliver_key(time, key, pressed);
    }

    fn deliver_key(&mut self, time: u32, key: u32, pressed: bool) {
        if self.grab_key(time, key, pressed) || self.compose_key(key, pressed) {
            return;
        }
        if pressed {
            self.return_keymap();
        }
        let Some(focus) = self.seat.keyboard_focus.clone() else {
            return;
        };
        let serial = self.next_serial();
        if pressed && self.agent_clipboard(&focus) {
            self.route_input(None)
        }
        let state = if pressed {
            KeyState::Pressed
        } else {
            KeyState::Released
        };
        if let Ok(client) = self.display.get_client(focus.clone()) {
            self.activation.delivered(serial, client.id());
        }
        for keyboard in self.seat.keyboards_for(&focus) {
            keyboard.key(serial, time, key, state);
        }
    }

    pub(crate) fn modifiers_changed(&mut self, modifiers: [u32; 4]) {
        self.seat.modifiers = modifiers;
        self.remote_modifiers_changed();
        self.held_modifiers_changed();
        self.announce_lock_keys();
        self.grab_modifiers(modifiers);
        let Some(focus) = self.seat.keyboard_focus.clone() else {
            return;
        };
        let serial = self.next_serial();
        let [depressed, latched, locked, group] = modifiers;
        for keyboard in self.seat.keyboards_for(&focus) {
            keyboard.modifiers(serial, depressed, latched, locked, group);
        }
        self.finish_insertion();
    }

    pub(crate) fn repeat_changed(&mut self, rate: i32, delay: i32) {
        if self.seat.repeat == (rate, delay) {
            return;
        }
        self.seat.repeat = (rate, delay);
        self.shortcuts.repeat.update(self.seat.repeat);
        for keyboard in self
            .seat
            .keyboards
            .iter()
            .filter(|keyboard| keyboard.version() >= 4)
        {
            keyboard.repeat_info(rate, delay);
        }
        for grab in self
            .text
            .methods
            .iter()
            .filter_map(|method| method.grab.as_ref())
        {
            grab.repeat_info(rate, delay);
        }
    }

    pub(crate) fn keyboard_left(&mut self) {
        self.reset_consumed();
        self.seat.pressed.clear();
        let [_, _, locked, group] = self.seat.modifiers;
        self.modifiers_changed([0, 0, locked, group]);
    }
}

pub(crate) fn send_keymap(keyboard: &WlKeyboard, keymap: &Keymap) {
    keyboard.keymap(keymap.known_format(), keymap.fd.as_fd(), keymap.size);
}
