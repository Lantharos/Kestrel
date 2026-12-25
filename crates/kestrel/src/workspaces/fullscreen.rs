use wayland_server::backend::ObjectId;

use super::Workspaces;
use crate::state::State;
use crate::windows::Window;

pub(super) struct Fullscreen {
    pub(super) workspace: u64,
    pub(super) home: u64,
    pub(super) owner: Option<ObjectId>,
}

impl Workspaces {
    pub(crate) fn home(&self, workspace: u64) -> u64 {
        self.fullscreen
            .iter()
            .find(|space| space.workspace == workspace)
            .map_or(workspace, |space| space.home)
    }

    pub(super) fn desktops(&self) -> impl Iterator<Item = u64> + '_ {
        self.ids.iter().copied().filter(|&id| self.home(id) == id)
    }

    pub(crate) fn desktop_number(&self, workspace: u64) -> Option<usize> {
        let home = self.home(workspace);
        self.desktops().position(|id| id == home)
    }

    pub(super) fn numbered(&self, number: usize) -> Option<usize> {
        self.index_of(self.desktops().nth(number)?)
    }
}

impl State {
    pub(crate) fn fullscreen_outputs(&self) -> Vec<u32> {
        let mut decided = Vec::new();
        let mut covered = Vec::new();
        for window in self.windows.stack.iter().rev() {
            let passed_over =
                !window.fullscreen && (window.always_on_top || self.belongs_to_fullscreen(window));
            if passed_over || !window.visible() {
                continue;
            }
            let Some(output) = self
                .window_output(window)
                .filter(|output| !decided.contains(output))
            else {
                continue;
            };
            decided.push(output);
            if window.fullscreen {
                covered.push(output);
            }
        }
        covered
    }

    fn belongs_to_fullscreen(&self, window: &Window) -> bool {
        let above = |window: &Window| self.windows.window(window.parent.as_ref()?);
        std::iter::successors(above(window), |parent| above(parent))
            .any(|parent| parent.fullscreen && parent.visible())
    }

    pub(crate) fn sync_fullscreen_workspace(&mut self, id: &ObjectId) {
        let Some(window) = self.windows.window(id) else {
            return;
        };
        let separate = window.mapped
            && window.fullscreen
            && !window.sticky
            && !window.tandem
            && window.tandem_home.is_none()
            && window.parent.is_none()
            && !window.x11_dialog
            && !crate::confinement::kiosk()
            && self
                .main_output()
                .is_some_and(|output| Some(output.key()) == window.fullscreen_on);
        if !separate {
            self.leave_fullscreen_workspace(id);
            return;
        }
        if self
            .workspaces
            .fullscreen
            .iter()
            .any(|space| space.owner.as_ref() == Some(id))
        {
            return;
        }
        let home = self.workspaces.home(window.workspace);
        let Some(index) = self.workspaces.index_of(home) else {
            return;
        };
        let follow = window.workspace == self.workspaces.active && !window.minimized;
        let workspace = if let Some(space) = self
            .workspaces
            .fullscreen
            .iter_mut()
            .find(|space| space.home == home && space.owner.is_none())
        {
            space.owner = Some(id.clone());
            space.workspace
        } else {
            let workspace = self.workspaces.create();
            self.workspaces.ids.insert(index + 1, workspace);
            self.workspaces.fullscreen.push(Fullscreen {
                workspace,
                home,
                owner: Some(id.clone()),
            });
            workspace
        };
        self.move_family(id, workspace);
        self.follow_fullscreen(id, workspace, follow);
    }

    fn move_family(&mut self, id: &ObjectId, workspace: u64) {
        let mut family = vec![id.clone()];
        let mut index = 0;
        while index < family.len() {
            for window in &mut self.windows.stack {
                if window.surface == family[index] {
                    window.workspace = workspace;
                } else if window.parent.as_ref() == Some(&family[index])
                    && !family.contains(&window.surface)
                {
                    family.push(window.surface.clone());
                }
            }
            index += 1;
        }
    }

    pub(crate) fn leave_fullscreen_workspace(&mut self, id: &ObjectId) {
        let Some(index) = self
            .workspaces
            .fullscreen
            .iter()
            .position(|space| space.owner.as_ref() == Some(id))
        else {
            return;
        };
        let space = &mut self.workspaces.fullscreen[index];
        space.owner = None;
        for window in &mut self.windows.stack {
            if window.workspace == space.workspace {
                window.workspace = space.home;
            }
        }
        let (home, follow) = (space.home, self.workspaces.active == space.workspace);
        self.follow_fullscreen(id, home, follow);
    }

    fn follow_fullscreen(&mut self, id: &ObjectId, workspace: u64, follow: bool) {
        if follow && let Some(index) = self.workspaces.index_of(workspace) {
            self.switch_workspace(index, false);
            if self.workspaces.slide.is_some() {
                self.workspaces.moving = Some(id.clone());
            }
        } else {
            self.sync_workspaces();
        }
    }
}
