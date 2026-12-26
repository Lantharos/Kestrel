pub(crate) mod atoms;
mod client;
mod events;
mod holder;
mod sync;
mod window;

use std::collections::{HashMap, HashSet};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;

use rustix::process::{Signal, pidfd_send_signal};
use x11rb::CURRENT_TIME;
use x11rb::connection::Connection;
use x11rb::protocol::composite::{self, Redirect};
use x11rb::protocol::xfixes::{self, SelectionEventMask};
use x11rb::protocol::xkb;
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ConfigureNotifyEvent,
    ConfigureWindowAux, ConnectionExt, CreateWindowAux, EventMask, InputFocus, PropMode, StackMode,
    WindowClass,
};
use x11rb::rust_connection::{DefaultStream, RustConnection};
use x11rb::wrapper::ConnectionExt as _;

pub(crate) use client::Client;
pub(crate) use window::{Wants, X11Window};

use crate::Error;
use crate::rect::Rect;
use crate::xwayland::selection::Selections;
use crate::xwayland::settings::Published;
use atoms::Atoms;

const NONE: u32 = 0;
pub(crate) const NORMAL_STATE: u32 = 1;
pub(crate) const ICONIC_STATE: u32 = 3;
const WITHDRAWN_STATE: u32 = 0;

pub(crate) struct Wm {
    server: OwnedFd,
    pub(crate) connection: RustConnection,
    pub(crate) atoms: Atoms,
    pub(crate) root: u32,
    pub(crate) window: u32,
    pub(crate) settings_window: u32,
    pub(crate) resource_mask: u32,
    pub(crate) upscaled: HashSet<u32>,
    pub(crate) clients: HashMap<u32, Client>,
    pub(crate) windows: HashMap<u32, X11Window>,
    pub(crate) focus: Option<u32>,
    pub(crate) focused_since: u64,
    pub(crate) focus_strayed: bool,
    pub(crate) stack: Vec<u32>,
    pub(crate) selections: Selections,
    pub(crate) transfer_timer: crate::timer::Timer,
    pub(crate) settings: Published,
    pub(crate) root_cursor: Option<(String, i32)>,
}

fn hidden_window(connection: &RustConnection, root: u32) -> Result<u32, Error> {
    let window = connection.generate_id()?;
    connection.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        window,
        root,
        -1,
        -1,
        1,
        1,
        0,
        WindowClass::INPUT_OUTPUT,
        x11rb::COPY_FROM_PARENT,
        &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
    )?;
    Ok(window)
}

