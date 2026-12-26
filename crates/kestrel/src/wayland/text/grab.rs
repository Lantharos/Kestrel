use std::os::fd::AsFd;

use wayland_protocols_misc::zwp_input_method_v2::server::zwp_input_method_keyboard_grab_v2::{
    self, ZwpInputMethodKeyboardGrabV2,
};
use wayland_protocols_misc::zwp_input_method_v2::server::zwp_input_method_v2::ZwpInputMethodV2;
use wayland_server::protocol::wl_keyboard::KeyState;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle};

use crate::state::State;

pub(crate) type Grab = ZwpInputMethodKeyboardGrabV2;

impl Dispatch<ZwpInputMethodKeyboardGrabV2, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &ZwpInputMethodKeyboardGrabV2,
        request: zwp_input_method_keyboard_grab_v2::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let zwp_input_method_keyboard_grab_v2::Request::Release = request {
            state.release_keyboard_grab(resource);
        }
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        resource: &ZwpInputMethodKeyboardGrabV2,
        _: &(),
    ) {
        state.release_keyboard_grab(resource);
    }
}

impl State {
    pub(super) fn start_keyboard_grab(&mut self, method: &ZwpInputMethodV2, grab: Grab) {
        let serial = self.next_serial();
        let Some(method) = self
            .text
            .methods
            .iter_mut()
            .find(|known| &known.resource == method && !known.auxiliary)
        else {
            return;
        };
        if let Some(keymap) = &self.seat.keymap {
            grab.keymap(keymap.known_format(), keymap.fd.as_fd(), keymap.size);
        }
        grab.repeat_info(self.seat.repeat.0, self.seat.repeat.1);
        let [depressed, latched, locked, group] = if method.agent {
            [0; 4]
        } else {
            self.seat.modifiers
        };
        grab.modifiers(serial, depressed, latched, locked, group);
        method.grab = Some(grab);
    }

    fn release_keyboard_grab(&mut self, grab: &Grab) {
        for method in &mut self.text.methods {
            if method.grab.as_ref() == Some(grab) {
                method.grab = None;
            }
        }
    }

    pub(crate) fn keyboard_grab(&self, agent: bool) -> Option<&Grab> {
        self.field_for(agent)?;
        self.text
            .methods
            .iter()
            .filter(|m| m.agent == agent)
            .find_map(|method| method.grab.as_ref())
    }

    pub(crate) fn grab_key(&mut self, time: u32, key: u32, pressed: bool) -> bool {
        let held = self.text.grabbed.len();
        self.text.grabbed.retain(|&grabbed| grabbed != key);
        let wanted = if pressed {
            self.input_sources.uses_engine()
        } else {
            self.text.grabbed.len() < held
        };
        if !wanted {
            return false;
        }
        let serial = self.next_serial();
        let Some(grab) = self.keyboard_grab(false) else {
            return false;
        };
        let state = if pressed {
            KeyState::Pressed
        } else {
            KeyState::Released
        };
        grab.key(serial, time, key, state);
        if pressed {
            self.text.grabbed.push(key);
            self.text.compose.stop();
        }
        true
    }

    pub(crate) fn grab_modifiers(&mut self, modifiers: [u32; 4]) {
        let serial = self.next_serial();
        if let Some(grab) = self.keyboard_grab(false) {
            let [depressed, latched, locked, group] = modifiers;
            grab.modifiers(serial, depressed, latched, locked, group);
        }
    }

    pub(crate) fn grab_keymap(&self) {
        let Some(keymap) = &self.seat.keymap else {
            return;
        };
        for grab in self
            .text
            .methods
            .iter()
            .filter_map(|method| method.grab.as_ref())
        {
            grab.keymap(keymap.known_format(), keymap.fd.as_fd(), keymap.size);
        }
    }
}
