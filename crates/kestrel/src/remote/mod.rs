mod connection;
mod devices;
mod inject;

use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;

use kestrel_protocols::remote_input::server::kestrel_remote_input_session_v1::{
    Devices, KestrelRemoteInputSessionV1,
};
use reis::request::EisRequest;
use wayland_server::Resource;

pub(crate) use inject::Injected;

use crate::backend::Event;
use crate::capture::Source;
use crate::remote::connection::Connection;
use crate::state::State;

#[derive(Default)]
pub(crate) struct Remote {
    sessions: Vec<Session>,
    connections: Vec<Connection>,
    queued: Vec<Injected>,
}

struct Session {
    resource: KestrelRemoteInputSessionV1,
    aims: Vec<Aim>,
}

#[derive(Clone, PartialEq)]
pub(crate) struct Aim {
    pub(crate) source: Source,
    pub(crate) mapping: String,
}

impl State {
    pub(crate) fn start_remote(&mut self, resource: KestrelRemoteInputSessionV1) {
        self.remote.sessions.push(Session {
            resource,
            aims: Vec::new(),
        });
    }

    pub(crate) fn aim_remote(
        &mut self,
        resource: &KestrelRemoteInputSessionV1,
        source: Source,
        mapping: String,
    ) {
        let Some(session) = self
            .remote
            .sessions
            .iter_mut()
            .find(|session| session.resource == *resource)
        else {
            return;
        };
        session.aims.push(Aim { source, mapping });
        self.update_remote_devices();
    }

    pub(crate) fn connect_remote(
        &mut self,
        resource: &KestrelRemoteInputSessionV1,
        socket: OwnedFd,
        devices: Devices,
    ) {
        let token = self.poller.reserve();
        let allowed = connection::allowed(devices);
        let socket = UnixStream::from(socket);
        let connection = match Connection::accept(socket, resource.id(), token, allowed) {
            Ok(connection) => connection,
            Err(error) => {
                eprintln!("kestrel: couldn't serve remote input: {error}");
                return;
            }
        };
        if let Err(error) = self.poller.watch(connection.fd(), token) {
            eprintln!("kestrel: couldn't serve remote input: {error}");
            return;
        }
        self.remote.connections.push(connection);
    }

    pub(crate) fn end_remote(&mut self, resource: &KestrelRemoteInputSessionV1) {
        self.remote
            .sessions
            .retain(|session| session.resource != *resource);
        let id = resource.id();
        let ended: Vec<u64> = self
            .remote
            .connections
            .iter()
            .filter(|connection| connection.session == id)
            .map(|connection| connection.token)
            .collect();
        for token in ended {
            let released = self.close_remote(token);
            self.remote.queued.extend(released);
        }
    }

    pub(crate) fn remote_ready(&mut self, token: u64) -> Option<Vec<Injected>> {
        let index = self
            .remote
            .connections
            .iter()
            .position(|connection| connection.token == token)?;
        let requests = match self.remote.connections[index].read() {
            Ok(requests) => requests,
            Err(error) => {
                eprintln!("kestrel: a remote input connection ended: {error}");
                return Some(self.close_remote(token));
            }
        };
        let aims = self.aims_of(index);
        let places: Vec<_> = aims
            .iter()
            .map(|aim| self.source_place(&aim.source))
            .collect();
        let time = self.now();
        let mut injected = Vec::new();
        for request in requests {
            if matches!(request, EisRequest::Disconnect) {
                injected.extend(self.close_remote(token));
                return Some(injected);
            }
            if let EisRequest::Bind(bind) = &request {
                let sizes = self.aim_sizes(&aims);
                let keymap = self.seat.keymap.as_ref();
                self.remote.connections[index].bind(bind.capabilities, &aims, &sizes, keymap);
                continue;
            }
            injected.extend(self.remote.connections[index].inject(request, &aims, &places, time));
        }
        self.remote.connections[index].flush();
        Some(injected)
    }

    pub(crate) fn inject(&mut self, event: Event) {
        self.remote.queued.push(Injected::event(event));
    }

    pub(crate) fn take_injected(&mut self) -> Vec<Injected> {
        std::mem::take(&mut self.remote.queued)
    }

    pub(crate) fn update_remote_devices(&mut self) {
        let keymap = self.seat.keymap.as_ref();
        for index in 0..self.remote.connections.len() {
            let aims = self.aims_of(index);
            let sizes = self.aim_sizes(&aims);
            let connection = &mut self.remote.connections[index];
            connection.update(&aims, &sizes, keymap);
            connection.flush();
        }
    }

    pub(crate) fn remote_keymap_changed(&mut self) {
        let Some(keymap) = self.seat.keymap.as_ref() else {
            return;
        };
        for connection in &mut self.remote.connections {
            connection.change_keymap(keymap);
            connection.flush();
        }
    }

    fn aims_of(&self, index: usize) -> Vec<Aim> {
        let session = &self.remote.connections[index].session;
        self.remote
            .sessions
            .iter()
            .find(|known| known.resource.id() == *session)
            .map(|known| known.aims.clone())
            .unwrap_or_default()
    }

    fn aim_sizes(&self, aims: &[Aim]) -> Vec<Option<(u32, u32)>> {
        aims.iter()
            .map(|aim| self.source_size(&aim.source))
            .collect()
    }

    fn close_remote(&mut self, token: u64) -> Vec<Injected> {
        let Some(index) = self
            .remote
            .connections
            .iter()
            .position(|connection| connection.token == token)
        else {
            return Vec::new();
        };
        let connection = self.remote.connections.swap_remove(index);
        let _ = self.poller.unwatch(connection.fd());
        connection.close()
    }
}