impl Wm {
    pub(crate) fn connect(server: OwnedFd, stream: UnixStream) -> Result<Self, Error> {
        let (stream, _) = DefaultStream::from_unix_stream(stream)?;
        let connection = RustConnection::connect_to_stream(stream, 0)?;
        let root = connection.setup().roots[0].root;
        let resource_mask = connection.setup().resource_id_mask;
        let atoms = Atoms::new(&connection)?.reply()?;
        let selections = Selections::open(&connection, root, &atoms)?;
        connection
            .change_window_attributes(
                root,
                &ChangeWindowAttributesAux::new().event_mask(
                    EventMask::SUBSTRUCTURE_REDIRECT
                        | EventMask::SUBSTRUCTURE_NOTIFY
                        | EventMask::PROPERTY_CHANGE
                        | EventMask::FOCUS_CHANGE,
                ),
            )?
            .check()?;
        composite::redirect_subwindows(&connection, root, Redirect::MANUAL)?;
        let window = hidden_window(&connection, root)?;
        let settings_window = hidden_window(&connection, root)?;
        for owner in [window, root] {
            connection.change_property32(
                PropMode::REPLACE,
                owner,
                atoms._NET_SUPPORTING_WM_CHECK,
                AtomEnum::WINDOW,
                &[window],
            )?;
        }
        connection.change_property8(
            PropMode::REPLACE,
            window,
            atoms._NET_WM_NAME,
            atoms.UTF8_STRING,
            b"Kestrel",
        )?;
        connection.change_property32(
            PropMode::REPLACE,
            root,
            atoms._NET_SUPPORTED,
            AtomEnum::ATOM,
            &[
                atoms._NET_ACTIVE_WINDOW,
                atoms._NET_CLIENT_LIST,
                atoms._NET_WM_NAME,
                atoms._NET_WM_PING,
                atoms._GTK_EDGE_CONSTRAINTS,
                atoms._NET_WM_STATE,
                atoms._NET_WM_STATE_MAXIMIZED_VERT,
                atoms._NET_WM_STATE_MAXIMIZED_HORZ,
                atoms._NET_WM_STATE_FULLSCREEN,
                atoms._NET_WM_STATE_HIDDEN,
                atoms._NET_WM_STATE_FOCUSED,
                atoms._NET_WM_STATE_MODAL,
                atoms._NET_WM_STATE_ABOVE,
                atoms._NET_WM_STATE_DEMANDS_ATTENTION,
                atoms._NET_WM_MOVERESIZE,
            ],
        )?;
        for selection in [atoms.WM_S0, atoms._NET_WM_CM_S0] {
            connection.set_selection_owner(window, selection, CURRENT_TIME)?;
        }
        connection.set_selection_owner(settings_window, atoms._XSETTINGS_S0, CURRENT_TIME)?;
        connection.send_event(
            false,
            root,
            EventMask::STRUCTURE_NOTIFY,
            ClientMessageEvent::new(
                32,
                root,
                atoms.MANAGER,
                [CURRENT_TIME, atoms._XSETTINGS_S0, settings_window, 0, 0],
            ),
        )?;
        xfixes::query_version(&connection, 5, 0)?.reply()?;
        xkb::use_extension(&connection, 1, 0)?.reply()?;
        xkb::select_events(
            &connection,
            xkb::ID::USE_CORE_KBD.into(),
            xkb::EventType::from(0u16),
            xkb::EventType::BELL_NOTIFY,
            xkb::MapPart::from(0u16),
            xkb::MapPart::from(0u16),
            &xkb::SelectEventsAux::new(),
        )?;

        for selection in [atoms.CLIPBOARD, atoms.XdndSelection] {
            xfixes::select_selection_input(
                &connection,
                window,
                selection,
                SelectionEventMask::SET_SELECTION_OWNER
                    | SelectionEventMask::SELECTION_WINDOW_DESTROY
                    | SelectionEventMask::SELECTION_CLIENT_CLOSE,
            )?;
        }
        connection.flush()?;
        Ok(Self {
            server,
            connection,
            atoms,
            root,
            window,
            settings_window,
            resource_mask,
            upscaled: HashSet::new(),
            clients: HashMap::new(),
            windows: HashMap::new(),
            focus: None,
            focused_since: 0,
            focus_strayed: false,
            stack: Vec::new(),
            selections,
            transfer_timer: crate::timer::Timer::new()?,
            settings: Published::default(),
            root_cursor: None,
        })
    }

    pub(crate) fn configure(&mut self, id: u32, rect: Rect) {
        let _ = self.connection.configure_window(
            id,
            &ConfigureWindowAux::new()
                .x(rect.x0)
                .y(rect.y0)
                .width(rect.width().max(1) as u32)
                .height(rect.height().max(1) as u32)
                .border_width(0),
        );
        if let Some(window) = self.windows.get_mut(&id) {
            window.geometry = rect;
        }
    }

    pub(crate) fn confirm_geometry(&self, id: u32) {
        let Some(window) = self.windows.get(&id) else {
            return;
        };
        let rect = window.geometry;
        let event = ConfigureNotifyEvent {
            response_type: x11rb::protocol::xproto::CONFIGURE_NOTIFY_EVENT,
            sequence: 0,
            event: id,
            window: id,
            above_sibling: NONE,
            x: rect.x0 as i16,
            y: rect.y0 as i16,
            width: rect.width().max(1) as u16,
            height: rect.height().max(1) as u16,
            border_width: 0,
            override_redirect: false,
        };
        let _ = self
            .connection
            .send_event(false, id, EventMask::STRUCTURE_NOTIFY, event);
    }

    pub(crate) fn set_wm_state(&self, id: u32, state: u32) {
        let _ = self.connection.change_property32(
            PropMode::REPLACE,
            id,
            self.atoms.WM_STATE,
            self.atoms.WM_STATE,
            &[state, NONE],
        );
    }

