use wayland_protocols_misc::zwp_virtual_keyboard_v1::server::{
    zwp_virtual_keyboard_manager_v1::{self, ZwpVirtualKeyboardManagerV1},
    zwp_virtual_keyboard_v1::{self, Error, ZwpVirtualKeyboardV1},
};
use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_keyboard::KeyState;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::seat::{Keymap, send_keymap};
use crate::state::State;
use crate::wayland::unconfined;

pub(crate) struct VirtualKeyboard {
    id: ObjectId,
    keymap: Keymap,
}

impl GlobalDispatch<ZwpVirtualKeyboardManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZwpVirtualKeyboardManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }
}

impl Dispatch<ZwpVirtualKeyboardManagerV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpVirtualKeyboardManagerV1,
        request: zwp_virtual_keyboard_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_virtual_keyboard_manager_v1::Request::CreateVirtualKeyboard { id, seat } =
            request
        {
            data_init.init(
                id,
                seat.data::<crate::wayland::seat::tandem::Agent>().is_some(),
            );
        }
    }
}

impl Dispatch<ZwpVirtualKeyboardV1, bool> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &ZwpVirtualKeyboardV1,
        request: zwp_virtual_keyboard_v1::Request,
        agent: &bool,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let id = resource.id();
        if *agent {
            state.agent_virtual_key(request, id);
            return;
        }
        match request {
            zwp_virtual_keyboard_v1::Request::Keymap { format, fd, size } => {
                state.forget_virtual_keyboard(&id);
                state.text.virtual_keyboards.push(VirtualKeyboard {
                    id,
                    keymap: Keymap { format, fd, size },
                });
            }
            zwp_virtual_keyboard_v1::Request::Key {
                time,
                key,
                state: pressed,
            } => {
                if !state.lend_keymap(&id) {
                    resource.post_error(Error::NoKeymap, "a keymap must come before keys");
                    return;
                }
                let pressed = pressed == u32::from(KeyState::Pressed);
                state.virtual_key(time, key, pressed);
            }
            zwp_virtual_keyboard_v1::Request::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
            } => {
                if !state.lend_keymap(&id) {
                    resource.post_error(Error::NoKeymap, "a keymap must come before modifiers");
                    return;
                }
                state.virtual_modifiers([mods_depressed, mods_latched, mods_locked, group]);
            }
            zwp_virtual_keyboard_v1::Request::Destroy => state.forget_virtual_keyboard(&id),
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        resource: &ZwpVirtualKeyboardV1,
        _: &bool,
    ) {
        state.forget_virtual_keyboard(&resource.id());
    }
}

impl State {
    fn agent_virtual_key(&mut self, request: zwp_virtual_keyboard_v1::Request, id: ObjectId) {
        match request {
            zwp_virtual_keyboard_v1::Request::Keymap { format, fd, size } => {
                self.forget_virtual_keyboard(&id);
                self.text.virtual_keyboards.push(VirtualKeyboard {
                    id,
                    keymap: Keymap { format, fd, size },
                });
            }
            zwp_virtual_keyboard_v1::Request::Destroy => self.forget_virtual_keyboard(&id),
            _ => {
                let serial = self.next_serial();
                let Some(focus) = self.remote.agent.keyboard.as_ref() else {
                    return;
                };
                if self.lock.locked || self.field_for(true).is_none() {
                    return;
                }
                let Some(map) = self.text.virtual_keyboards.iter().find(|k| k.id == id) else {
                    return;
                };
                let keyboards = if self.seat.borrowed.is_some() {
                    &self.seat.keyboards
                } else {
                    &self.remote.agent.keyboards
                };
                for keyboard in keyboards.iter().filter(|k| k.id().same_client_as(focus)) {
                    if self.text.agent_keymap.as_ref() != Some(&id) {
                        send_keymap(keyboard, &map.keymap);
                    }
                    match request {
                        zwp_virtual_keyboard_v1::Request::Key { time, key, state } => keyboard.key(
                            serial,
                            time,
                            key,
                            if state == 1 {
                                KeyState::Pressed
                            } else {
                                KeyState::Released
                            },
                        ),
                        zwp_virtual_keyboard_v1::Request::Modifiers {
                            mods_depressed,
                            mods_latched,
                            mods_locked,
                            group,
                        } => keyboard.modifiers(
                            serial,
                            mods_depressed,
                            mods_latched,
                            mods_locked,
                            group,
                        ),
                        _ => {}
                    }
                }
                self.text.agent_keymap = Some(id);
            }
        }
    }

    pub(crate) fn restore_agent_keymap(&mut self) {
        if self.text.agent_keymap.take().is_none() {
            return;
        }
        if let Some(focus) = &self.remote.agent.keyboard
            && let Some(original) = &self.seat.keymap
        {
            let keyboards = if self.seat.borrowed.is_some() {
                &self.seat.keyboards
            } else {
                &self.remote.agent.keyboards
            };
            for keyboard in keyboards.iter().filter(|k| k.id().same_client_as(focus)) {
                send_keymap(keyboard, original);
            }
        }
    }

    fn forget_virtual_keyboard(&mut self, id: &ObjectId) {
        self.text
            .virtual_keyboards
            .retain(|keyboard| &keyboard.id != id);
        if self.text.agent_keymap.as_ref() == Some(id) {
            self.restore_agent_keymap();
        }
        if self.text.borrowed_keymap.as_ref() == Some(id) {
            self.return_keymap();
        }
    }

    fn lend_keymap(&mut self, id: &ObjectId) -> bool {
        let Some(keyboard) = self
            .text
            .virtual_keyboards
            .iter()
            .find(|keyboard| &keyboard.id == id)
        else {
            return false;
        };
        if self.text.borrowed_keymap.as_ref() != Some(id) {
            for client_keyboard in &self.seat.keyboards {
                send_keymap(client_keyboard, &keyboard.keymap);
            }
            self.text.borrowed_keymap = Some(id.clone());
        }
        true
    }

    pub(crate) fn return_keymap(&mut self) {
        if self.text.borrowed_keymap.take().is_none() {
            return;
        }
        if let Some(keymap) = &self.seat.keymap {
            for keyboard in &self.seat.keyboards {
                send_keymap(keyboard, keymap);
            }
        }
        let serial = self.next_serial();
        let Some(focus) = &self.seat.keyboard_focus else {
            return;
        };
        let [depressed, latched, locked, group] = self.seat.modifiers;
        for keyboard in self.seat.keyboards_for(focus) {
            keyboard.modifiers(serial, depressed, latched, locked, group);
        }
    }

    fn virtual_key(&mut self, time: u32, key: u32, pressed: bool) {
        let Some(focus) = self.seat.keyboard_focus.clone() else {
            return;
        };
        let serial = self.next_serial();
        let state = if pressed {
            KeyState::Pressed
        } else {
            KeyState::Released
        };
        for keyboard in self.seat.keyboards_for(&focus) {
            keyboard.key(serial, time, key, state);
        }
    }

    fn virtual_modifiers(&mut self, [depressed, latched, locked, group]: [u32; 4]) {
        let Some(focus) = self.seat.keyboard_focus.clone() else {
            return;
        };
        let serial = self.next_serial();
        for keyboard in self.seat.keyboards_for(&focus) {
            keyboard.modifiers(serial, depressed, latched, locked, group);
        }
    }
}
