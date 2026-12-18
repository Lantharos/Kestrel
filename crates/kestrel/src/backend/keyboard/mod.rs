use std::os::fd::OwnedFd;

use rustix::fs::{MemfdFlags, SealFlags};
use xkbcommon::xkb;

mod access;

use crate::Error;
use crate::backend::{Event, KeysFeature};
use crate::settings::KeyboardAccess;
use access::{Filter, StickyPress, is_modifier, monotonic_ms};

pub(crate) use access::KeyAccess;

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
    consumed: Vec<u32>,
    pub(crate) access: KeyAccess,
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
            consumed: Vec::new(),
            access: KeyAccess::new()?,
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
        self.access.sticky.clear();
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

    pub(crate) fn key_for(&self, keysym: u32) -> Option<u32> {
        let wanted = xkb::Keysym::new(keysym);
        let (min, max) = (
            self.keymap.min_keycode().raw(),
            self.keymap.max_keycode().raw(),
        );
        (min..=max).map(xkb::Keycode::new).find_map(|code| {
            (0..self.keymap.num_levels_for_key(code, self.group))
                .any(|level| {
                    self.keymap
                        .key_get_syms_by_level(code, self.group, level)
                        .contains(&wanted)
                })
                .then(|| code.raw() - EVDEV_OFFSET)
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

    pub(crate) fn consume_modifiers(&mut self, keys: Vec<u32>, events: &mut Vec<Event>) {
        for key in keys {
            self.state
                .update_key(xkb::Keycode::new(key + EVDEV_OFFSET), xkb::KeyDirection::Up);
            self.consumed.push(key);
        }
        self.announce_modifiers(events);
    }

    pub(crate) fn release_all(&mut self, events: &mut Vec<Event>) {
        let locked = self.state.serialize_mods(xkb::STATE_MODS_LOCKED) & !self.access.sticky.locked;
        self.state = xkb::State::new(&self.keymap);
        self.state.update_mask(0, 0, locked, 0, 0, self.group);
        self.swallowed.clear();
        self.consumed.clear();
        self.access.sticky.clear();
        self.announce_modifiers(events);
    }

    pub(crate) fn key(
        &mut self,
        time: u32,
        key: u32,
        pressed: bool,
        events: &mut Vec<Event>,
    ) -> Option<KeyAction> {
        let sym = self.symbol(key);
        let sticky = self.access.flags().sticky;
        let filter = if pressed {
            let numlock = self
                .state
                .mod_name_is_active(xkb::MOD_NAME_NUM, xkb::STATE_MODS_LOCKED);
            self.access.press(time, key, sym, numlock, events)
        } else {
            self.access.release(key, sym, events)
        };
        self.sticky_followed(sticky, events);
        if !pressed && let Some(index) = self.consumed.iter().position(|&held| held == key) {
            self.consumed.swap_remove(index);
            events.push(Event::ConsumedRelease { time, key });
            return None;
        }
        match filter {
            Filter::Swallow => None,
            Filter::Pass => self.deliver(time, key, pressed, sym, events),
        }
    }

    pub(crate) fn follow_access(&mut self, settings: KeyboardAccess, events: &mut Vec<Event>) {
        let sticky = self.access.flags().sticky;
        self.access.follow(settings, events);
        self.sticky_followed(sticky, events);
    }

    pub(crate) fn access_due(&mut self, events: &mut Vec<Event>) {
        let sticky = self.access.flags().sticky;
        let accepted = self.access.due(events);
        self.sticky_followed(sticky, events);
        for key in accepted {
            let sym = self.symbol(key);
            self.deliver(monotonic_ms(), key, true, sym, events);
        }
    }

    fn symbol(&self, key: u32) -> u32 {
        self.state
            .key_get_one_sym(xkb::Keycode::new(key + EVDEV_OFFSET))
            .raw()
    }

    fn sticky_followed(&mut self, before: bool, events: &mut Vec<Event>) {
        if self.access.flags().sticky != before {
            self.access.sticky.clear();
            self.set_sticky(0, 0, events);
        }
    }

    fn deliver(
        &mut self,
        time: u32,
        key: u32,
        pressed: bool,
        sym: u32,
        events: &mut Vec<Event>,
    ) -> Option<KeyAction> {
        let code = xkb::Keycode::new(key + EVDEV_OFFSET);
        let action = pressed.then(|| action_of(sym)).flatten();
        let locks_before = self.locks();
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
        if self.access.flags().sticky {
            self.stick(pressed, is_modifier(sym), events);
        }
        if pressed && self.access.flags().toggle_beep && self.locks() != locks_before {
            events.push(Event::Bell);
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

    fn stick(&mut self, pressed: bool, modifier: bool, events: &mut Vec<Event>) {
        if pressed {
            let depressed = self.state.serialize_mods(xkb::STATE_MODS_DEPRESSED);
            let pressed = self.access.sticky.press(
                modifier,
                depressed,
                self.mask(xkb::MOD_NAME_CAPS),
                self.access.flags().sticky_two_key_off,
            );
            if let StickyPress::TurnOff = pressed {
                self.access.toggle(KeysFeature::Sticky, events);
                self.sticky_followed(true, events);
            }
            return;
        }
        if let Some((latched, locked)) = self.access.sticky.release(modifier) {
            if modifier && self.access.flags().sticky_beep {
                events.push(Event::Bell);
            }
            self.set_sticky(latched, locked, events);
        }
    }

    fn set_sticky(&mut self, latched: u32, locked: u32, events: &mut Vec<Event>) {
        let sticky = &mut self.access.sticky;
        let latched_now =
            self.state.serialize_mods(xkb::STATE_MODS_LATCHED) & !sticky.latched | latched;
        let locked_now =
            self.state.serialize_mods(xkb::STATE_MODS_LOCKED) & !sticky.locked | locked;
        sticky.latched = latched;
        sticky.locked = locked;
        self.state.update_mask(
            self.state.serialize_mods(xkb::STATE_MODS_DEPRESSED),
            latched_now,
            locked_now,
            0,
            0,
            self.group,
        );
        self.announce_modifiers(events);
    }

    fn mask(&self, name: &str) -> u32 {
        let index = self.keymap.mod_get_index(name);
        if index == xkb::MOD_INVALID {
            0
        } else {
            1 << index
        }
    }

    fn locks(&self) -> u32 {
        self.state.serialize_mods(xkb::STATE_MODS_LOCKED)
            & (self.mask(xkb::MOD_NAME_CAPS) | self.mask(xkb::MOD_NAME_NUM))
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

pub(crate) fn sealed_memfd(text: &str) -> Result<OwnedFd, Error> {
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
