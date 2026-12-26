use std::io::Write;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::time::Instant;

use x11rb::CURRENT_TIME;
use x11rb::connection::Connection;
use x11rb::protocol::xfixes::SelectionNotifyEvent as OwnerEvent;
use x11rb::protocol::xproto::{
    AtomEnum, ConnectionExt, GetPropertyReply, Property, PropertyNotifyEvent, SelectionNotifyEvent,
};

use crate::Error;
use crate::seat::Selection;
use crate::state::State;
use crate::trust::{Sandbox, Trust};
use crate::windows::Shell;
use crate::xwayland::OWNER;
use crate::xwayland::selection::{NONE, TRANSFER_TIMEOUT};
use crate::xwayland::wm::{HolderSearch, Wm};

const MAX_READERS: usize = 8;

pub(super) struct Incoming {
    selection: u32,
    received: Vec<Arc<Vec<u8>>>,
    writers: Vec<Sender<Arc<Vec<u8>>>>,
    incremental: bool,
    pub(super) deadline: Instant,
}

impl Incoming {
    fn new(selection: u32, fd: OwnedFd) -> Self {
        let mut incoming = Self {
            selection,
            received: Vec::new(),
            writers: Vec::new(),
            incremental: false,
            deadline: Instant::now() + TRANSFER_TIMEOUT,
        };
        incoming.add_reader(fd);
        incoming
    }

    fn add_reader(&mut self, fd: OwnedFd) {
        let (chunks, received) = mpsc::channel::<Arc<Vec<u8>>>();
        let writer = std::thread::Builder::new()
            .name("kestrel-paste".into())
            .spawn(move || {
                let mut file = std::fs::File::from(fd);
                for chunk in received {
                    if file.write_all(&chunk).is_err() {
                        break;
                    }
                }
            });
        if writer.is_ok()
            && self
                .received
                .iter()
                .all(|chunk| chunks.send(chunk.clone()).is_ok())
        {
            self.writers.push(chunks);
        }
    }

    fn write(&mut self, chunk: Vec<u8>) {
        let chunk = Arc::new(chunk);
        self.writers
            .retain(|writer| writer.send(chunk.clone()).is_ok());
        self.received.push(chunk);
    }
}

impl Wm {
    pub(super) fn request(&mut self, selection: u32, target: u32, fd: OwnedFd) {
        let Some(property) = self.property_for(selection, target) else {
            return;
        };
        if let Some(incoming) = self.selections.incoming.get_mut(&property) {
            if incoming.writers.len() < MAX_READERS {
                incoming.add_reader(fd);
            }
            return;
        }
        self.selections
            .incoming
            .insert(property, Incoming::new(selection, fd));
        self.arm_transfers();
        let _ = self.connection.convert_selection(
            self.window,
            selection,
            target,
            property,
            CURRENT_TIME,
        );
        let _ = self.connection.flush();
    }

    fn take_property(&self, property: u32) -> Option<GetPropertyReply> {
        self.connection
            .get_property(true, self.window, property, AtomEnum::ANY, 0, u32::MAX / 4)
            .ok()?
            .reply()
            .ok()
    }
}

impl State {
    pub(crate) fn receive_x11_selection(&mut self, mime_type: String, fd: OwnedFd) {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        let Some(&(_, target)) = wm
            .selections
            .offered
            .iter()
            .find(|(offered, _)| *offered == mime_type)
        else {
            return;
        };
        wm.request(wm.atoms.CLIPBOARD, target, fd);
    }

    pub(crate) fn x11_selection_owner(&mut self, event: OwnerEvent) {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        if event.selection == wm.atoms.XdndSelection {
            return self.x11_drag_owner(event.owner);
        }
        if event.selection != wm.atoms.CLIPBOARD {
            return;
        };
        wm.selections.generation = wm.selections.generation.wrapping_add(1);
        wm.selections
            .incoming
            .retain(|_, incoming| incoming.selection != event.selection);
        wm.arm_transfers();
        wm.selections.offered.clear();
        wm.selections.unknown_owner = None;
        wm.selections.owned = event.owner == wm.window;
        if wm.selections.owned {
            return;
        }
        if event.owner == NONE {
            self.forget_x11_clipboard();
            self.claim_x11_selection();
            return;
        }
        let sandbox = wm
            .process_of(event.owner)
            .map(|process| process.sandbox.clone())
            .filter(|sandbox| *sandbox != Sandbox::unknown())
            .or_else(|| (self.lock.locked || self.x11_has_focus()).then(Sandbox::unknown));
        match sandbox {
            Some(sandbox) => self.x11_owner_known(event, sandbox),
            None => self.look_for_x11_owner(event),
        }
    }

