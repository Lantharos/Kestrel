mod accelerator;
mod actions;
mod held;
mod keymap;
mod locks;
mod repeat;

pub(crate) use accelerator::{ALT, Accelerator, CONTROL, SHIFT, SUPER, Trigger};
pub(crate) use actions::Action;
pub(crate) use keymap::{Symbols, latin_layout};

use kestrel_protocols::shortcuts::server::kestrel_shortcut_inhibit_prompter_v1::KestrelShortcutInhibitPrompterV1;
use kestrel_protocols::shortcuts::server::kestrel_shortcut_inhibit_request_v1::KestrelShortcutInhibitRequestV1;
use kestrel_protocols::shortcuts::server::kestrel_shortcut_manager_v1::KestrelShortcutManagerV1;
use kestrel_protocols::shortcuts::server::kestrel_shortcut_v1::KestrelShortcutV1;
use wayland_server::Resource;
use wayland_server::backend::ObjectId;
use wayland_protocols::wp::keyboard_shortcuts_inhibit::zv1::server::zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1;

use crate::Error;
use crate::settings::Settings;
use crate::state::State;

pub(crate) struct Bound {
    pub(crate) accelerator: Accelerator,
    pub(crate) press: Option<u32>,
    pub(crate) resource: KestrelShortcutV1,
    pub(crate) unmaskable: bool,
    pub(crate) lock_screen: bool,
    pub(crate) repeats: bool,
}

impl Bound {
    pub(crate) fn active(&self, inhibited: bool, locked: bool) -> bool {
        (!inhibited || self.unmaskable) && (!locked || self.lock_screen)
    }
}

pub(crate) struct Inhibitor {
    pub(crate) surface: ObjectId,
    pub(crate) resource: ZwpKeyboardShortcutsInhibitorV1,
    pub(crate) allowed: bool,
    pub(crate) request: Option<KestrelShortcutInhibitRequestV1>,
    pub(crate) restored: bool,
}

impl Inhibitor {
    fn inhibits(&self) -> bool {
        self.allowed && !self.restored
    }
}

pub(crate) struct Shortcuts {
    pub(crate) symbols: Option<Symbols>,
    pub(crate) actions: Vec<(Accelerator, Action)>,
    pub(crate) bound: Vec<Bound>,
    pub(crate) managers: Vec<KestrelShortcutManagerV1>,
    pub(crate) inhibitors: Vec<Inhibitor>,
    pub(crate) prompter: Option<KestrelShortcutInhibitPrompterV1>,
    pub(crate) repeat: repeat::Repeat,
    locks: Option<(bool, bool)>,
    taken: Vec<(u32, Option<KestrelShortcutV1>)>,
    held: held::Held,
    time: u32,
}

impl Shortcuts {
    pub(crate) fn new(settings: &Settings) -> Result<Self, Error> {
        Ok(Self {
            symbols: None,
            actions: actions::read(settings),
            bound: Vec::new(),
            managers: Vec::new(),
            inhibitors: Vec::new(),
            prompter: None,
            repeat: repeat::Repeat::new()?,
            locks: None,
            taken: Vec::new(),
            held: held::Held::default(),
            time: 0,
        })
    }

    pub(crate) fn reload(&mut self, settings: &Settings) {
        self.actions = actions::read(settings);
    }

    pub(crate) fn unbind(&mut self, resource: &KestrelShortcutV1) {
        self.bound.retain(|bound| bound.resource != *resource);
        self.held.forget(resource);
        self.repeat.forget(resource);
    }
}

