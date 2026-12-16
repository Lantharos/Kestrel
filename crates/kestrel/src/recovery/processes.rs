use rustix::process::{Pid, PidfdFlags, pidfd_open};

use crate::poller::Poller;

#[derive(Default)]
pub(super) struct Processes(Vec<(i32, u64)>);

impl Processes {
    pub(super) fn watch(&mut self, pid: i32, poller: &mut Poller) -> bool {
        if self.0.iter().any(|(watched, _)| *watched == pid) {
            return true;
        }
        let Some(pidfd) =
            Pid::from_raw(pid).and_then(|pid| pidfd_open(pid, PidfdFlags::empty()).ok())
        else {
            return false;
        };
        match poller.own(pidfd) {
            Ok(token) => {
                self.0.push((pid, token));
                true
            }
            Err(_) => false,
        }
    }

    pub(super) fn ended(&mut self, token: u64, poller: &mut Poller) -> Option<i32> {
        let index = self.0.iter().position(|(_, watched)| *watched == token)?;
        let (pid, token) = self.0.swap_remove(index);
        poller.forget(token);
        Some(pid)
    }

    pub(super) fn forget(&mut self, pid: i32, poller: &mut Poller) {
        self.0.retain(|(watched, token)| {
            let keep = *watched != pid;
            if !keep {
                poller.forget(*token);
            }
            keep
        });
    }

    pub(super) fn forget_all(&mut self, poller: &mut Poller) {
        for (_, token) in self.0.drain(..) {
            poller.forget(token);
        }
    }
}
