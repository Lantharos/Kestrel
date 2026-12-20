use std::time::Duration;

use crate::state::State;

pub(super) const GRACE: Duration = Duration::from_secs(1);
pub(crate) const MAX_WORKSPACES: usize = 10;

impl State {
    pub(super) fn remove_closed_spaces(&mut self) {
        let spaces = &mut self.workspaces;
        spaces.fullscreen.retain(|space| {
            if space.owner.is_some() {
                return true;
            }
            spaces.ids.retain(|&id| id != space.workspace);
            if spaces.active == space.workspace {
                spaces.active = space.home;
            }
            false
        });
    }

    pub(super) fn check_workspaces(&mut self) {
        let occupied: Vec<u64> = self
            .windows
            .stack
            .iter()
            .filter(|window| window.mapped && !self.everywhere(window))
            .map(|window| window.workspace)
            .chain(
                self.workspaces
                    .grace
                    .iter()
                    .map(|&(workspace, _)| workspace),
            )
            .chain(self.windows.stack.iter().filter_map(|w| w.tandem_home))
            .chain(self.workspaces.fullscreen.iter().map(|space| space.home))
            .chain(self.launch_workspaces())
            .collect();
        let workspaces = &mut self.workspaces;
        let mut empty: Vec<bool> = workspaces
            .ids
            .iter()
            .map(|id| !occupied.contains(id) && !self.boards.notes.occupied(*id))
            .collect();
        if empty.last() == Some(&false) && workspaces.desktops().count() < MAX_WORKSPACES {
            let id = workspaces.create();
            workspaces.ids.push(id);
            empty.push(true);
        }
        let active = workspaces.active_index();
        let last_empty = if empty[active] {
            active
        } else {
            empty
                .iter()
                .rposition(|empty| !empty)
                .map_or(0, |last| last + 1)
        };
        empty[active] = false;
        for index in (0..empty.len()).rev() {
            if workspaces.ids.len() == 1 {
                break;
            }
            if empty[index] && index != last_empty {
                workspaces.ids.remove(index);
            }
        }
    }

    pub(crate) fn prepend_workspace(&mut self) -> bool {
        let workspaces = &mut self.workspaces;
        if workspaces.prepended || workspaces.desktops().count() >= MAX_WORKSPACES {
            return false;
        }
        let id = workspaces.create();
        workspaces.ids.insert(0, id);
        workspaces.prepended = true;
        true
    }
}
