use std::os::fd::{AsFd, OwnedFd};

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
use crate::xwayland::selection::NONE;
use crate::xwayland::wm::Wm;

const READ_CHUNK: usize = 64 * 1024;
const REQUEST_HEADROOM: usize = 1024;

pub(super) struct Outgoing {
    pipe: OwnedFd,
    data: Vec<u8>,
    request: SelectionRequestEvent,
}

pub(super) struct Incremental {
    requestor: u32,
    property: u32,
    target: u32,
    data: Vec<u8>,
    sent: usize,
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

    fn chunk_size(&self) -> usize {
        self.connection.maximum_request_bytes() - REQUEST_HEADROOM
    }

    fn deliver(&mut self, request: SelectionRequestEvent, data: Vec<u8>) {
        if data.len() <= self.chunk_size() {
            let _ = self.connection.change_property8(
                PropMode::REPLACE,
                request.requestor,
                request.property,
                request.target,
                &data,
            );
            return self.notify(&request, request.property);
        }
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
            &[u32::try_from(data.len()).unwrap_or(u32::MAX)],
        );
        self.selections.incremental.push(Incremental {
            requestor: request.requestor,
            property: request.property,
            target: request.target,
            data,
            sent: 0,
        });
        self.notify(&request, request.property);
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
        let Ok((pipe, writer)) = rustix::pipe::pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK)
        else {
            return wm.notify(&request, NONE);
        };
        source.send(mime_type, writer.as_fd());
        let token = self.poller.reserve();
        if self.poller.watch(&pipe, token).is_err() {
            return wm.notify(&request, NONE);
        }
        if let Some(wm) = self.xwayland.wm.as_mut() {
            wm.selections.outgoing.insert(
                token,
                Outgoing {
                    pipe,
                    data: Vec::new(),
                    request,
                },
            );
        }
    }

    pub(crate) fn x11_transfer(&mut self, token: u64) -> bool {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return false;
        };
        let Some(outgoing) = wm.selections.outgoing.get_mut(&token) else {
            return false;
        };
        let mut chunk = vec![0; READ_CHUNK];
        let complete = loop {
            match rustix::io::read(&outgoing.pipe, &mut chunk) {
                Ok(0) => break true,
                Ok(read) => {
                    if outgoing.data.len().saturating_add(read) > 16 * 1024 * 1024 {
                        break false;
                    }
                    outgoing.data.extend_from_slice(&chunk[..read]);
                }
                Err(Errno::AGAIN) => return true,
                Err(_) => break false,
            }
        };
        let outgoing = wm.selections.outgoing.remove(&token).expect("found above");
        if complete {
            wm.deliver(outgoing.request, outgoing.data);
        } else {
            wm.notify(&outgoing.request, NONE);
        }
        let _ = wm.connection.flush();
        true
    }

    pub(super) fn x11_outgoing_chunk(&mut self, event: &PropertyNotifyEvent) -> bool {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return false;
        };
        if event.state != Property::DELETE {
            return false;
        }
        let Some(index) = wm.selections.incremental.iter().position(|transfer| {
            transfer.requestor == event.window && transfer.property == event.atom
        }) else {
            return false;
        };
        let chunk_size = wm.chunk_size();
        let transfer = &mut wm.selections.incremental[index];
        let end = transfer.data.len().min(transfer.sent + chunk_size);
        let chunk = &transfer.data[transfer.sent..end];
        let _ = wm.connection.change_property8(
            PropMode::REPLACE,
            transfer.requestor,
            transfer.property,
            transfer.target,
            chunk,
        );
        if chunk.is_empty() {
            wm.selections.incremental.remove(index);
        } else {
            transfer.sent = end;
        }
        let _ = wm.connection.flush();
        true
    }
}
