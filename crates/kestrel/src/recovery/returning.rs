use std::time::{Duration, Instant};

use wayland_server::backend::ObjectId;

use super::lost::{LostApp, lost_apps};
use super::note::SavedWindow;
use super::processes::Processes;
use super::session::Recorded;
use crate::poller::Poller;
use crate::state::State;
use crate::wayland::toplevels::Listing;
use crate::windows::Window;

const RETURN_WITHIN: Duration = Duration::from_secs(60);

pub(crate) struct Returning {
    awaited: Vec<SavedWindow>,
    claimed: Vec<Option<ObjectId>>,
    gone: Vec<SavedWindow>,
    until: Instant,
    processes: Processes,
}

impl Returning {
    pub(super) fn after_crash(
        saved: Vec<SavedWindow>,
        poller: &mut Poller,
    ) -> (Self, Vec<LostApp>) {
        let mut processes = Processes::default();
        let (awaited, gone): (Vec<_>, Vec<_>) = saved
            .into_iter()
            .partition(|saved| processes.watch(saved.pid, poller));
        let mut returning = Self {
            claimed: vec![None; awaited.len()],
            awaited,
            gone,
            until: Instant::now() + RETURN_WITHIN,
            processes,
        };
        let lost = returning.lost();
        (returning, lost)
    }

    pub(super) fn at_login(recorded: Vec<Recorded>) -> (Self, Vec<LostApp>) {
        let gone: Vec<_> = recorded
            .iter()
            .map(|window| (window.copy, &window.placement))
            .collect();
        let mut lost = lost_apps(&gone);
        lost.retain(|app| !super::session::autostarts(&app.app_id));
        let awaited: Vec<SavedWindow> = recorded
            .into_iter()
            .map(|window| SavedWindow::at_login(window.placement))
            .collect();
        let returning = Self {
            claimed: vec![None; awaited.len()],
            awaited,
            gone: Vec::new(),
            until: Instant::now() + RETURN_WITHIN,
            processes: Processes::default(),
        };
        (returning, lost)
    }

    pub(super) fn none() -> Self {
        Self {
            awaited: Vec::new(),
            claimed: Vec::new(),
            gone: Vec::new(),
            until: Instant::now(),
            processes: Processes::default(),
        }
    }

    pub(super) fn end(&mut self, poller: &mut Poller) {
        self.processes.forget_all(poller);
        *self = Self::none();
    }

    fn process_ended(&mut self, token: u64, poller: &mut Poller) -> Option<Vec<LostApp>> {
        let pid = self.processes.ended(token, poller)?;
        let mut index = 0;
        while index < self.awaited.len() {
            if self.claimed[index].is_none() && self.awaited[index].pid == pid {
                self.gone.push(self.awaited.remove(index));
                self.claimed.remove(index);
            } else {
                index += 1;
            }
        }
        Some(self.lost())
    }

    fn lost(&mut self) -> Vec<LostApp> {
        let awaited = &self.awaited;
        let lost: Vec<SavedWindow> = self
            .gone
            .extract_if(.., |gone| {
                !awaited
                    .iter()
                    .any(|saved| saved.placement.app_id == gone.placement.app_id)
            })
            .collect();
        let windows: Vec<_> = lost
            .iter()
            .map(|saved| (saved.pid, &saved.placement))
            .collect();
        lost_apps(&windows)
    }

    fn awaits_process(&self, pid: i32) -> bool {
        self.awaited
            .iter()
            .zip(&self.claimed)
            .any(|(saved, claimed)| claimed.is_none() && saved.pid == pid)
    }

    fn awaiting(&self) -> bool {
        self.awaiting_for().is_some()
    }

    pub(super) fn awaiting_for(&self) -> Option<Duration> {
        let left = self.until.saturating_duration_since(Instant::now());
        (!left.is_zero() && self.claimed.iter().any(Option::is_none)).then_some(left)
    }

    fn claim(
        &mut self,
        id: &ObjectId,
        pid: i32,
        listing: &Listing,
        poller: &mut Poller,
    ) -> Option<usize> {
        if !self.awaiting() {
            return None;
        }
        let index = self.place_for(pid, listing)?;
        self.claimed[index] = Some(id.clone());
        if !self.awaits_process(pid) {
            self.processes.forget(pid, poller);
        }
        Some(index)
    }