impl State {
    pub(crate) fn press_shortcut(&mut self, time: u32, key: u32) -> bool {
        self.shortcuts.time = time;
        self.shortcuts.repeat.stop();
        let Some(symbols) = &self.shortcuts.symbols else {
            return false;
        };
        let group = self.seat.modifiers[3];
        if symbols.modifier_of(key, group).is_some() {
            return false;
        }
        self.cancel_held_shortcuts();
        let Some(symbols) = &self.shortcuts.symbols else {
            return false;
        };
        let active = symbols.modifiers(self.seat.modifiers);
        let pressed = symbols.symbols(key, group);
        if let Some(consume) = self.confined_key(active, pressed) {
            if consume {
                self.shortcuts.taken.push((key, None));
            }
            return consume;
        }
        if self.windows.keyboard_grab.is_some() && !self.lock.locked {
            if self.key_grab(pressed[0], active) {
                self.shortcuts.repeat.start(key, None, self.seat.repeat);
            }
            self.shortcuts.taken.push((key, None));
            return true;
        }
        let matches = |accelerator: &Accelerator| {
            accelerator.modifiers == active
                && matches!(accelerator.trigger, Trigger::Key(sym) if pressed.contains(&sym))
        };
        let inhibited = self.shortcuts_inhibited();
        let locked = self.lock.locked;
        let action = self
            .shortcuts
            .actions
            .iter()
            .find(|(accelerator, action)| {
                (self.boards.active || !action.board_only())
                    && !locked
                    && matches(accelerator)
                    && (!inhibited || action.unmaskable())
            })
            .map(|(_, action)| *action);
        let shell_handles = matches!(
            action,
            Some(
                Action::Maximize | Action::Unmaximize | Action::ToDisplay(_) | Action::Workspace(_)
            )
        ) && self
            .shortcuts
            .bound
            .iter()
            .any(|bound| matches(&bound.accelerator) && bound.active(inhibited, locked));
        if let Some(action) = action
            && !shell_handles
            && self.run_action(action)
        {
            self.shortcuts.taken.push((key, None));
            return true;
        }
        let Some((resource, repeats)) = self
            .shortcuts
            .bound
            .iter()
            .rev()
            .find(|bound| matches(&bound.accelerator) && bound.active(inhibited, locked))
            .map(|bound| (bound.resource.clone(), bound.repeats))
        else {
            return false;
        };
        self.send_pressed(&resource, time);
        if repeats {
            self.shortcuts
                .repeat
                .start(key, Some(resource.clone()), self.seat.repeat);
        }
        self.shortcuts.taken.push((key, Some(resource)));
        true
    }

    pub(crate) fn send_pressed(&mut self, resource: &KestrelShortcutV1, time: u32) {
        let serial = self.next_serial();
        if let Some(client) = resource.client() {
            self.activation.shortcut_delivered(serial, client.id());
        }
        if resource.version() >= 2
            && let Some(output) = self.output_at(self.seat.position)
        {
            resource.output(output.info.name.clone());
        }
        if let Some(binding) = self
            .shortcuts
            .bound
            .iter_mut()
            .find(|b| b.resource == *resource)
        {
            binding.press = Some(serial);
        }
        resource.pressed(serial, time);
    }

    pub(crate) fn release_shortcut(&mut self, time: u32, key: u32) -> bool {
        self.shortcuts.time = time;
        self.shortcuts.repeat.release(key);
        let Some(index) = self
            .shortcuts
            .taken
            .iter()
            .position(|(held, _)| *held == key)
        else {
            return false;
        };
        let (_, resource) = self.shortcuts.taken.swap_remove(index);
        if let Some(resource) = resource
            && resource.is_alive()
        {
            resource.released(time);
        }
        true
    }

    pub(crate) fn shortcuts_inhibited(&self) -> bool {
        let Some(focus) = &self.seat.keyboard_focus else {
            return false;
        };
        self.shortcuts
            .inhibitors
            .iter()
            .any(|inhibitor| inhibitor.surface == *focus && inhibitor.inhibits())
    }

    fn restore_shortcuts(&mut self) -> bool {
        let Some(focus) = self.seat.keyboard_focus.clone() else {
            return false;
        };
        let Some(inhibitor) = self
            .shortcuts
            .inhibitors
            .iter_mut()
            .find(|inhibitor| inhibitor.surface == focus && inhibitor.inhibits())
        else {
            return false;
        };
        inhibitor.restored = true;
        inhibitor.resource.inactive();
        true
    }

    pub(crate) fn keyboard_focus_moved(&self, from: Option<&ObjectId>, to: Option<&ObjectId>) {
        for inhibitor in self
            .shortcuts
            .inhibitors
            .iter()
            .filter(|inhibitor| inhibitor.inhibits())
        {
            if Some(&inhibitor.surface) == from {
                inhibitor.resource.inactive();
            }
            if Some(&inhibitor.surface) == to {
                inhibitor.resource.active();
            }
        }
    }
}