    fn look_for_x11_owner(&mut self, event: OwnerEvent) {
        let (Some(wm), Some(process)) = (&mut self.xwayland.wm, &self.xwayland.process) else {
            return;
        };
        let search = wm
            .client_pid(wm.client_of(event.owner))
            .ok_or_else(|| "its process is unknown".into())
            .and_then(|connected| {
                let search = HolderSearch::start(process.exited.try_clone()?, connected)?;
                self.poller.watch(&search.ready, OWNER)?;
                Ok::<_, Error>(search)
            });
        match search {
            Ok(search) => wm.selections.unknown_owner = Some((event, search)),
            Err(error) => {
                eprintln!("kestrel: an X11 program can't copy: {error}");
                self.refuse_x11_selection();
            }
        }
    }

    pub(crate) fn x11_owner_found(&mut self) {
        if let Some(wm) = &mut self.xwayland.wm
            && let Some((event, search)) = &wm.selections.unknown_owner
            && let Some(sandbox) = search.found()
        {
            let event = *event;
            wm.selections.unknown_owner = None;
            self.x11_owner_known(event, sandbox);
        }
    }

    fn x11_has_focus(&self) -> bool {
        self.windows
            .focused
            .as_ref()
            .and_then(|focused| self.windows.window(focused))
            .is_some_and(|window| matches!(window.shell, Shell::X11(_)))
    }

    fn x11_owner_known(&mut self, event: OwnerEvent, sandbox: Sandbox) {
        let shares = self.x11_has_focus()
            || Trust::of_sandbox(sandbox, &self.permitted).may_share_clipboard(&self.permitted);
        if self.lock.locked || !shares {
            return self.refuse_x11_selection();
        }
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        let targets = wm.atoms.TARGETS;
        let Some(property) = wm.property_for(event.selection, targets) else {
            return;
        };
        let _ = wm.connection.convert_selection(
            wm.window,
            event.selection,
            targets,
            property,
            event.selection_timestamp,
        );
    }

    pub(crate) fn x11_selection_notify(&mut self, event: SelectionNotifyEvent) {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        if ![wm.atoms.CLIPBOARD, wm.atoms.XdndSelection].contains(&event.selection) {
            return;
        };
        let Some(property) = wm.property_for(event.selection, event.target) else {
            return;
        };
        let reply = (event.property != NONE)
            .then(|| wm.take_property(event.property))
            .flatten();
        let Some(reply) = reply else {
            wm.selections.incoming.remove(&property);
            wm.arm_transfers();
            return;
        };
        if event.target == wm.atoms.TARGETS {
            let targets: Vec<u32> = reply.value32().map(Iterator::collect).unwrap_or_default();
            let offered = wm.mime_types_of(&targets);
            let mime_types = offered.iter().map(|(mime, _)| mime.clone()).collect();
            let generation = wm.selections.generation;
            wm.selections.offered = offered;
            self.set_selection(Some(Selection::X11(generation, mime_types)));
        } else if reply.type_ == wm.atoms.INCR {
            if let Some(incoming) = wm.selections.incoming.get_mut(&property) {
                incoming.incremental = true;
                incoming.deadline = Instant::now() + TRANSFER_TIMEOUT;
            }
        } else if let Some(mut incoming) = wm.selections.incoming.remove(&property) {
            incoming.write(reply.value);
            wm.arm_transfers();
        }
    }

    pub(super) fn x11_incoming_chunk(&mut self, event: &PropertyNotifyEvent) -> bool {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return false;
        };
        let incremental = event.window == wm.window
            && event.state == Property::NEW_VALUE
            && wm
                .selections
                .incoming
                .get(&event.atom)
                .is_some_and(|incoming| incoming.incremental);
        if !incremental {
            return false;
        }
        let chunk = wm
            .take_property(event.atom)
            .map(|reply| reply.value)
            .unwrap_or_default();
        if chunk.is_empty() {
            wm.selections.incoming.remove(&event.atom);
            wm.arm_transfers();
        } else if let Some(incoming) = wm.selections.incoming.get_mut(&event.atom) {
            incoming.deadline = Instant::now() + TRANSFER_TIMEOUT;
            incoming.write(chunk);
        }
        true
    }
}
