mod drag;
mod incoming;
mod outgoing;
mod targets;

use std::collections::HashMap;

use x11rb::CURRENT_TIME;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt, PropertyNotifyEvent};
use x11rb::rust_connection::RustConnection;

use crate::Error;
use crate::seat::Selection;
use crate::state::State;
use crate::xwayland::wm::Wm;
use crate::xwayland::wm::atoms::Atoms;
use drag::Drags;
use incoming::Incoming;
use outgoing::{Incremental, Outgoing};

const NONE: u32 = 0;

pub(crate) struct Selections {
    owned: bool,
    generation: u64,
    offered: Vec<(String, u32)>,
    properties: HashMap<(u32, u32), u32>,
    incoming: HashMap<u32, Incoming>,
    outgoing: HashMap<u64, Outgoing>,
    incremental: Vec<Incremental>,
    drags: Drags,
}

impl Selections {
    pub(crate) fn open(
        connection: &RustConnection,
        root: u32,
        atoms: &Atoms,
    ) -> Result<Self, Error> {
        Ok(Self {
            owned: false,
            generation: 0,
            offered: Vec::new(),
            properties: HashMap::new(),
            incoming: HashMap::new(),
            outgoing: HashMap::new(),
            incremental: Vec::new(),
            drags: Drags::open(connection, root, atoms)?,
        })
    }
}

impl Wm {
    fn property_for(&mut self, selection: u32, target: u32) -> Option<u32> {
        if let Some(&property) = self.selections.properties.get(&(selection, target)) {
            return Some(property);
        }
        let name = format!("_KESTREL_SELECTION_{selection}_{target}");
        let property = self
            .connection
            .intern_atom(false, name.as_bytes())
            .ok()?
            .reply()
            .ok()?
            .atom;
        self.selections
            .properties
            .insert((selection, target), property);
        Some(property)
    }
}

impl State {
    pub(crate) fn claim_x11_selection(&mut self) {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        let atom = wm.atoms.CLIPBOARD;
        let bridge = &mut wm.selections;
        let owner = match &self.seat.selection {
            Some(Selection::Client(_) | Selection::Control(_) | Selection::Saved(_)) => {
                Some(wm.window)
            }
            Some(Selection::X11(_, _)) => {
                bridge.owned = false;
                None
            }
            None if bridge.owned => Some(NONE),
            Some(Selection::X11Drag(_)) | None => None,
        };
        if let Some(owner) = owner {
            bridge.owned = owner != NONE;
            let _ = wm.connection.set_selection_owner(owner, atom, CURRENT_TIME);
            let _ = wm.connection.flush();
        }
    }

    pub(crate) fn forget_x11_selections(&mut self) {
        if matches!(self.seat.selection, Some(Selection::X11(_, _))) {
            self.set_selection(None);
        }
        if self.dragging_from_x11() {
            self.cancel_drag();
        }
    }

    pub(crate) fn x11_transfer_property(&mut self, event: &PropertyNotifyEvent) -> bool {
        self.x11_incoming_chunk(event) || self.x11_outgoing_chunk(event)
    }
}
