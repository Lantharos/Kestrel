use std::fs;
use std::time::{Duration, Instant};

use crate::state::State;

const RECENTLY_FOCUSED: Duration = Duration::from_secs(2);
const INIT: i32 = 1;

fn parent_of(pid: i32) -> Option<i32> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, after_name) = stat.rsplit_once(')')?;
    after_name.split_whitespace().nth(1)?.parse().ok()
}

fn lineage(pid: i32) -> Vec<i32> {
    let mut chain = Vec::new();
    let mut current = Some(pid);
    while let Some(pid) = current.filter(|pid| *pid > INIT && !chain.contains(pid)) {
        chain.push(pid);
        current = parent_of(pid);
    }
    chain
}

impl State {
    pub(crate) fn focus_left(&mut self, pid: Option<i32>) {
        self.activation.previous = pid.map(|pid| (pid, Instant::now()));
    }

    pub(crate) fn token_for_process(&mut self, pid: i32) -> Option<String> {
        let focused = self
            .windows
            .focused
            .as_ref()
            .and_then(|id| self.windows.window(id))
            .and_then(|window| window.pid);
        let recent = self
            .activation
            .previous
            .filter(|(_, left)| left.elapsed() < RECENTLY_FOCUSED)
            .map(|(pid, _)| pid);
        let owners: Vec<i32> = [focused, recent]
            .into_iter()
            .flatten()
            .filter(|owner| *owner > INIT)
            .collect();
        lineage(pid)
            .iter()
            .any(|ancestor| owners.contains(ancestor))
            .then(|| self.activation.make_current_token())
    }
}
