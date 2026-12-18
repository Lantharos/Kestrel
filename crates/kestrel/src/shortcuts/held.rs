use kestrel_protocols::shortcuts::server::kestrel_shortcut_v1::KestrelShortcutV1;
use wayland_server::Resource;

use crate::shortcuts::{Accelerator, Trigger};
use crate::state::State;

#[derive(Default)]
pub(crate) struct Held {
    pressed: Vec<KestrelShortcutV1>,
    modifiers: u8,
    consumed: Vec<(KestrelShortcutV1, Vec<u32>)>,
}

impl Held {
    pub(crate) fn forget(&mut self, resource: &KestrelShortcutV1) {
        self.consumed.retain(|(held, _)| held != resource);
        self.pressed.retain(|pressed| pressed != resource);
    }
}

impl State {
    pub(crate) fn held_modifiers_changed(&mut self) {
        let Some(symbols) = &self.shortcuts.symbols else {
            return;
        };
        let active = symbols.modifiers(self.seat.modifiers);
        let before = std::mem::replace(&mut self.shortcuts.held.modifiers, active);
        if active == before {
            return;
        }
        let grew = active & !before != 0;
        let time = self.shortcuts.time;
        for resource in self.shortcuts.held.pressed.drain(..) {
            if grew {
                resource.cancelled();
            } else {
                resource.released(time);
            }
        }
        let group = self.seat.modifiers[3];
        let typing = self
            .seat
            .pressed
            .iter()
            .any(|&key| symbols.modifier_of(key, group).is_none());
        if !grew || typing {
            return;
        }
        let wanted = Accelerator {
            modifiers: active,
            trigger: Trigger::Held,
        };
        let inhibited = self.shortcuts_inhibited();
        let Some(resource) = self
            .shortcuts
            .bound
            .iter()
            .rev()
            .find(|bound| bound.accelerator == wanted && bound.active(inhibited, self.lock.locked))
            .map(|bound| bound.resource.clone())
        else {
            return;
        };
        self.send_pressed(&resource, time);
        self.shortcuts.held.pressed.push(resource);
    }

    pub(crate) fn consume_held(&mut self, resource: &KestrelShortcutV1, serial: u32) -> Vec<u32> {
        let modifiers_only = self.shortcuts.held.pressed.contains(resource);
        if !modifiers_only
            && !self
                .shortcuts
                .taken
                .iter()
                .any(|(_, held)| held.as_ref() == Some(resource))
        {
            return Vec::new();
        }
        let Some(binding) = self
            .shortcuts
            .bound
            .iter_mut()
            .find(|b| b.resource == *resource && b.press == Some(serial))
        else {
            return Vec::new();
        };
        let Some(symbols) = &self.shortcuts.symbols else {
            return Vec::new();
        };
        binding.press = None;
        let group = self.seat.modifiers[3];
        let keys: Vec<_> = self
            .seat
            .pressed
            .iter()
            .copied()
            .filter(|&key| {
                symbols
                    .modifier_of(key, group)
                    .is_some_and(|m| binding.accelerator.modifiers & m != 0)
            })
            .collect();
        if keys.is_empty() {
            return keys;
        }
        if modifiers_only {
            self.shortcuts.held.pressed.clear();
            self.shortcuts
                .held
                .consumed
                .push((resource.clone(), keys.clone()));
        }
        let time = self.now();
        for &key in &keys {
            self.send_key(time, key, false);
        }
        keys
    }

    pub(crate) fn release_consumed(&mut self, time: u32, key: u32) {
        self.shortcuts.held.consumed.retain(|(resource, keys)| {
            if !keys.contains(&key) {
                return true;
            }
            resource.released(time);
            false
        });
    }

    pub(crate) fn reset_consumed(&mut self) {
        for (resource, _) in self.shortcuts.held.consumed.drain(..) {
            resource.cancelled();
        }
    }

    pub(crate) fn lock_shortcuts(&mut self) {
        let shortcuts = &mut self.shortcuts;
        let keep = |resource: &KestrelShortcutV1| {
            if shortcuts
                .bound
                .iter()
                .any(|binding| binding.resource == *resource && binding.lock_screen)
            {
                return true;
            }
            if resource.is_alive() {
                resource.cancelled();
            }
            false
        };
        shortcuts.held.pressed.retain(keep);
        shortcuts
            .held
            .consumed
            .retain(|(resource, _)| keep(resource));
        for (_, taken) in &mut shortcuts.taken {
            if let Some(resource) = taken
                && !keep(resource)
            {
                shortcuts.repeat.forget(resource);
                *taken = None;
            }
        }
    }

    pub(crate) fn cancel_held_shortcuts(&mut self) {
        for resource in self.shortcuts.held.pressed.drain(..) {
            if resource.is_alive() {
                resource.cancelled();
            }
        }
    }
}
