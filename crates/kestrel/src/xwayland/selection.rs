use std::collections::HashMap;
use std::io::Write;
use std::os::fd::{AsFd, OwnedFd};

use rustix::io::Errno;
use rustix::pipe::PipeFlags;
use x11rb::CURRENT_TIME;
use x11rb::connection::Connection;
use x11rb::protocol::xfixes::SelectionNotifyEvent as OwnerEvent;
use x11rb::protocol::xproto::{
    AtomEnum, ConnectionExt, EventMask, PropMode, SELECTION_NOTIFY_EVENT, SelectionNotifyEvent,
    SelectionRequestEvent,
};
use x11rb::wrapper::ConnectionExt as _;

use crate::seat::Selection;
use crate::state::State;
use crate::xwayland::wm::Wm;

const NONE: u32 = 0;
const UTF8_TEXT: &str = "text/plain;charset=utf-8";
const TEXT: &str = "text/plain";
const CHUNK: usize = 64 * 1024;

#[derive(Default)]
pub(crate) struct Clipboard {
    owned: bool,
    offered: Vec<(String, u32)>,
    incoming: Vec<(u32, OwnedFd)>,
    outgoing: HashMap<u64, Outgoing>,
}

struct Outgoing {
    pipe: OwnedFd,
    data: Vec<u8>,
    request: SelectionRequestEvent,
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

    fn mime_types_of(&self, targets: &[u32]) -> Vec<(String, u32)> {
        let mut offered = Vec::new();
        for &target in targets {
            if target == self.atoms.UTF8_STRING {
                offered.push((UTF8_TEXT.to_owned(), target));
            } else if target == u32::from(AtomEnum::STRING) || target == self.atoms.TEXT {
                if !offered.iter().any(|(mime, _)| mime == TEXT) {
                    offered.push((TEXT.to_owned(), target));
                }
            } else if let Some(name) = self
                .connection
                .get_atom_name(target)
                .ok()
                .and_then(|cookie| cookie.reply().ok())
                .map(|reply| String::from_utf8_lossy(&reply.name).into_owned())
                .filter(|name| name.contains('/'))
            {
                offered.push((name, target));
            }
        }
        offered
    }

    fn target_of(&self, mime_type: &str) -> Option<u32> {
        match mime_type {
            UTF8_TEXT => Some(self.atoms.UTF8_STRING),
            TEXT => Some(AtomEnum::STRING.into()),
            _ => Some(
                self.connection
                    .intern_atom(false, mime_type.as_bytes())
                    .ok()?
                    .reply()
                    .ok()?
                    .atom,
            ),
        }
    }

    fn mime_type_for(&self, target: u32, mime_types: &[String]) -> Option<String> {
        let text = [UTF8_TEXT, TEXT];
        let wanted: Vec<String> = if target == self.atoms.UTF8_STRING
            || target == self.atoms.TEXT
            || target == u32::from(AtomEnum::STRING)
        {
            text.map(str::to_owned).to_vec()
        } else {
            let name = self.connection.get_atom_name(target).ok()?.reply().ok()?;
            vec![String::from_utf8_lossy(&name.name).into_owned()]
        };
        wanted
            .into_iter()
            .find(|mime_type| mime_types.contains(mime_type))
    }
}

impl State {
    pub(crate) fn claim_x11_selection(&mut self) {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        match self.seat.selection {
            Some(Selection::Client(_)) => {
                let _ =
                    wm.connection
                        .set_selection_owner(wm.window, wm.atoms.CLIPBOARD, CURRENT_TIME);
                wm.clipboard.owned = true;
            }
            Some(Selection::X11(_)) => wm.clipboard.owned = false,
            None if wm.clipboard.owned => {
                let _ = wm
                    .connection
                    .set_selection_owner(NONE, wm.atoms.CLIPBOARD, CURRENT_TIME);
                wm.clipboard.owned = false;
            }
            None => {}
        }
        let _ = wm.connection.flush();
    }

