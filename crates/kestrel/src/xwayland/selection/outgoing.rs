use std::os::fd::{AsFd, OwnedFd};
use std::time::Instant;

use rustix::fs::{OFlags, fcntl_setfl};
use rustix::io::Errno;
use rustix::pipe::PipeFlags;
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ConnectionExt, EventMask, PropMode, Property,
    PropertyNotifyEvent, SELECTION_NOTIFY_EVENT, SelectionNotifyEvent, SelectionRequestEvent,
};
use x11rb::wrapper::ConnectionExt as _;

use crate::seat::Selection;
use crate::state::State;
use crate::xwayland::selection::{NONE, TRANSFER_TIMEOUT};
use crate::xwayland::wm::Wm;

const READ_CHUNK: usize = 64 * 1024;
const SEND_CHUNK: usize = 1024 * 1024;
const REQUEST_HEADROOM: usize = 1024;

pub(super) struct Outgoing {
    pipe: OwnedFd,
    data: Vec<u8>,
    request: SelectionRequestEvent,
    ended: bool,
    ready: bool,
    incremental: bool,
    asked: bool,
    pub(super) deadline: Instant,
}

impl Outgoing {
    fn new(pipe: OwnedFd, request: SelectionRequestEvent) -> Self {
        Self {
            pipe,
            data: Vec::new(),
            request,
            ended: false,
            ready: false,
            incremental: false,
            asked: true,
            deadline: Instant::now() + TRANSFER_TIMEOUT,
        }
    }

    fn fill(&mut self, limit: usize) -> Result<(), Errno> {
        while self.data.len() < limit {
            let held = self.data.len();
            self.data.resize(limit.min(held + READ_CHUNK), 0);
            let read = rustix::io::read(&self.pipe, &mut self.data[held..]);
            self.data.truncate(held + read.unwrap_or(0));
            match read {
                Ok(0) => {
                    self.ended = true;
                    break;
                }
                Ok(_) => {}
                Err(Errno::AGAIN) => return Ok(()),
                Err(error) => return Err(error),
            }
        }
        self.ready = true;
        Ok(())
    }
}

impl Wm {
    fn notify(&self, request: &SelectionRequestEvent, property: u32) {
        let event = SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: request.time,
            requestor: request.requestor,
            selection: request.selection,
            target: request.target,
            property,
        };
        let _ = self
            .connection
            .send_event(false, request.requestor, EventMask::NO_EVENT, event);
    }

    pub(super) fn refuse(&self, transfer: &Outgoing) {
        if !transfer.incremental {
            self.notify(&transfer.request, NONE);
        }
        let _ = self.connection.flush();
    }

    fn chunk_size(&self) -> usize {
        SEND_CHUNK.min(self.connection.maximum_request_bytes() - REQUEST_HEADROOM)
    }

    fn announce_increments(&self, request: &SelectionRequestEvent, least: usize) {
        let mask = self
            .connection
            .get_window_attributes(request.requestor)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .map_or(EventMask::NO_EVENT, |attributes| attributes.your_event_mask);
        let _ = self.connection.change_window_attributes(
            request.requestor,
            &ChangeWindowAttributesAux::new().event_mask(mask | EventMask::PROPERTY_CHANGE),
        );
        let _ = self.connection.change_property32(
            PropMode::REPLACE,
            request.requestor,
            request.property,
            self.atoms.INCR,
            &[u32::try_from(least).unwrap_or(u32::MAX)],
        );
        self.notify(request, request.property);
    }

    fn deliver(&self, transfer: &mut Outgoing) -> bool {
        let request = transfer.request;
        transfer.asked = false;
        if !transfer.incremental && !transfer.ended {
            self.announce_increments(&request, transfer.data.len());
            transfer.incremental = true;
            return true;
        }
        let _ = self.connection.change_property8(
            PropMode::REPLACE,
            request.requestor,
            request.property,
            request.target,
            &transfer.data,
        );
        if !transfer.incremental {
            self.notify(&request, request.property);
            return false;
        }
        let last = transfer.data.is_empty();
        transfer.data.clear();
        transfer.ready = transfer.ended;
        !last
    }
}