    fn place_for(&self, pid: i32, listing: &Listing) -> Option<usize> {
        (0..self.awaited.len())
            .filter(|index| {
                let saved = &self.awaited[*index];
                self.claimed[*index].is_none()
                    && (saved.pid == 0 || saved.pid == pid)
                    && saved.placement.app_id == listing.app_id
            })
            .min_by_key(|index| {
                let saved = &self.awaited[*index];
                let key = &saved.placement.key;
                (
                    *key != listing.key,
                    key.is_some(),
                    saved.title != listing.title,
                )
            })
    }

    fn index_of(&self, id: &ObjectId) -> Option<usize> {
        self.claimed
            .iter()
            .position(|claimed| claimed.as_ref() == Some(id))
    }
}

impl State {
    pub(crate) fn returning_process_ended(&mut self, token: u64) -> bool {
        let Some(lost) = self
            .recovery
            .returning
            .process_ended(token, &mut self.poller)
        else {
            return false;
        };
        for app in lost {
            self.recovery.reopen(app);
        }
        self.finish_returning();
        true
    }

    pub(crate) fn place_returning(&mut self, id: &ObjectId) {
        let Some(window) = self.windows.window(id) else {
            return;
        };
        let Some(pid) = window.pid else {
            return;
        };
        let Some(index) = self
            .recovery
            .returning
            .claim(id, pid, &window.listing, &mut self.poller)
        else {
            return;
        };
        let saved = self.recovery.returning.awaited[index].placement.clone();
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
            self.set_fullscreen(id, true, None);
        }
    }

    pub(crate) fn window_returned(&mut self, id: &ObjectId) {
        let Some(index) = self.recovery.returning.index_of(id) else {
            return;
        };
        let saved = self.recovery.returning.awaited[index].placement.clone();
        self.restore_workspace(id, saved.workspace, saved.sticky);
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
            .find(|(saved, _)| saved.placement.focused && !saved.placement.minimized)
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
        self.finish_returning();
    }

    fn finish_returning(&mut self) {
        let returning = &self.recovery.returning;
        let opening = returning.claimed.iter().flatten().any(|claimed| {
            self.windows
                .window(claimed)
                .is_some_and(|window| !window.mapped)
        });
        if !opening && !returning.awaiting() {
            self.recovery.returning.end(&mut self.poller);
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

#[cfg(test)]
mod tests {
    use super::super::lost::tests::window;
    use super::*;

    const NOTES: &str = "org.example.Notes";

    fn saved(pid: i32, key: Option<&str>, title: &str) -> SavedWindow {
        SavedWindow {
            pid,
            title: title.to_owned(),
            ..SavedWindow::at_login(window(NOTES, key, 0))
        }
    }

    fn returning(awaited: Vec<SavedWindow>, gone: Vec<SavedWindow>) -> Returning {
        Returning {
            claimed: vec![None; awaited.len()],
            awaited,
            gone,
            ..Returning::none()
        }
    }

    fn listing(key: Option<&str>, title: &str) -> Listing {
        Listing {
            app_id: NOTES.to_owned(),
            key: key.map(str::to_owned),
            title: title.to_owned(),
            ..Listing::default()
        }
    }

    #[test]
    fn a_window_leaves_places_of_other_keys_for_last() {
        let places = returning(vec![saved(0, Some("a"), ""), saved(0, None, "")], vec![]);
        assert_eq!(places.place_for(9, &listing(None, "Import")), Some(1));
        assert_eq!(places.place_for(9, &listing(Some("new"), "Notes")), Some(1));
        let keyed = returning(vec![saved(0, Some("a"), "")], vec![]);
        assert_eq!(keyed.place_for(9, &listing(Some("new"), "Notes")), Some(0));
    }

    #[test]
    fn windows_sharing_a_key_return_by_title() {
        let places = returning(
            vec![
                saved(4, Some("main"), "Tides"),
                saved(4, Some("main"), "Garden"),
            ],
            vec![],
        );
        assert_eq!(
            places.place_for(4, &listing(Some("main"), "Garden")),
            Some(1)
        );
    }

    #[test]
    fn processes_that_end_one_after_another_are_all_lost() {
        let mut returning = returning(vec![saved(7, Some("b"), "")], vec![saved(4, Some("a"), "")]);
        assert!(returning.lost().is_empty());
        returning.gone.append(&mut returning.awaited);
        assert_eq!(returning.lost().len(), 2);
    }
}
