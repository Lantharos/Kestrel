use crate::Error;
use crate::seat::{Keymap, send_keymap};
use crate::state::State;
use std::fmt::{self, Write};
use std::ops::RangeInclusive;
use std::time::{Duration, Instant};
use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_keyboard::{KeyState, KeymapFormat};

const PATIENCE: Duration = Duration::from_secs(1);
const EVDEV_OFFSET: u32 = 8;
const SHIFT: u32 = 1;
const ALTGR: u32 = 128;
const LEVELS: [u32; 4] = [0, SHIFT, ALTGR, SHIFT | ALTGR];
const PRINTING: [RangeInclusive<u32>; 5] = [2..=13, 16..=27, 30..=41, 43..=53, 71..=83];
const TYPES: &str = r#"
virtual_modifiers NumLock;
type "ONE_LEVEL" { modifiers=None; level_name[Level1]="Any"; };
type "TWO_LEVEL" {
    modifiers=Shift; map[Shift]=Level2;
    level_name[Level1]="Base"; level_name[Level2]="Shift";
};
type "ALPHABETIC" {
    modifiers=Shift+Lock; map[Shift]=Level2; map[Lock]=Level2;
    level_name[Level1]="Base"; level_name[Level2]="Caps";
};
type "KEYPAD" {
    modifiers=Shift+NumLock; map[Shift]=Level2; map[NumLock]=Level2;
    level_name[Level1]="Base"; level_name[Level2]="Number";
};
type "FOUR_LEVEL" {
    modifiers=Shift+Mod5; map[Shift]=Level2; map[Mod5]=Level3; map[Shift+Mod5]=Level4;
    level_name[Level1]="Base"; level_name[Level2]="Shift";
    level_name[Level3]="AltGr"; level_name[Level4]="Shift AltGr";
};
"#;
const COMPATIBILITY: &str =
    "virtual_modifiers NumLock; interpret Any+AnyOf(all) { action=NoAction(); };";

pub(in crate::seat) struct Insertion {
    window: ObjectId,
    text: String,
    started: Instant,
}

impl Insertion {
    fn expired(&self) -> bool {
        self.started.elapsed() >= PATIENCE
    }
}

#[derive(Default)]
struct Part {
    symbols: Vec<char>,
    presses: Vec<(u32, u32)>,
}

impl State {
    pub(crate) fn insert_text(&mut self, text: String) {
        if self.lock.locked || text.is_empty() || text.contains('\0') {
            return;
        }
        let Some(window) = self.windows.focused.clone() else {
            return;
        };
        match &mut self.seat.insertion {
            Some(waiting) if waiting.window == window && !waiting.expired() => {
                waiting.text.push_str(&text);
            }
            insertion => {
                *insertion = Some(Insertion {
                    window,
                    text,
                    started: Instant::now(),
                });
            }
        }
        self.finish_insertion();
    }

    pub(super) fn finish_insertion(&mut self) {
        let Some(request) = &self.seat.insertion else {
            return;
        };
        if self.lock.locked
            || Some(&request.window) != self.windows.focused.as_ref()
            || request.expired()
        {
            self.seat.insertion = None;
            return;
        }
        if self.seat.modifiers[0] != 0 || self.seat.modifiers[1] != 0 {
            return;
        }
        let Some(focus) = self.seat.keyboard_focus.clone() else {
            return;
        };
        if self.windows.root_of(&self.root_surface(&focus)) != request.window {
            return;
        }
        let request = self.seat.insertion.take().expect("pending insertion");
        if self.active_text_input().is_some() {
            let mut remaining = request.text.as_str();
            while !remaining.is_empty() {
                let (chunk, rest) = remaining.split_at(remaining.floor_char_boundary(4000));
                self.send_to_field(false, None, None, Some(chunk.to_owned()));
                remaining = rest;
            }
        } else if let Err(error) = self.insert_keys(&focus, &request.text) {
            eprintln!("kestrel: {error}");
        }
    }

