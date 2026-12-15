use std::io::Write;
use std::os::fd::OwnedFd;
use std::sync::mpsc::{self, Sender};

use x11rb::CURRENT_TIME;
use x11rb::connection::Connection;
use x11rb::protocol::xfixes::SelectionNotifyEvent as OwnerEvent;
use x11rb::protocol::xproto::{
    AtomEnum, ConnectionExt, GetPropertyReply, Property, PropertyNotifyEvent, SelectionNotifyEvent,
};

use crate::seat::{Board, Selection};
use crate::state::State;
use crate::xwayland::selection::NONE;
use crate::xwayland::wm::Wm;

pub(super) struct Incoming {
    chunks: Sender<Vec<u8>>,
    incremental: bool,
}

impl Incoming {
    fn new(fd: OwnedFd) -> Self {
        let (chunks, received) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            let mut file = std::fs::File::from(fd);
            for chunk in received {
                if file.write_all(&chunk).is_err() {
                    break;
                }
            }
        });
        Self {
            chunks,
            incremental: false,
        }
    }

    fn write(&self, chunk: Vec<u8>) {
        let _ = self.chunks.send(chunk);
    }
}

impl Wm {
    fn take_property(&self, property: u32) -> Option<GetPropertyReply> {
        self.connection
            .get_property(true, self.window, property, AtomEnum::ANY, 0, u32::MAX / 4)
            .ok()?
            .reply()
            .ok()
    }
}

impl State {
    pub(crate) fn receive_x11_selection(&mut self, board: Board, mime_type: String, fd: OwnedFd) {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        let Some(&(_, target)) = wm
            .selections
            .bridge(board)
            .offered
            .iter()
            .find(|(offered, _)| *offered == mime_type)
        else {
            return;
        };
        let selection = wm.selection_atom(board);
        let Some(property) = wm.property_for(selection, target) else {
            return;
        };
        if wm.selections.incoming.contains_key(&property) {
            return;
        }
        wm.selections.incoming.insert(property, Incoming::new(fd));
        let _ =
            wm.connection
                .convert_selection(wm.window, selection, target, property, CURRENT_TIME);
        let _ = wm.connection.flush();
    }

    pub(crate) fn x11_selection_owner(&mut self, event: OwnerEvent) {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        let Some(board) = wm.board_of(event.selection) else {
            return;
        };
        if event.owner == wm.window {
            return;
        }
        if event.owner == NONE {
            if matches!(self.seat.board(board), Some(Selection::X11(_))) {
                self.set_selection(board, None);
            }
            return;
        }
        wm.selections.bridge(board).owned = false;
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
        let Some(board) = wm.board_of(event.selection) else {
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
            return;
        };
        if event.target == wm.atoms.TARGETS {
            let targets: Vec<u32> = reply.value32().map(Iterator::collect).unwrap_or_default();
            let offered = wm.mime_types_of(&targets);
            let mime_types = offered.iter().map(|(mime, _)| mime.clone()).collect();
            wm.selections.bridge(board).offered = offered;
            self.set_selection(board, Some(Selection::X11(mime_types)));
        } else if reply.type_ == wm.atoms.INCR {
            if let Some(incoming) = wm.selections.incoming.get_mut(&property) {
                incoming.incremental = true;
            }
        } else if let Some(incoming) = wm.selections.incoming.remove(&property) {
            incoming.write(reply.value);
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
        } else if let Some(incoming) = wm.selections.incoming.get(&event.atom) {
            incoming.write(chunk);
        }
        true
    }
}