impl State {
    pub(crate) fn x11_selection_request(&mut self, request: SelectionRequestEvent) {
        let Some(wm) = self.xwayland.wm.as_ref() else {
            return;
        };
        let request = SelectionRequestEvent {
            property: if request.property == NONE {
                request.target
            } else {
                request.property
            },
            ..request
        };
        let x11_focused = !self.lock.locked
            && self
                .windows
                .focused
                .as_ref()
                .and_then(|focused| self.windows.window(focused))
                .is_some_and(|window| matches!(window.shell, crate::windows::Shell::X11(_)));
        let offered = if request.selection == wm.atoms.XdndSelection {
            self.dragged_over_x11()
        } else if request.selection == wm.atoms.CLIPBOARD && x11_focused {
            self.seat.selection.clone()
        } else {
            None
        };
        let source = match offered {
            Some(source @ (Selection::Client(_) | Selection::Control(_) | Selection::Saved(_))) => {
                source
            }
            _ => return wm.notify(&request, NONE),
        };
        let mime_types = source.mime_types();
        if request.target == wm.atoms.TARGETS {
            let mut targets = vec![wm.atoms.TARGETS];
            targets.extend(
                mime_types
                    .iter()
                    .filter_map(|mime_type| wm.target_of(mime_type)),
            );
            let _ = wm.connection.change_property32(
                PropMode::REPLACE,
                request.requestor,
                request.property,
                AtomEnum::ATOM,
                &targets,
            );
            return wm.notify(&request, request.property);
        }
        let Some(mime_type) = wm.mime_type_for(request.target, &mime_types) else {
            return wm.notify(&request, NONE);
        };
        let Ok((pipe, writer)) = rustix::pipe::pipe_with(PipeFlags::CLOEXEC) else {
            return wm.notify(&request, NONE);
        };
        if fcntl_setfl(&pipe, OFlags::NONBLOCK).is_err() {
            return wm.notify(&request, NONE);
        }
        source.send(mime_type, writer.as_fd());
        let token = self.poller.reserve();
        if self.poller.watch(&pipe, token).is_err() {
            return wm.notify(&request, NONE);
        }
        if let Some(wm) = self.xwayland.wm.as_mut() {
            wm.selections
                .outgoing
                .insert(token, Outgoing::new(pipe, request));
            wm.arm_transfers();
        }
    }

    pub(crate) fn x11_transfer(&mut self, token: u64) -> bool {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return false;
        };
        let limit = wm.chunk_size();
        let Some(transfer) = wm.selections.outgoing.get_mut(&token) else {
            return false;
        };
        transfer.deadline = Instant::now() + TRANSFER_TIMEOUT;
        if transfer.fill(limit).is_err() {
            let transfer = wm.selections.outgoing.remove(&token).expect("found above");
            wm.refuse(&transfer);
            wm.arm_transfers();
        } else if transfer.ready {
            let _ = self.poller.unwatch(&transfer.pipe);
            self.continue_x11_transfer(token);
        }
        true
    }

    fn continue_x11_transfer(&mut self, token: u64) {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        let outgoing = &mut wm.selections.outgoing;
        if !outgoing
            .get(&token)
            .is_some_and(|transfer| transfer.ready && transfer.asked)
        {
            return;
        }
        let mut transfer = outgoing.remove(&token).expect("found above");
        if wm.deliver(&mut transfer) {
            if !transfer.ready {
                let _ = self.poller.watch(&transfer.pipe, token);
            }
            wm.selections.outgoing.insert(token, transfer);
        }
        wm.arm_transfers();
        let _ = wm.connection.flush();
    }

    pub(super) fn x11_outgoing_chunk(&mut self, event: &PropertyNotifyEvent) -> bool {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return false;
        };
        if event.state != Property::DELETE {
            return false;
        }
        let taken = wm.selections.outgoing.iter_mut().find(|(_, transfer)| {
            transfer.incremental
                && transfer.request.requestor == event.window
                && transfer.request.property == event.atom
        });
        let Some((&token, transfer)) = taken else {
            return false;
        };
        transfer.asked = true;
        transfer.deadline = Instant::now() + TRANSFER_TIMEOUT;
        self.continue_x11_transfer(token);
        true
    }
}
