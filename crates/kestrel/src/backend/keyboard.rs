use std::os::fd::OwnedFd;

use rustix::fs::{MemfdFlags, SealFlags};
use xkbcommon::xkb;

use crate::Error;
use crate::backend::Event;

const EVDEV_OFFSET: u32 = 8;
const FIRST_VT_KEYSYM: u32 = xkb::keysyms::KEY_XF86Switch_VT_1;
const LAST_VT_KEYSYM: u32 = xkb::keysyms::KEY_XF86Switch_VT_12;

pub(crate) enum KeyAction {
    SwitchSession(i32),
    Terminate,
}

fn action_of(sym: u32) -> Option<KeyAction> {
    match sym {
        FIRST_VT_KEYSYM..=LAST_VT_KEYSYM => {
            Some(KeyAction::SwitchSession((sym - FIRST_VT_KEYSYM + 1) as i32))
        }
        xkb::keysyms::KEY_Terminate_Server => Some(KeyAction::Terminate),
        _ => None,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Xkb {
    pub(crate) layouts: Vec<String>,
    pub(crate) options: String,
    pub(crate) model: String,
}

impl Xkb {
    pub(crate) fn compile(&self, context: &xkb::Context) -> Result<xkb::Keymap, Error> {
        let (layouts, variants): (Vec<&str>, Vec<&str>) = self
            .layouts
            .iter()
            .map(|source| source.split_once('+').unwrap_or((source, "")))
            .unzip();
        xkb::Keymap::new_from_names(
            context,
            "",
            &self.model,
            &layouts.join(","),
            &variants.join(","),
            (!self.options.is_empty()).then(|| self.options.clone()),
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .ok_or_else(|| format!("the keyboard layouts {self:?} could not be compiled").into())
    }
}

pub(crate) struct Keyboard {
    context: xkb::Context,
    keymap: xkb::Keymap,
    state: xkb::State,
    text: String,
    group: u32,
    modifiers: [u32; 4],
    swallowed: Vec<u32>,
}

impl Keyboard {
    pub(crate) fn new(xkb: &Xkb, group: u32) -> Result<Self, Error> {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let keymap = xkb.compile(&context)?;
        let mut keyboard = Self {
            state: xkb::State::new(&keymap),
            text: keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1),
            keymap,
            context,
            group: 0,
            modifiers: [0; 4],
            swallowed: Vec::new(),
        };
        keyboard.lock_group(group, &mut Vec::new());
        Ok(keyboard)
    }

    pub(crate) fn set_keymap(
        &mut self,
        xkb: &Xkb,
        group: u32,
        events: &mut Vec<Event>,
    ) -> Result<(), Error> {
        let locked = self.state.serialize_mods(xkb::STATE_MODS_LOCKED);
        self.keymap = xkb.compile(&self.context)?;
        self.state = xkb::State::new(&self.keymap);
        self.state.update_mask(0, 0, locked, 0, 0, group);
        self.text = self.keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1);
        events.push(self.keymap_event()?);
        self.modifiers = [u32::MAX; 4];
        self.lock_group(group, events);
        Ok(())
    }

    pub(crate) fn lock_num(&mut self, on: bool, events: &mut Vec<Event>) {
        let index = self.keymap.mod_get_index(xkb::MOD_NAME_NUM);
        if index == xkb::MOD_INVALID {
            return;
        }
        let num = 1 << index;
        let locked = self.state.serialize_mods(xkb::STATE_MODS_LOCKED);
        self.state.update_mask(
            self.state.serialize_mods(xkb::STATE_MODS_DEPRESSED),
            self.state.serialize_mods(xkb::STATE_MODS_LATCHED),
            if on { locked | num } else { locked & !num },
            0,
            0,
            self.group,
        );
        self.announce_modifiers(events);
    }

    pub(crate) fn lock_group(&mut self, group: u32, events: &mut Vec<Event>) {
        self.group = group;
        self.state.update_mask(
            self.state.serialize_mods(xkb::STATE_MODS_DEPRESSED),
            self.state.serialize_mods(xkb::STATE_MODS_LATCHED),
            self.state.serialize_mods(xkb::STATE_MODS_LOCKED),
            0,
            0,
            group,
        );
        self.announce_modifiers(events);
    }

    pub(crate) fn keymap_event(&self) -> Result<Event, Error> {
        let fd = sealed_memfd(&self.text)?;
        Ok(Event::Keymap {
            format: xkb::KEYMAP_FORMAT_TEXT_V1,
            fd,
            size: self.text.len() as u32 + 1,
        })
    }

    pub(crate) fn hold(&mut self, keys: &[u32], events: &mut Vec<Event>) {
        for &key in keys {
            self.state.update_key(
                xkb::Keycode::new(key + EVDEV_OFFSET),
                xkb::KeyDirection::Down,
            );
        }
        self.announce_modifiers(events);
    }

    pub(crate) fn release_all(&mut self, events: &mut Vec<Event>) {
        let locked = self.state.serialize_mods(xkb::STATE_MODS_LOCKED);
        self.state = xkb::State::new(&self.keymap);
        self.state.update_mask(0, 0, locked, 0, 0, self.group);
        self.swallowed.clear();
        self.announce_modifiers(events);
    }

    pub(crate) fn key(
        &mut self,
        time: u32,
        key: u32,
        pressed: bool,
        events: &mut Vec<Event>,
    ) -> Option<KeyAction> {
        let code = xkb::Keycode::new(key + EVDEV_OFFSET);
        let action = pressed
            .then(|| action_of(self.state.key_get_one_sym(code).raw()))
            .flatten();
        self.state.update_key(
            code,
            if pressed {
                xkb::KeyDirection::Down
            } else {
                xkb::KeyDirection::Up
            },
        );
        if action.is_some() {
            self.swallowed.push(key);
            return action;
        }
        if !pressed && let Some(index) = self.swallowed.iter().position(|&held| held == key) {
            self.swallowed.swap_remove(index);
            return None;
        }
        events.push(Event::Key { time, key, pressed });
        if self.state.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE) != self.group {
            events.push(Event::NextInputSource);
            self.lock_group(self.group, events);
            return None;
        }
        self.announce_modifiers(events);
        None
    }

    fn announce_modifiers(&mut self, events: &mut Vec<Event>) {
        let modifiers = [
            self.state.serialize_mods(xkb::STATE_MODS_DEPRESSED),
            self.state.serialize_mods(xkb::STATE_MODS_LATCHED),
            self.state.serialize_mods(xkb::STATE_MODS_LOCKED),
            self.state.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE),
        ];
        if modifiers == self.modifiers {
            return;
        }
        self.modifiers = modifiers;
        let [depressed, latched, locked, group] = modifiers;
        events.push(Event::Modifiers {
            depressed,
            latched,
            locked,
            group,
        });
    }
}

fn sealed_memfd(text: &str) -> Result<OwnedFd, Error> {
    let fd = rustix::fs::memfd_create(
        "kestrel-keymap",
        MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
    )?;
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    let mut written = 0;
    while written < bytes.len() {
        written += rustix::io::write(&fd, &bytes[written..])?;
    }
    rustix::fs::fcntl_add_seals(
        &fd,
        SealFlags::SHRINK | SealFlags::GROW | SealFlags::WRITE | SealFlags::SEAL,
    )?;
    Ok(fd)
}
