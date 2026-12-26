use std::os::fd::{AsFd, OwnedFd};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::process::{Pid, PidfdFlags, pidfd_open};
use x11rb::protocol::res;

use crate::trust::Sandbox;
use crate::xwayland::wm::Wm;
use crate::xwayland::wm::holder::running_holder;

pub(crate) struct Client {
    pub(crate) inputs: u64,
    pub(crate) process: Option<ClientProcess>,
}

pub(crate) struct ClientProcess {
    pub(crate) pid: i32,
    pub(crate) pidfd: OwnedFd,
    pub(crate) sandbox: Sandbox,
}

impl ClientProcess {
    fn open(pid: i32) -> Option<Self> {
        let pidfd = pidfd_open(Pid::from_raw(pid)?, PidfdFlags::empty()).ok()?;
        let sandbox = Sandbox::of_process(pidfd.as_fd());
        runs(&pidfd).then_some(Self {
            pid,
            pidfd,
            sandbox,
        })
    }
}

fn runs(pidfd: &OwnedFd) -> bool {
    let now = Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    poll(&mut [PollFd::new(pidfd, PollFlags::IN)], Some(&now)) == Ok(0)
}

impl Wm {
    pub(crate) fn client_of(&self, window: u32) -> u32 {
        window & !self.resource_mask
    }

    pub(crate) fn inputs_of(&self, window: u32) -> Option<u64> {
        self.clients
            .get(&self.client_of(window))
            .map(|client| client.inputs)
    }

    pub(crate) fn process_of(&self, window: u32) -> Option<&ClientProcess> {
        self.clients.get(&self.client_of(window))?.process.as_ref()
    }

    pub(crate) fn sandbox_of(&self, window: u32) -> Sandbox {
        let client = self.client_of(window);
        match self.clients.get(&client) {
            Some(known) => known
                .process
                .as_ref()
                .map(|process| process.sandbox.clone()),
            None => self.client_process(client).map(|process| process.sandbox),
        }
        .unwrap_or_else(Sandbox::unknown)
    }

    pub(super) fn client_seen(&mut self, window: u32, inputs: u64) {
        let client = self.client_of(window);
        if self.clients.contains_key(&client) {
            return;
        }
        let process = self.client_process(client);
        self.clients.insert(client, Client { inputs, process });
    }

    pub(super) fn window_gone(&mut self, window: u32) {
        self.windows.remove(&window);
        let client = self.client_of(window);
        if !self.windows.keys().any(|&id| self.client_of(id) == client) {
            self.clients.remove(&client);
        }
    }

    fn client_process(&self, client: u32) -> Option<ClientProcess> {
        let connected = self.client_pid(client)?;
        ClientProcess::open(connected)
            .or_else(|| ClientProcess::open(running_holder(self.server.as_fd(), connected)?))
    }

    fn client_pid(&self, client: u32) -> Option<i32> {
        let spec = res::ClientIdSpec {
            client,
            mask: res::ClientIdMask::LOCAL_CLIENT_PID,
        };
        let reply = res::query_client_ids(&self.connection, &[spec])
            .ok()?
            .reply()
            .ok()?;
        let pid = reply.ids.first()?.value.first()?;
        i32::try_from(*pid).ok()
    }
}
