mod surface;

use kestrel_protocols::lock::server::kestrel_lock_manager_v1::KestrelLockManagerV1;
use wayland_protocols::ext::session_lock::v1::server::ext_session_lock_v1::ExtSessionLockV1;
use wayland_server::Resource;
use wayland_server::backend::{ClientId, ObjectId};

pub(crate) use surface::LockSurface;

const ABANDONED: u32 = 2;
const LOCKED: u32 = 5;

use crate::backend::TouchEvent;
use crate::state::State;
use crate::windows::{KEYBOARD_EXCLUSIVE, LAYER_OVERLAY, LayerSurface};

#[derive(Default)]
pub(crate) struct Lock {
    pub(crate) locked: bool,
    pub(crate) owner: Option<ExtSessionLockV1>,
    pub(crate) announced: bool,
    pub(crate) revealed: bool,
    pub(crate) surfaces: Vec<LockSurface>,
    pub(crate) managers: Vec<KestrelLockManagerV1>,
}

impl Lock {
    pub(crate) fn owned_by(&self, lock: &ExtSessionLockV1) -> bool {
        self.owner.as_ref() == Some(lock)
    }

    pub(crate) fn surface(&self, id: &ObjectId) -> Option<&LockSurface> {
        self.surfaces.iter().find(|surface| surface.surface == *id)
    }

    pub(crate) fn surface_mut(&mut self, id: &ObjectId) -> Option<&mut LockSurface> {
        self.surfaces
            .iter_mut()
            .find(|surface| surface.surface == *id)
    }

    fn tell(&self, manager: &KestrelLockManagerV1) {
        if manager.version() >= LOCKED {
            manager.locked(u32::from(self.locked));
        }
    }

    fn tell_managers(&self) {
        for manager in &self.managers {
            self.tell(manager);
        }
    }

    pub(crate) fn shown(&self) -> impl Iterator<Item = &LockSurface> {
        self.surfaces.iter().filter(|surface| surface.mapped)
    }
}

impl State {
    pub(crate) fn lock_session(&mut self, lock: ExtSessionLockV1) {
        if self.lock.locked && self.lock.owner.is_some() {
            lock.finished();
            return;
        }
        self.clear_agent();
        let taking_over = self.lock.locked;
        self.lock = Lock {
            locked: true,
            owner: Some(lock),
            announced: false,
            revealed: false,
            surfaces: Vec::new(),
            managers: std::mem::take(&mut self.lock.managers),
        };
        self.lock_shortcuts();
        self.recovery.note_locked(true);
        if taking_over {
            self.announce_lock();
        } else {
            self.lock.tell_managers();
        }
        self.finish_grab(true);
        self.cancel_drag();
        self.touch(TouchEvent::Cancel);
        self.cancel_tablet_tools();
        self.cancel_gesture();
        self.dismiss_grabbed_popups();
        self.input_sources.lock();
        self.set_selection(None);
        self.lock_changed();
        self.set_pointer_focus(None);
    }

    pub(crate) fn start_locked(&mut self) {
        self.lock.locked = true;
        self.input_sources.lock();
        self.lock_changed();
    }

    pub(crate) fn unlock_session(&mut self) {
        self.lock = Lock {
            managers: std::mem::take(&mut self.lock.managers),
            ..Lock::default()
        };
        self.lock.tell_managers();
        for layer in &mut self.windows.layers {
            layer.over_lock = false;
        }
        self.recovery.note_locked(false);
        self.input_sources.unlock();
        self.announce_to_controls();
        self.lock_changed();
    }

    pub(crate) fn abandon_lock(&mut self, lock: &ExtSessionLockV1) {
        if self.lock.owned_by(lock) {
            self.lock.owner = None;
            self.lock.revealed = false;
            self.lock.surfaces.clear();
            self.lock_changed();
            for manager in &self.lock.managers {
                manager.abandoned();
            }
        }
    }

    pub(crate) fn watch_lock(&mut self, manager: KestrelLockManagerV1) {
        if manager.version() < ABANDONED {
            return;
        }
        self.lock.tell(&manager);
        if self.lock.locked && self.lock.owner.is_none() {
            manager.abandoned();
        }
        self.lock.managers.push(manager);
    }

    pub(crate) fn unwatch_lock(&mut self, manager: &KestrelLockManagerV1) {
        self.lock.managers.retain(|watching| watching != manager);
    }

    pub(crate) fn show_over_lock(&mut self, surface: &ObjectId) {
        if self.lock.locked
            && !self.lock.revealed
            && let Some(layer) = self
                .windows
                .layers
                .iter_mut()
                .find(|layer| layer.surface == *surface && layer.current.layer == LAYER_OVERLAY)
        {
            layer.over_lock = true;
            self.damaged = true;
            self.refocus();
        }
    }

    pub(crate) fn over_lock(&self) -> impl Iterator<Item = &LayerSurface> {
        self.windows
            .layers
            .iter()
            .filter(|layer| layer.over_lock && layer.mapped && layer.current.layer == LAYER_OVERLAY)
    }

    pub(crate) fn reveal_session(&mut self, client: &ClientId) {
        let holder = self
            .lock
            .owner
            .as_ref()
            .and_then(|owner| owner.client())
            .map(|owner| owner.id());
        if self.lock.announced && !self.lock.revealed && holder.as_ref() == Some(client) {
            self.lock.revealed = true;
            self.lock_changed();
        }
    }

    fn lock_changed(&mut self) {
        self.cursor_moved = true;
        for output in &mut self.outputs {
            output.damage_all();
        }
        self.damaged = true;
        self.refocus();
        self.refocus_pointer();
    }

    pub(crate) fn announce_lock(&mut self) {
        if !self.lock.locked || self.lock.announced {
            return;
        }
        if let Some(owner) = &self.lock.owner
            && !(self.damaged && self.display_power.on)
            && self.outputs.iter().all(|output| output.damage.is_empty())
        {
            owner.locked();
            self.lock.announced = true;
        }
    }

    pub(crate) fn lock_focus(&self) -> Option<ObjectId> {
        let shown = || self.lock.shown();
        let current = self
            .seat
            .keyboard_focus
            .as_ref()
            .filter(|focus| shown().any(|surface| surface.surface == **focus));
        let under_pointer = || {
            let output = self.output_at(self.seat.position)?.key();
            shown().find(|surface| surface.output == Some(output))
        };
        let over_lock = || {
            self.over_lock()
                .filter(|layer| layer.current.keyboard == KEYBOARD_EXCLUSIVE)
                .last()
                .map(|layer| layer.surface.clone())
        };
        over_lock()
            .or_else(|| current.cloned())
            .or_else(|| under_pointer().map(|surface| surface.surface.clone()))
            .or_else(|| shown().next().map(|surface| surface.surface.clone()))
    }

    pub(crate) fn lock_surface_origin(&self, surface: &LockSurface) -> Option<(i32, i32)> {
        let output = self.output(surface.output?)?;
        let rect = output.rect();
        Some((rect.x0, rect.y0))
    }

    pub(crate) fn forget_lock_surface(&mut self, id: &ObjectId) {
        if self.lock.surface(id).is_some() {
            self.lock.surfaces.retain(|surface| surface.surface != *id);
            self.damaged = true;
            if self.lock.locked {
                self.refocus();
            }
        }
    }
}
