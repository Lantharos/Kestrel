mod incoming;
mod outgoing;
mod targets;

use std::collections::HashMap;

use x11rb::CURRENT_TIME;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, PropertyNotifyEvent};

use crate::seat::{Board, Selection};
use crate::state::State;
use crate::xwayland::wm::Wm;
use incoming::Incoming;
use outgoing::{Incremental, Outgoing};

const NONE: u32 = 0;

#[derive(Default)]
pub(crate) struct Selections {
    clipboard: Bridge,
    primary: Bridge,
    properties: HashMap<(u32, u32), u32>,
    incoming: HashMap<u32, Incoming>,
    outgoing: HashMap<u64, Outgoing>,
    incremental: Vec<Incremental>,
}

#[derive(Default)]
struct Bridge {
    owned: bool,
    offered: Vec<(String, u32)>,
}

impl Selections {
    fn bridge(&mut self, board: Board) -> &mut Bridge {
        match board {
            Board::Clipboard => &mut self.clipboard,
            Board::Primary => &mut self.primary,
        }
    }
}

impl Wm {
    pub(crate) fn selection_atom(&self, board: Board) -> u32 {
        match board {
            Board::Clipboard => self.atoms.CLIPBOARD,
            Board::Primary => AtomEnum::PRIMARY.into(),
        }
    }

    fn board_of(&self, selection: u32) -> Option<Board> {
        [Board::Clipboard, Board::Primary]
            .into_iter()
            .find(|&board| self.selection_atom(board) == selection)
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
    pub(crate) fn claim_x11_selection(&mut self, board: Board) {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        let atom = wm.selection_atom(board);
        let bridge = wm.selections.bridge(board);
        let owner = match self.seat.board(board) {
            Some(Selection::Client(_) | Selection::Primary(_) | Selection::Control(_)) => {
                Some(wm.window)
            }
            Some(Selection::X11(_)) => {
                bridge.owned = false;
                None
            }
            None if bridge.owned => Some(NONE),
            None => None,
        };
        if let Some(owner) = owner {
            bridge.owned = owner != NONE;
            let _ = wm.connection.set_selection_owner(owner, atom, CURRENT_TIME);
            let _ = wm.connection.flush();
        }
    }

    pub(crate) fn forget_x11_selections(&mut self) {
        for board in [Board::Clipboard, Board::Primary] {
            if matches!(self.seat.board(board), Some(Selection::X11(_))) {
                self.set_selection(board, None);
            }
        }
    }

    pub(crate) fn x11_transfer_property(&mut self, event: &PropertyNotifyEvent) -> bool {
        self.x11_incoming_chunk(event) || self.x11_outgoing_chunk(event)
    }
}
