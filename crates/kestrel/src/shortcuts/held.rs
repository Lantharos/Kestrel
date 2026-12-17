use kestrel_protocols::shortcuts::server::kestrel_shortcut_v1::KestrelShortcutV1;
use wayland_server::Resource;

use crate::shortcuts::{Accelerator, Trigger};
use crate::state::State;

#[derive(Default)]
pub(crate) struct Held {
    pressed: Vec<KestrelShortcutV1>,
    modifiers: u8,
}

impl Held {
    pub(crate) fn forget(&mut self, resource: &KestrelShortcutV1) {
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
