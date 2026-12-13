use std::os::fd::OwnedFd;

use rustix::fs::{MemfdFlags, SealFlags};
use xkbcommon::xkb;

use crate::Error;
use crate::backend::Event;
use crate::settings::Layout;

const EVDEV_OFFSET: u32 = 8;
const FIRST_VT_KEYSYM: u32 = xkb::keysyms::KEY_XF86Switch_VT_1;
const LAST_VT_KEYSYM: u32 = xkb::keysyms::KEY_XF86Switch_VT_12;

pub(crate) struct Keyboard {
    context: xkb::Context,
    state: xkb::State,
    keymap: String,
    modifiers: [u32; 4],
    swallowed: Vec<u32>,
}

impl Keyboard {
    pub(crate) fn new(layout: &Layout) -> Result<Self, Error> {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let keymap = compile(&context, layout)?;
        Ok(Self {
            state: xkb::State::new(&keymap),
            keymap: keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1),
            context,
            modifiers: [0; 4],
            swallowed: Vec::new(),
        })
    }

    pub(crate) fn set_layout(
        &mut self,
        layout: &Layout,
        events: &mut Vec<Event>,
    ) -> Result<(), Error> {
        let keymap = compile(&self.context, layout)?;
        self.state = xkb::State::new(&keymap);
        self.keymap = keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1);
        self.modifiers = [0; 4];
        events.push(self.keymap_event()?);
        events.push(Event::Modifiers {
            depressed: 0,
            latched: 0,
            locked: 0,
            group: 0,
        });
        Ok(())
    }

    pub(crate) fn keymap_event(&self) -> Result<Event, Error> {
        let fd = sealed_memfd(&self.keymap)?;
        Ok(Event::Keymap {
            format: xkb::KEYMAP_FORMAT_TEXT_V1,
            fd,
            size: self.keymap.len() as u32 + 1,
        })
    }

    pub(crate) fn key(
        &mut self,
        time: u32,
        key: u32,
        pressed: bool,
        events: &mut Vec<Event>,
    ) -> Option<i32> {
        let code = xkb::Keycode::new(key + EVDEV_OFFSET);
        let switch_to = pressed
            .then(|| self.state.key_get_one_sym(code).raw())
            .filter(|sym| (FIRST_VT_KEYSYM..=LAST_VT_KEYSYM).contains(sym))
            .map(|sym| (sym - FIRST_VT_KEYSYM + 1) as i32);
        self.state.update_key(
            code,
            if pressed {
                xkb::KeyDirection::Down
            } else {
                xkb::KeyDirection::Up
            },
        );
        if switch_to.is_some() {
            self.swallowed.push(key);
            return switch_to;
        }
        if !pressed && let Some(index) = self.swallowed.iter().position(|&held| held == key) {
            self.swallowed.swap_remove(index);
            return None;
        }
        events.push(Event::Key { time, key, pressed });
        let modifiers = [
            self.state.serialize_mods(xkb::STATE_MODS_DEPRESSED),
            self.state.serialize_mods(xkb::STATE_MODS_LATCHED),
            self.state.serialize_mods(xkb::STATE_MODS_LOCKED),
            self.state.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE),
        ];
        if modifiers != self.modifiers {
            self.modifiers = modifiers;
            let [depressed, latched, locked, group] = modifiers;
            events.push(Event::Modifiers {
                depressed,
                latched,
                locked,
                group,
            });
        }
        None
    }
}

fn compile(context: &xkb::Context, layout: &Layout) -> Result<xkb::Keymap, Error> {
    xkb::Keymap::new_from_names(
        context,
        "",
        "",
        &layout.layout,
        &layout.variant,
        (!layout.options.is_empty()).then(|| layout.options.clone()),
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )
    .ok_or_else(|| format!("the keyboard layout {layout:?} could not be compiled").into())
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
