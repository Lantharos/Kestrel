use std::os::fd::AsFd;

use xkbcommon::xkb::{self, Keysym};

use crate::seat::Keymap;
use crate::shortcuts::accelerator::{ALT, CONTROL, SHIFT, SUPER, lower, modifier_of_key};

const EVDEV_OFFSET: u32 = 8;
const KEY_A: u32 = 30;

pub(crate) struct Symbols {
    keymap: xkb::Keymap,
    masks: [(u32, u8); 4],
    latin: u32,
    locks: [u32; 2],
}

pub(crate) fn latin_layout(keymap: &xkb::Keymap) -> Option<u32> {
    let code = xkb::Keycode::new(KEY_A + EVDEV_OFFSET);
    (0..keymap.num_layouts()).find(|&layout| {
        keymap
            .key_get_syms_by_level(code, layout, 0)
            .first()
            .is_some_and(|sym| sym.raw() == xkb::keysyms::KEY_a)
    })
}

impl Symbols {
    pub(crate) fn independent_keys(&self) -> xkb::State {
        xkb::State::new(&self.keymap)
    }
    pub(crate) fn read(keymap: &Keymap) -> Option<Self> {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let fd = keymap.fd.as_fd().try_clone_to_owned().ok()?;
        let parsed = unsafe {
            xkb::Keymap::new_from_fd(
                &context,
                fd,
                keymap.size as usize,
                keymap.format,
                xkb::KEYMAP_COMPILE_NO_FLAGS,
            )
        }
        .ok()
        .flatten()?;
        let mask = |name: &str| {
            let index = parsed.mod_get_index(name);
            if index == xkb::MOD_INVALID {
                0
            } else {
                1 << index
            }
        };
        let masks = [
            (mask(xkb::MOD_NAME_SHIFT), SHIFT),
            (mask(xkb::MOD_NAME_CTRL), CONTROL),
            (mask(xkb::MOD_NAME_ALT), ALT),
            (mask(xkb::MOD_NAME_LOGO), SUPER),
        ];
        let locks = [mask(xkb::MOD_NAME_CAPS), mask(xkb::MOD_NAME_NUM)];
        Some(Self {
            latin: latin_layout(&parsed).unwrap_or(0),
            keymap: parsed,
            masks,
            locks,
        })
    }

    pub(crate) fn locks(&self, [_, _, locked, _]: [u32; 4]) -> (bool, bool) {
        let [caps, num] = self.locks.map(|mask| locked & mask != 0);
        (caps, num)
    }

    pub(crate) fn modifiers(&self, [depressed, latched, _, _]: [u32; 4]) -> u8 {
        let active = depressed | latched;
        self.masks
            .iter()
            .filter(|(mask, _)| active & mask != 0)
            .fold(0, |modifiers, (_, modifier)| modifiers | modifier)
    }

    pub(crate) fn symbols(&self, key: u32, group: u32) -> [Keysym; 2] {
        let code = xkb::Keycode::new(key + EVDEV_OFFSET);
        let at = |layout| {
            self.keymap
                .key_get_syms_by_level(code, layout, 0)
                .first()
                .map_or(Keysym::new(0), |sym| lower(*sym))
        };
        [at(group), at(self.latin)]
    }

    pub(crate) fn typed(&self, key: u32, modifiers: [u32; 4]) -> Keysym {
        let mut state = xkb::State::new(&self.keymap);
        let [depressed, latched, locked, group] = modifiers;
        state.update_mask(depressed, latched, locked, 0, 0, group);
        state.key_get_one_sym(xkb::Keycode::new(key + EVDEV_OFFSET))
    }

    pub(crate) fn modifier_of(&self, key: u32, group: u32) -> Option<u8> {
        self.symbols(key, group)
            .into_iter()
            .find_map(modifier_of_key)
    }
}