    fn insert_keys(&mut self, target: &ObjectId, text: &str) -> Result<(), Error> {
        let lent = self.text.borrowed_keymap.replace(ObjectId::null());
        let known = std::mem::take(&mut self.seat.inserted);
        let known = if lent == Some(ObjectId::null()) {
            known
        } else {
            Vec::new()
        };
        let time = self.now();
        let serial = self.next_serial();
        for part in parts(known, text) {
            let map = text_map(&part.symbols)?;
            for keyboard in self.seat.keyboards_for(target) {
                send_keymap(keyboard, &map);
                let mut held = None;
                for &(key, modifiers) in &part.presses {
                    if held.replace(modifiers) != Some(modifiers) {
                        keyboard.modifiers(serial, modifiers, 0, 0, 0);
                    }
                    keyboard.key(serial, time, key, KeyState::Pressed);
                    keyboard.key(serial, time, key, KeyState::Released);
                }
                keyboard.modifiers(serial, 0, 0, 0, 0);
            }
            self.seat.inserted = part.symbols;
        }
        Ok(())
    }
}

fn text_map(symbols: &[char]) -> Result<Keymap, Error> {
    let map = keymap(symbols)?;
    Ok(Keymap {
        format: KeymapFormat::XkbV1 as u32,
        fd: crate::backend::sealed_memfd(&map)?,
        size: map.len() as u32 + 1,
    })
}

fn parts(known: Vec<char>, text: &str) -> Vec<Part> {
    let keys = printing();
    let room = keys.len() * LEVELS.len();
    let mut parts = Vec::new();
    let mut part = Part {
        symbols: known,
        presses: Vec::new(),
    };
    for character in text.chars() {
        let known = part.symbols.iter().position(|&known| known == character);
        if known.is_none() {
            if part.symbols.len() == room {
                parts.push(std::mem::take(&mut part));
            }
            part.symbols.push(character);
        }
        let place = known.unwrap_or(part.symbols.len() - 1);
        let press = (keys[place % keys.len()], LEVELS[place / keys.len()]);
        part.presses.push(press);
    }
    parts.push(part);
    parts
}

fn printing() -> Vec<u32> {
    PRINTING.into_iter().flatten().collect()
}

fn keymap(symbols: &[char]) -> Result<String, fmt::Error> {
    let keys = printing();
    let mut codes = String::new();
    let mut levels = String::new();
    for (index, key) in keys.iter().enumerate().take(symbols.len()) {
        write!(codes, "<K{key}>={};", key + EVDEV_OFFSET)?;
        let symbols: Vec<String> = symbols[index..]
            .iter()
            .step_by(keys.len())
            .map(|&character| symbol(character))
            .collect();
        let symbols = symbols.join(",");
        write!(
            levels,
            "key <K{key}> {{ type=\"FOUR_LEVEL\", [ {symbols} ] }};"
        )?;
    }
    Ok(format!(
        "xkb_keymap {{ \
         xkb_keycodes {{ minimum=8; maximum=255; {codes} indicator 1=\"Caps Lock\"; }}; \
         xkb_types {{ {TYPES} }}; \
         xkb_compatibility {{ {COMPATIBILITY} }}; \
         xkb_symbols {{ {levels} }}; }};"
    ))
}

fn symbol(character: char) -> String {
    match character {
        '\n' | '\r' => "Return".to_owned(),
        '\t' => "Tab".to_owned(),
        _ => format!("U{:04X}", u32::from(character)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters_keep_their_place_until_a_keymap_is_full() {
        let family = parts(Vec::new(), "\u{1f469}\u{200d}\u{2764}\u{200d}\u{1f469}").remove(0);
        assert_eq!(family.presses, [(2, 0), (3, 0), (4, 0), (3, 0), (2, 0)]);
        let more = parts(family.symbols, "\u{2764}a").remove(0);
        assert_eq!(more.presses, [(4, 0), (5, 0)]);
        let many: String = ('\u{4e00}'..'\u{4f00}').collect();
        let many = parts(Vec::new(), &many);
        assert_eq!(many[0].presses[60], (2, SHIFT));
        assert_eq!(many[0].presses[239], (83, SHIFT | ALTGR));
        assert_eq!(many[1].presses[0], (2, 0));
    }

    #[test]
    fn the_keymap_compiles() {
        let part = parts(Vec::new(), "\u{1f469}\u{e9}\n\t").remove(0);
        let compiled = xkbcommon::xkb::Keymap::new_from_string(
            &xkbcommon::xkb::Context::new(xkbcommon::xkb::CONTEXT_NO_FLAGS),
            keymap(&part.symbols).expect("the keymap is written"),
            xkbcommon::xkb::KEYMAP_FORMAT_TEXT_V1,
            xkbcommon::xkb::KEYMAP_COMPILE_NO_FLAGS,
        );
        assert!(compiled.is_some());
    }
}
