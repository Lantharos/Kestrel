use crate::{backend::Event, state::State, windows::Window};
use wayland_server::{Resource, backend::ObjectId};

const F8: u32 = 66;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum AgentUse {
    Using,
    Paused,
}

impl State {
    pub(crate) fn agent_use(&self) -> Option<AgentUse> {
        if self.seat.borrowed.is_some() || self.protected_menu().is_some() {
            return Some(AgentUse::Using);
        }
        self.windows
            .stack
            .iter()
            .any(|w| w.visible() && w.tandem_paused)
            .then_some(AgentUse::Paused)
    }

    pub(crate) fn agent_use_of(&self, window: &Window) -> Option<AgentUse> {
        if window.tandem_paused {
            Some(AgentUse::Paused)
        } else if self.seat.borrowed.as_ref() == Some(&window.surface)
            || self.protected_menu() == Some(&window.surface)
        {
            Some(AgentUse::Using)
        } else {
            window.agent_use
        }
    }

    pub(crate) fn tandem_paused(&self, window: &ObjectId) -> bool {
        self.windows.window(window).is_some_and(|w| w.tandem_paused)
    }

    pub(crate) fn borrow_client(&mut self, window: &ObjectId) {
        if let Some(saved) = self
            .seat
            .selection
            .as_ref()
            .and_then(|s| s.save_for_switch(window))
        {
            self.set_selection(Some(saved))
        }
        let serial = self.next_serial();
        if let Some(id) = &self.seat.pointer_focus
            && id.same_client_as(window)
            && let Some(s) = self.surfaces.get(id)
        {
            for p in self.seat.pointers_for(id) {
                p.leave(serial, &s.resource);
                if p.version() >= 5 {
                    p.frame()
                }
            }
        }
        if let Some(id) = &self.seat.keyboard_focus
            && id.same_client_as(window)
            && let Some(s) = self.surfaces.get(id)
        {
            for k in self.seat.keyboards_for(id) {
                k.leave(serial, &s.resource)
            }
        }
        for device in self
            .seat
            .data_devices
            .iter()
            .filter(|d| d.id().same_client_as(window))
        {
            device.selection(None);
        }
        if let Some(id) = self
            .seat
            .keyboard_focus
            .clone()
            .filter(|id| id.same_client_as(window))
        {
            self.text_focus_moved(Some(&id), None);
        }
        self.seat.borrowed = Some(window.clone());
    }

    pub(crate) fn return_client(&mut self) {
        let Some(window) = self.seat.borrowed.take() else {
            return;
        };
        let serial = self.next_serial();
        if let Some(id) = &self.seat.pointer_focus
            && id.same_client_as(&window)
            && let Some(s) = self.surfaces.get(id)
            && let Some((x, y)) = self.client_position(id, self.seat.position)
        {
            for p in self.seat.pointers_for(id) {
                p.enter(serial, &s.resource, x, y);
                if p.version() >= 5 {
                    p.frame()
                }
            }
        }
        if let Some(id) = &self.seat.keyboard_focus
            && id.same_client_as(&window)
            && let Some(s) = self.surfaces.get(id)
        {
            for k in self.seat.keyboards_for(id) {
                self.enter_keyboard(k, &s.resource, serial)
            }
            let focus = id.clone();
            self.text_focus_moved(None, Some(&focus));
            self.announce_selection();
        }
        self.damaged = true;
    }

    fn toggle_agent(&mut self, window: ObjectId) {
        let pause = !self.tandem_paused(&window);
        if pause {
            self.clear_agent();
            self.interrupt_window(&window);
        }
        if let Some(w) = self.windows.window_mut(&window) {
            w.tandem_paused = pause;
        }
        self.window_state_changed(&window);
        self.damaged = true;
    }

    pub(crate) fn takeover(&mut self, event: &Event) -> bool {
        if let Event::Key {
            key: F8,
            pressed: false,
            ..
        } = event
        {
            return std::mem::take(&mut self.remote.takeover_held);
        }
        if self.lock.locked {
            return false;
        }
        if let Event::Key {
            key: F8,
            pressed: true,
            ..
        } = event
        {
            let candidate = self
                .protected_menu()
                .cloned()
                .or_else(|| self.seat.borrowed.clone())
                .or_else(|| {
                    self.windows
                        .stack
                        .iter()
                        .rev()
                        .find(|w| w.visible() && w.tandem_paused)
                        .map(|w| w.surface.clone())
                });
            if let Some(window) = candidate {
                self.remote.takeover_held = true;
                self.toggle_agent(window);
                return true;
            }
        }
        false
    }
}