    pub(crate) fn set_edges(&mut self, id: u32, edges: u32) -> bool {
        let Some(window) = self.windows.get_mut(&id) else {
            return false;
        };
        if window.edges == Some(edges) {
            return false;
        }
        let _ = self.connection.change_property32(
            PropMode::REPLACE,
            id,
            self.atoms._GTK_EDGE_CONSTRAINTS,
            AtomEnum::CARDINAL,
            &[edges],
        );
        window.edges = Some(edges);
        true
    }
    pub(crate) fn set_net_state(&mut self, id: u32, states: &[u32]) -> bool {
        let Some(window) = self.windows.get_mut(&id) else {
            return false;
        };
        if window.net_state.as_slice() == states {
            return false;
        }
        let _ = self.connection.change_property32(
            PropMode::REPLACE,
            id,
            self.atoms._NET_WM_STATE,
            AtomEnum::ATOM,
            states,
        );
        let iconic = states.contains(&self.atoms._NET_WM_STATE_HIDDEN);
        window.net_state.clear();
        window.net_state.extend_from_slice(states);
        self.set_wm_state(id, if iconic { ICONIC_STATE } else { NORMAL_STATE });
        true
    }

    pub(crate) fn set_focus(&mut self, focus: Option<u32>) {
        self.focus = focus;
        self.focus_strayed = false;
        if let Ok(cookie) = self.connection.change_property32(
            PropMode::REPLACE,
            self.root,
            self.atoms._NET_ACTIVE_WINDOW,
            AtomEnum::WINDOW,
            &[focus.unwrap_or(NONE)],
        ) {
            self.focused_since = cookie.sequence_number();
        }
        let properties = focus.and_then(|id| Some((id, &self.windows.get(&id)?.properties)));
        match properties {
            Some((id, properties)) => {
                if properties.input || !properties.take_focus {
                    let _ =
                        self.connection
                            .set_input_focus(InputFocus::POINTER_ROOT, id, CURRENT_TIME);
                }
                if properties.take_focus {
                    self.send_protocol(id, self.atoms.WM_TAKE_FOCUS);
                }
            }
            None => {
                let _ =
                    self.connection
                        .set_input_focus(InputFocus::POINTER_ROOT, NONE, CURRENT_TIME);
            }
        }
    }

    pub(crate) fn restack(&mut self, stack: Vec<u32>) {
        for pair in stack.windows(2) {
            let _ = self.connection.configure_window(
                pair[1],
                &ConfigureWindowAux::new()
                    .sibling(pair[0])
                    .stack_mode(StackMode::ABOVE),
            );
        }
        let _ = self.connection.change_property32(
            PropMode::REPLACE,
            self.root,
            self.atoms._NET_CLIENT_LIST,
            AtomEnum::WINDOW,
            &stack,
        );
        self.stack = stack;
    }

    pub(crate) fn close(&self, id: u32) {
        match self.windows.get(&id) {
            Some(window) if window.properties.delete => {
                self.send_protocol(id, self.atoms.WM_DELETE_WINDOW);
            }
            Some(_) => {
                let _ = self.connection.kill_client(id);
            }
            None => {}
        }
        let _ = self.connection.flush();
    }

    pub(crate) fn ping(&self, id: u32, serial: u32) -> bool {
        if !self
            .windows
            .get(&id)
            .is_some_and(|window| window.properties.ping)
        {
            return false;
        }
        let event = ClientMessageEvent::new(
            32,
            id,
            self.atoms.WM_PROTOCOLS,
            [self.atoms._NET_WM_PING, serial, id, 0, 0],
        );
        let _ = self
            .connection
            .send_event(false, id, EventMask::NO_EVENT, event);
        let _ = self.connection.flush();
        true
    }

    pub(crate) fn force_quit(&self, id: u32) {
        let killed = self
            .process_of(id)
            .is_some_and(|process| pidfd_send_signal(&process.pidfd, Signal::KILL).is_ok());
        if !killed {
            let _ = self.connection.kill_client(id);
            let _ = self.connection.flush();
        }
    }

    pub(crate) fn withdraw(&self, id: u32) {
        self.set_wm_state(id, WITHDRAWN_STATE);
    }

    fn send_protocol(&self, id: u32, protocol: u32) {
        let event = ClientMessageEvent::new(
            32,
            id,
            self.atoms.WM_PROTOCOLS,
            [protocol, CURRENT_TIME, 0, 0, 0],
        );
        let _ = self
            .connection
            .send_event(false, id, EventMask::NO_EVENT, event);
    }
}
