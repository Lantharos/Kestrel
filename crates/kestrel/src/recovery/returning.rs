use std::collections::HashSet;
use std::time::{Duration, Instant};

use wayland_server::backend::ObjectId;

use super::note::SavedWindow;
use crate::state::State;
use crate::windows::Window;

const RETURN_WITHIN: Duration = Duration::from_secs(60);

pub(crate) struct Returning {
    awaited: Vec<SavedWindow>,
    claimed: Vec<Option<ObjectId>>,
    until: Instant,
}

impl Returning {
    pub(super) fn after_crash(saved: Vec<SavedWindow>) -> (Self, Vec<String>) {
        let (awaited, gone): (Vec<_>, Vec<_>) = saved.into_iter().partition(SavedWindow::alive);
        let returning: HashSet<&str> = awaited.iter().map(|saved| saved.app_id.as_str()).collect();
        let mut lost: Vec<String> = Vec::new();
        for saved in gone {
            if !saved.app_id.is_empty()
                && !returning.contains(saved.app_id.as_str())
                && !lost.contains(&saved.app_id)
            {
                lost.push(saved.app_id);
            }
        }
        let returning = Self {
            claimed: vec![None; awaited.len()],
            awaited,
            until: Instant::now() + RETURN_WITHIN,
        };
        (returning, lost)
    }

    pub(super) fn none() -> Self {
        Self {
            awaited: Vec::new(),
            claimed: Vec::new(),
            until: Instant::now(),
        }
    }

    fn awaiting(&self) -> bool {
        self.awaiting_for().is_some()
    }

    pub(super) fn awaiting_for(&self) -> Option<Duration> {
        let left = self.until.saturating_duration_since(Instant::now());
        (!left.is_zero() && self.claimed.iter().any(Option::is_none)).then_some(left)
    }

    fn claim(&mut self, id: &ObjectId, pid: i32, app_id: &str, title: &str) -> Option<usize> {
        if !self.awaiting() {
            return None;
        }
        let open = |index: &usize| {
            let saved = &self.awaited[*index];
            self.claimed[*index].is_none() && saved.pid == pid && saved.app_id == app_id
        };
        let candidates: Vec<usize> = (0..self.awaited.len()).filter(open).collect();
        let index = candidates
            .iter()
            .copied()
            .find(|index| self.awaited[*index].title == title)
            .or(candidates.first().copied())?;
        self.claimed[index] = Some(id.clone());
        Some(index)
    }

    fn index_of(&self, id: &ObjectId) -> Option<usize> {
        self.claimed
            .iter()
            .position(|claimed| claimed.as_ref() == Some(id))
    }
}

impl State {
    pub(crate) fn place_returning(&mut self, id: &ObjectId) {
        let Some(window) = self.windows.window(id) else {
            return;
        };
        let Some(pid) = window.pid else {
            return;
        };
        let (app_id, title) = (window.listing.app_id.clone(), window.listing.title.clone());
        let Some(index) = self.recovery.returning.claim(id, pid, &app_id, &title) else {
            return;
        };
        let saved = self.recovery.returning.awaited[index].clone();
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        window.position = saved.position;
        window.size = saved.size;
        window.snapped = saved.snapped.map(|snapped| snapped.snapped());
        if !saved.maximized && !saved.fullscreen {
            window.requested = Some(saved.position);
        }
        if saved.maximized {
            self.set_maximized(id, true);
        }
        if saved.fullscreen {
            self.set_fullscreen(id, true);
        }
    }

    pub(crate) fn window_returned(&mut self, id: &ObjectId) {
        let Some(index) = self.recovery.returning.index_of(id) else {
            return;
        };
        let saved = self.recovery.returning.awaited[index].clone();
        if saved.above {
            self.set_always_on_top(id, true);
        }
        self.stack_returned();
        if saved.minimized {
            self.minimize_window(id);
        }
        let focused = self
            .recovery
            .returning
            .awaited
            .iter()
            .zip(&self.recovery.returning.claimed)
            .find(|(saved, _)| saved.focused && !saved.minimized)
            .and_then(|(_, claimed)| claimed.clone())
            .filter(|claimed| {
                self.windows
                    .window(claimed)
                    .is_some_and(|window| window.mapped)
            });
        if let Some(focused) = focused
            && !self.lock.locked
        {
            self.focus(Some(focused));
        }
        if !self.recovery.returning.awaiting() {
            self.recovery.returning = Returning::none();
            self.recovery.windows_changed();
            self.recovery.arm(super::NOTE_AFTER);
        }
    }

    fn stack_returned(&mut self) {
        let returning = &self.recovery.returning;
        let mut slots: Vec<usize> = Vec::new();
        let mut order: Vec<usize> = Vec::new();
        for (slot, window) in self.windows.stack.iter().enumerate() {
            if let Some(index) = returning.index_of(&window.surface) {
                slots.push(slot);
                order.push(index);
            }
        }
        let mut sorted: Vec<(usize, usize)> =
            order.into_iter().zip(slots.iter().copied()).collect();
        sorted.sort_by_key(|(index, _)| *index);
        let mut taken: Vec<Option<Window>> = self.windows.stack.drain(..).map(Some).collect();
        let moved: Vec<Window> = sorted
            .iter()
            .map(|(_, slot)| taken[*slot].take().expect("each slot is taken once"))
            .collect();
        for (slot, window) in slots.into_iter().zip(moved) {
            taken[slot] = Some(window);
        }
        self.windows.stack = taken.into_iter().flatten().collect();
        self.windows.restack();
        self.damaged = true;
    }
}
