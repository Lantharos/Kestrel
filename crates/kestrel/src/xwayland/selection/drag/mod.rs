mod outside;
mod over;

use wayland_server::protocol::wl_data_device_manager::DndAction;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageEvent, ConfigureWindowAux, ConnectionExt, CreateWindowAux, EventMask,
    PropMode, StackMode, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use crate::Error;
use crate::state::State;
use crate::xwayland::selection::NONE;
use crate::xwayland::wm::Wm;
use crate::xwayland::wm::atoms::Atoms;
use outside::Outside;
use over::Over;

const VERSION: u32 = 5;
const ACCEPTED: u32 = 1;
const EVERY_POSITION: u32 = 2;
const MORE_TYPES: u32 = 1;
const WHOLE_SCREEN: u16 = i16::MAX as u16;

pub(super) struct Drags {
    cover: u32,
    covering: bool,
    held: bool,
    outside: Option<Outside>,
    over: Option<Over>,
    owned: bool,
}

impl Drags {
    pub(super) fn open(
        connection: &RustConnection,
        root: u32,
        atoms: &Atoms,
    ) -> Result<Self, Error> {
        let cover = connection.generate_id()?;
        connection.create_window(
            0,
            cover,
            root,
            0,
            0,
            WHOLE_SCREEN,
            WHOLE_SCREEN,
            0,
            WindowClass::INPUT_ONLY,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new().override_redirect(1),
        )?;
        connection.change_property32(
            PropMode::REPLACE,
            cover,
            atoms.XdndAware,
            AtomEnum::ATOM,
            &[VERSION],
        )?;
        connection.change_property8(
            PropMode::REPLACE,
            cover,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            b"Kestrel",
        )?;
        Ok(Self {
            cover,
            covering: false,
            held: false,
            outside: None,
            over: None,
            owned: false,
        })
    }
}

impl Atoms {
    fn action(&self, action: DndAction) -> u32 {
        if action.contains(DndAction::Copy) {
            self.XdndActionCopy
        } else if action.contains(DndAction::Move) {
            self.XdndActionMove
        } else if action.contains(DndAction::Ask) {
            self.XdndActionAsk
        } else {
            NONE
        }
    }

    fn named_action(&self, action: u32) -> DndAction {
        if action == NONE {
            DndAction::empty()
        } else if action == self.XdndActionMove {
            DndAction::Move
        } else if action == self.XdndActionAsk {
            DndAction::Ask
        } else {
            DndAction::Copy
        }
    }
}

impl Wm {
    fn tell(&self, window: u32, message: u32, data: [u32; 5]) {
        let event = ClientMessageEvent::new(32, window, message, data);
        let _ = self
            .connection
            .send_event(false, window, EventMask::NO_EVENT, event);
        let _ = self.connection.flush();
    }

    fn atoms_in(&self, window: u32, property: u32) -> Vec<u32> {
        self.connection
            .get_property(false, window, property, AtomEnum::ATOM, 0, 1024)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .and_then(|reply| reply.value32().map(Iterator::collect))
            .unwrap_or_default()
    }

    fn cover(&mut self, covering: bool) {
        let drags = &mut self.selections.drags;
        if drags.covering == covering {
            return;
        }
        drags.covering = covering;
        let cover = drags.cover;
        let _ = if covering {
            self.connection
                .configure_window(
                    cover,
                    &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
                )
                .and_then(|_| self.connection.map_window(cover))
        } else {
            self.connection.unmap_window(cover)
        };
        let _ = self.connection.sync();
    }

    fn close_drag(&mut self, action: DndAction) {
        self.finish_outside(action);
        self.selections.drags.held = false;
        self.cover(false);
        self.leave_window();
        if std::mem::take(&mut self.selections.drags.owned) {
            let _ = self.connection.set_selection_owner(
                NONE,
                self.atoms.XdndSelection,
                x11rb::CURRENT_TIME,
            );
            let _ = self.connection.flush();
        }
    }
}

impl State {
    pub(crate) fn x11_drag_message(&mut self, message: u32, data: [u32; 5]) -> bool {
        let Some(wm) = &self.xwayland.wm else {
            return false;
        };
        let atoms = wm.atoms;
        match message {
            _ if message == atoms.XdndEnter => self.x11_drag_entered(data),
            _ if message == atoms.XdndPosition => self.x11_drag_moved(data),
            _ if message == atoms.XdndLeave => self.x11_drag_left(data[0]),
            _ if message == atoms.XdndDrop => self.x11_drag_dropped(data[0]),
            _ if message == atoms.XdndStatus => self.x11_target_answered(data),
            _ if message == atoms.XdndFinished => self.x11_target_finished(data),
            _ => return false,
        }
        true
    }

    pub(crate) fn close_x11_drag(&mut self, action: DndAction) {
        if let Some(wm) = &mut self.xwayland.wm {
            wm.close_drag(action);
        }
    }
}