    pub(crate) fn receive_x11_selection(&mut self, mime_type: String, fd: OwnedFd) {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        let Some(&(_, target)) = wm
            .clipboard
            .offered
            .iter()
            .find(|(offered, _)| *offered == mime_type)
        else {
            return;
        };
        wm.clipboard.incoming.push((target, fd));
        let _ = wm.connection.convert_selection(
            wm.window,
            wm.atoms.CLIPBOARD,
            target,
            target,
            CURRENT_TIME,
        );
        let _ = wm.connection.flush();
    }

    pub(crate) fn x11_selection_owner(&mut self, event: OwnerEvent) {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        if event.selection != wm.atoms.CLIPBOARD || event.owner == wm.window {
            return;
        }
        if event.owner == NONE {
            if matches!(self.seat.selection, Some(Selection::X11(_))) {
                self.set_selection(None);
            }
            return;
        }
        wm.clipboard.owned = false;
        let targets = wm.atoms.TARGETS;
        let _ = wm.connection.convert_selection(
            wm.window,
            wm.atoms.CLIPBOARD,
            targets,
            targets,
            event.selection_timestamp,
        );
    }

    pub(crate) fn x11_selection_notify(&mut self, event: SelectionNotifyEvent) {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        let incoming = (event.target != wm.atoms.TARGETS)
            .then(|| {
                let index = wm
                    .clipboard
                    .incoming
                    .iter()
                    .position(|(target, _)| *target == event.target)?;
                Some(wm.clipboard.incoming.remove(index).1)
            })
            .flatten();
        if event.property == NONE {
            return;
        }
        let Some(reply) = wm
            .connection
            .get_property(
                true,
                wm.window,
                event.property,
                AtomEnum::ANY,
                0,
                u32::MAX / 4,
            )
            .ok()
            .and_then(|cookie| cookie.reply().ok())
        else {
            return;
        };
        if event.target != wm.atoms.TARGETS {
            if let Some(fd) = incoming.filter(|_| reply.type_ != wm.atoms.INCR) {
                std::thread::spawn(move || {
                    let _ = std::fs::File::from(fd).write_all(&reply.value);
                });
            }
            return;
        }
        let targets: Vec<u32> = reply.value32().map(Iterator::collect).unwrap_or_default();
        let offered = wm.mime_types_of(&targets);
        let mime_types = offered.iter().map(|(mime, _)| mime.clone()).collect();
        wm.clipboard.offered = offered;
        self.set_selection(Some(Selection::X11(mime_types)));
    }

    pub(crate) fn x11_selection_request(&mut self, request: SelectionRequestEvent) {
        let Some(wm) = self.xwayland.wm.as_ref() else {
            return;
        };
        let property = if request.property == NONE {
            request.target
        } else {
            request.property
        };
        let source = match &self.seat.selection {
            Some(Selection::Client(source)) if request.selection == wm.atoms.CLIPBOARD => {
                source.clone()
            }
            _ => return wm.notify(&request, NONE),
        };
        let mime_types = Selection::Client(source.clone()).mime_types();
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
                property,
                AtomEnum::ATOM,
                &targets,
            );
            return wm.notify(&request, property);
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
        let request = SelectionRequestEvent {
            property,
            ..request
        };
        if let Some(wm) = self.xwayland.wm.as_mut() {
            wm.clipboard.outgoing.insert(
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
        let Some(outgoing) = wm.clipboard.outgoing.get_mut(&token) else {
            return false;
        };
        let mut chunk = vec![0; CHUNK];
        let complete = loop {
            match rustix::io::read(&outgoing.pipe, &mut chunk) {
                Ok(0) => break true,
                Ok(read) => outgoing.data.extend_from_slice(&chunk[..read]),
                Err(Errno::AGAIN) => return true,
                Err(_) => break false,
            }
        };
        let outgoing = wm.clipboard.outgoing.remove(&token).expect("found above");
        let request = outgoing.request;
        if complete {
            let _ = wm.connection.change_property8(
                PropMode::REPLACE,
                request.requestor,
                request.property,
                request.target,
                &outgoing.data,
            );
            wm.notify(&request, request.property);
        } else {
            wm.notify(&request, NONE);
        }
        let _ = wm.connection.flush();
        true
    }
}
