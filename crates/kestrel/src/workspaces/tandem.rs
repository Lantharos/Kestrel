use crate::state::State;
use crate::windows::Window;
use wayland_server::backend::ObjectId;

impl State {
    pub(super) fn agent_workspace(&mut self) -> u64 {
        if let Some(other) = self.windows.stack.iter().find(|w| w.tandem_home.is_some()) {
            other.workspace
        } else {
            let new = self.workspaces.create();
            self.workspaces.ids.push(new);
            new
        }
    }
    pub(crate) fn handoff(&mut self, id: &ObjectId, away: bool) {
        let Some(w) = self.windows.window(id) else {
            return;
        };
        if w.tandem
            || w.tandem_home.is_some() == away
            || (away && (w.sticky || w.minimized || w.parked || w.parent.is_some()))
        {
            return;
        }
        let home = self.workspaces.home(w.workspace);
        let target = w.tandem_home.unwrap_or_else(|| self.agent_workspace());
        let w = self.windows.window_mut(id).expect("window exists");
        w.tandem_home = away.then_some(home);
        self.move_family(id, target);
        self.sync_fullscreen_workspace(id);
        self.sync_workspaces();
        self.window_state_changed(id);
        self.damaged = true;
    }

    fn agent_uses(&self, window: &Window) -> bool {
        let id = &window.surface;
        window.tandem
            || window.tandem_home.is_some()
            || self.remote.agent.target.as_ref() == Some(id)
            || self.remote.parked_pointer(id).is_some()
            || self.agent_saw(id)
    }

    /// Whether a window an agent uses is on the workspace a display shows.
    pub(crate) fn agent_works_on(&self, output: u32) -> bool {
        self.windows.stack.iter().any(|window| {
            window.visible()
                && self.agent_uses(window)
                && self.window_output(window) == Some(output)
        })
    }

    pub(crate) fn return_handoffs(&mut self) {
        self.workspaces.agent_scopes.clear();
        let returned: Vec<_> = self
            .windows
            .stack
            .iter_mut()
            .filter_map(|w| Some((w.surface.clone(), w.tandem_home.take()?)))
            .collect();
        for (id, home) in &returned {
            self.move_family(id, *home);
        }
        if !returned.is_empty() {
            self.sync_workspaces()
        }
        for (id, _) in returned {
            self.sync_fullscreen_workspace(&id);
            self.window_state_changed(&id)
        }
    }
}
