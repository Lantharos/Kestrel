mod agent;
mod confine;
mod connection;
mod devices;
mod inject;
mod lease;
mod tandem;

use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;

use kestrel_protocols::remote_input::server::kestrel_remote_input_session_v1::{
    Devices, KestrelRemoteInputSessionV1,
};
use reis::request::EisRequest;
use wayland_server::Resource;

pub(crate) use confine::{Confined, Delivery};
pub(crate) use inject::Injected;
pub(crate) use lease::AgentUse;

use crate::backend::Event;
use crate::capture::Source;
use crate::remote::connection::Connection;
use crate::state::State;

#[derive(Default)]
pub(crate) struct Remote {
    pub(crate) agent: agent::Agent,
    takeover_held: bool,
    sessions: Vec<Session>,
    connections: Vec<Connection>,
    queued: Vec<Injected>,
}

struct Session {
    resource: KestrelRemoteInputSessionV1,
    aims: Vec<Aim>,
    confined: bool,
    parked: Option<Parked>,
    clipboard: Option<crate::seat::Selection>,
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
            confined: false,
            parked: None,
            clipboard: None,
        });
    }

    pub(crate) fn confine_remote(&mut self, resource: &KestrelRemoteInputSessionV1) {
        if let Some(session) = self
            .remote
            .sessions
            .iter_mut()
            .find(|session| session.resource == *resource)
        {
            session.confined = true;
        }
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

    pub(crate) fn retarget_remote(
        &mut self,
        resource: &KestrelRemoteInputSessionV1,
        identifier: String,
    ) {
        let Some(session) = self
            .remote
            .sessions
            .iter_mut()
            .find(|s| s.resource == *resource && s.confined)
        else {
            return;
        };
        session.parked = None;
        session.aims.clear();
        if let Some(window) = self
            .windows
            .stack
            .iter()
            .find(|w| w.listing.identifier == identifier && w.mapped && !w.tandem)
        {
            session.aims.push(Aim {
                source: Source::Window(window.surface.clone()),
                mapping: format!("window:{identifier}"),
            });
        }
        if self
            .remote
            .connections
            .iter()
            .any(|c| c.session == resource.id() && Some(c.token) == self.remote.agent.connection)
        {
            self.clear_agent();
        }
        self.update_remote_devices();
    }

    pub(crate) fn connect_remote(
        &mut self,
        resource: &KestrelRemoteInputSessionV1,
        socket: OwnedFd,
        devices: Devices,
    ) {
        if !self
            .remote
            .sessions
            .iter()
            .any(|known| known.resource == *resource)
        {
            return;
        }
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

    fn interrupt_window(&mut self, window: &wayland_server::backend::ObjectId) {
        let sessions: Vec<_> = self
            .remote
            .sessions
            .iter()
            .filter(|s| {
                s.confined
                    && s.aims
                        .iter()
                        .any(|a| matches!(&a.source, Source::Window(id) if id == window))
            })
            .map(|s| s.resource.clone())
            .collect();
        for session in sessions {
            self.end_remote(&session);
        }
    }

    pub(crate) fn end_remote(&mut self, resource: &KestrelRemoteInputSessionV1) {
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
        if let Some(index) = self
            .remote
            .sessions
            .iter()
            .position(|s| s.resource == *resource)
        {
            let session = self.remote.sessions.swap_remove(index);
            if let Some(selection) = session.clipboard {
                selection.retire();
            }
        }
    }

    pub(crate) fn remote_ready(&mut self, token: u64) -> Option<Delivery> {
        let index = self
            .remote
            .connections
            .iter()
            .position(|connection| connection.token == token)?;
        let confined = self.confined_of(index);
        let requests = match self.remote.connections[index].read() {
            Ok(requests) => requests,
            Err(error) => {
                eprintln!("kestrel: a remote input connection ended: {error}");
                return Some(Delivery::unconfined(self.close_remote(token)));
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
                return Some(Delivery { injected, confined });
            }
            if let EisRequest::Bind(bind) = &request {
                let sizes = self.aim_sizes(&aims);
                let keymap = self.seat.keymap.as_ref();
                let modifiers = self.seat.modifiers;
                self.remote.connections[index].bind(
                    bind.capabilities,
                    &aims,
                    &sizes,
                    keymap,
                    modifiers,
                );
                continue;
            }
            injected.extend(self.remote.connections[index].inject(request, &aims, &places, time));
        }
        self.remote.connections[index].flush();
        Some(Delivery { injected, confined })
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
            connection.update(&aims, &sizes, keymap, self.seat.modifiers);
            connection.flush();
        }
    }

    pub(crate) fn remote_keymap_changed(&mut self) {
        for session in &mut self.remote.sessions {
            if let Some(saved) = &mut session.parked {
                saved.keys = None;
            }
        }
        let Some(keymap) = self.seat.keymap.as_ref() else {
            return;
        };
        for connection in &mut self.remote.connections {
            connection.change_keymap(keymap, self.seat.modifiers);
            connection.flush();
        }
    }

    pub(crate) fn remote_modifiers_changed(&self) {
        for connection in &self.remote.connections {
            connection.send_modifiers(self.seat.modifiers);
            connection.flush();
        }
    }

    fn session_of(&self, index: usize) -> Option<&Session> {
        let session = &self.remote.connections[index].session;
        self.remote
            .sessions
            .iter()
            .find(|known| known.resource.id() == *session)
    }

    fn aims_of(&self, index: usize) -> Vec<Aim> {
        self.session_of(index)
            .map(|known| known.aims.clone())
            .unwrap_or_default()
    }

    fn confined_of(&self, index: usize) -> Option<Confined> {
        let session = self.session_of(index).filter(|session| session.confined)?;
        let windows = session
            .aims
            .iter()
            .map(|aim| match &aim.source {
                Source::Window(window) => Some(window.clone()),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()
            .unwrap_or_default();

        Some(Confined {
            token: self.remote.connections[index].token,
            session: session.resource.clone(),
            windows,
        })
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
        let confined = self.session_of(index).is_some_and(|s| s.confined);
        let connection = self.remote.connections.swap_remove(index);
        let _ = self.poller.unwatch(connection.fd());
        let released = connection.close();
        if confined {
            if self.remote.agent.connection == Some(token) {
                self.clear_agent();
            }
            Vec::new()
        } else {
            released
        }
    }
}

struct Parked {
    window: wayland_server::backend::ObjectId,
    position: Option<(f64, f64)>,
    keys: Option<xkbcommon::xkb::State>,
}

impl Remote {
    pub(crate) fn parked_pointer(
        &self,
        window: &wayland_server::backend::ObjectId,
    ) -> Option<(f64, f64)> {
        self.sessions
            .iter()
            .filter_map(|s| s.parked.as_ref())
            .find(|saved| saved.window == *window)?
            .position
    }
}
