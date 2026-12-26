mod drag;
mod incoming;
mod outgoing;
mod targets;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use x11rb::CURRENT_TIME;
use x11rb::connection::Connection;
use x11rb::protocol::xfixes::SelectionNotifyEvent as OwnerEvent;
use x11rb::protocol::xproto::{ConnectionExt, PropertyNotifyEvent};
use x11rb::rust_connection::RustConnection;

use crate::Error;
use crate::seat::Selection;
use crate::state::State;
use crate::xwayland::wm::atoms::Atoms;
use crate::xwayland::wm::{HolderSearch, Wm};
use drag::Drags;
use incoming::Incoming;
use outgoing::Outgoing;

const NONE: u32 = 0;
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(15);

pub(crate) struct Selections {
    owned: bool,
    generation: u64,
    offered: Vec<(String, u32)>,
    properties: HashMap<(u32, u32), u32>,
    incoming: HashMap<u32, Incoming>,
    outgoing: HashMap<u64, Outgoing>,
    drags: Drags,
    unknown_owner: Option<(OwnerEvent, HolderSearch)>,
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
            drags: Drags::open(connection, root, atoms)?,
            unknown_owner: None,
        })
    }
}

impl Wm {
    fn arm_transfers(&mut self) {
        let incoming = self.selections.incoming.values().map(|t| t.deadline);
        let outgoing = self.selections.outgoing.values().map(|t| t.deadline);
        self.transfer_timer.arm(incoming.chain(outgoing).min());
    }

    pub(crate) fn expire_transfers(&mut self) {
        self.transfer_timer.fired();
        let now = Instant::now();
        self.selections.incoming.retain(|_, t| t.deadline > now);
        let expired: Vec<Outgoing> = self
            .selections
            .outgoing
            .extract_if(|_, t| t.deadline <= now)
            .map(|(_, transfer)| transfer)
            .collect();
        for transfer in &expired {
            self.refuse(transfer);
        }
        self.arm_transfers();
    }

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
        match &self.seat.selection {
            Some(Selection::X11(_, _)) => wm.selections.owned = false,
            Some(Selection::X11Drag(_)) => {}
            None if !wm.selections.owned => {}
            _ => self.replace_x11_selection(),
        }
    }

    fn replace_x11_selection(&mut self) {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        let owned = self.seat.selection.is_some();
        wm.selections.owned = owned;
        let _ = wm.connection.set_selection_owner(
            if owned { wm.window } else { NONE },
            wm.atoms.CLIPBOARD,
            CURRENT_TIME,
        );
        let _ = wm.connection.flush();
    }

    fn refuse_x11_selection(&mut self) {
        self.forget_x11_clipboard();
        self.replace_x11_selection();
    }

    fn forget_x11_clipboard(&mut self) {
        if matches!(self.seat.selection, Some(Selection::X11(_, _))) {
            self.set_selection(None);
        }
    }

    pub(crate) fn forget_x11_selections(&mut self) {
        self.forget_x11_clipboard();
        if self.dragging_from_x11() {
            self.cancel_drag();
        }
    }

    pub(crate) fn x11_transfer_property(&mut self, event: &PropertyNotifyEvent) -> bool {
        self.x11_incoming_chunk(event) || self.x11_outgoing_chunk(event)
    }
}
