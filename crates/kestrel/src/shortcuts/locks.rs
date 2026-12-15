use kestrel_protocols::shortcuts::server::kestrel_shortcut_manager_v1::KestrelShortcutManagerV1;
use wayland_server::Resource;

use crate::state::State;

fn tell(manager: &KestrelShortcutManagerV1, (caps, num): (bool, bool)) {
    if manager.version() >= 2 {
        manager.lock_keys(caps.into(), num.into());
    }
}

impl State {
    pub(crate) fn announce_lock_keys(&mut self) {
        let Some(symbols) = &self.shortcuts.symbols else {
            return;
        };
        let locks = symbols.locks(self.seat.modifiers);
        if self.shortcuts.locks.replace(locks) == Some(locks) {
            return;
        }
        for manager in &self.shortcuts.managers {
            tell(manager, locks);
        }
    }

    pub(crate) fn introduce_shortcut_manager(&mut self, manager: KestrelShortcutManagerV1) {
        if let Some(locks) = self.shortcuts.locks {
            tell(&manager, locks);
        }
        self.shortcuts.managers.push(manager);
    }
}
