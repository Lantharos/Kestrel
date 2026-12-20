use crate::state::State;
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
        w.workspace = target;
        self.sync_fullscreen_workspace(id);
        self.sync_workspaces();
        self.window_state_changed(id);
        self.damaged = true;
    }

    pub(crate) fn return_handoffs(&mut self) {
        self.workspaces.agent_scopes.clear();
        let mut changed = Vec::new();
        for w in &mut self.windows.stack {
            if let Some(home) = w.tandem_home.take() {
                w.workspace = home;
                changed.push(w.surface.clone());
            }
        }
        if !changed.is_empty() {
            self.sync_workspaces()
        }
        for id in changed {
            self.sync_fullscreen_workspace(&id);
            self.window_state_changed(&id)
        }
    }
}
