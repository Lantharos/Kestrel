use crate::Error;
use crate::seat::{Keymap, keyboard::send_keymap};
use crate::state::State;
use std::fmt::Write;
use std::time::Instant;
use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_keyboard::{KeyState, KeymapFormat};

pub(super) struct Insertion {
    window: ObjectId,
    text: String,
    started: Instant,
}

impl State {
    pub(crate) fn insert_extension_text(&mut self, text: String) {
        if self.lock.locked || text.is_empty() || text.contains('\0') {
            return;
        }
        let Some(window) = self.windows.focused.clone() else {
            return;
        };
        self.seat.insertion = Some(Insertion {
            window,
            text,
            started: Instant::now(),
        });
        self.finish_insertion();
    }

    pub(super) fn finish_insertion(&mut self) {
        let Some(request) = &self.seat.insertion else {
            return;
        };
        if self.lock.locked
            || Some(&request.window) != self.windows.focused.as_ref()
            || request.started.elapsed().as_secs() >= 1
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
        self.return_keymap();
        let time = self.now();
        let serial = self.next_serial();
        let Some(original) = self.seat.keymap.as_ref() else {
            return Ok(());
        };
        let keys: Vec<_> = text.chars().collect();
        for chunk in keys.chunks(200) {
            let map = text_map(chunk)?;
            for keyboard in self.seat.keyboards_for(target) {
                send_keymap(keyboard, &map);
                keyboard.modifiers(serial, 0, 0, 0, 0);
                for index in 0..chunk.len() as u32 {
                    keyboard.key(serial, time, index + 1, KeyState::Pressed);
                    keyboard.key(serial, time, index + 1, KeyState::Released);
                }
            }
        }
        let [depressed, latched, locked, group] = self.seat.modifiers;
        for keyboard in self.seat.keyboards_for(target) {
            send_keymap(keyboard, original);
            keyboard.modifiers(serial, depressed, latched, locked, group);
        }
        Ok(())
    }
}

fn text_map(chars: &[char]) -> Result<Keymap, Error> {
    let mut map = String::from("xkb_keymap { xkb_keycodes { minimum=8; maximum=255;");
    for i in 0..chars.len() {
        write!(map, "<T{i}>={};", i + 9)?;
    }
    map.push_str("}; xkb_types { type \"ONE_LEVEL\" { modifiers=None; }; }; xkb_compatibility {}; xkb_symbols {");
    for (i, &ch) in chars.iter().enumerate() {
        let symbol = match ch {
            '\n' | '\r' => "Return".to_owned(),
            '\t' => "Tab".to_owned(),
            _ => format!("U{:04X}", ch as u32),
        };
        write!(map, "key <T{i}> {{ [ {symbol} ] }};")?;
    }
    map.push_str("}; };");
    Ok(Keymap {
        format: KeymapFormat::XkbV1 as u32,
        fd: crate::backend::sealed_memfd(&map)?,
        size: map.len() as u32 + 1,
    })
}
