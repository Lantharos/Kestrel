use wayland_server::backend::ObjectId;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ConfigWindow, ConfigureNotifyEvent,
    ConfigureRequestEvent, ConnectionExt, EventMask, FocusInEvent, NotifyDetail, NotifyMode,
    ReparentNotifyEvent,
};

use crate::rect::Rect;
use crate::state::State;
use crate::windows::{EDGE_BOTTOM, EDGE_LEFT, EDGE_RIGHT, EDGE_TOP, Shell, Window};
use crate::xwayland::wm::{ICONIC_STATE, NORMAL_STATE, Wants, X11Window};

const STATE_REMOVE: u32 = 0;
const STATE_ADD: u32 = 1;
const MOVE: u32 = 8;
const CANCEL: u32 = 11;
const RESIZE_EDGES: [u32; 8] = [
    EDGE_TOP | EDGE_LEFT,
    EDGE_TOP,
    EDGE_TOP | EDGE_RIGHT,
    EDGE_RIGHT,
    EDGE_BOTTOM | EDGE_RIGHT,
    EDGE_BOTTOM,
    EDGE_BOTTOM | EDGE_LEFT,
    EDGE_LEFT,
];

impl State {
    pub(crate) fn x11_event(&mut self, event: Event, sequence: u64) {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        match event {
            Event::CreateNotify(event)
                if ![wm.window, wm.settings_window].contains(&event.window) =>
            {
                let geometry = Rect::new(
                    event.x.into(),
                    event.y.into(),
                    event.width.into(),
                    event.height.into(),
                );
                self.x11_window_appeared(event.window, event.override_redirect, geometry);
            }
            Event::ReparentNotify(event) => self.x11_reparented(event),
            Event::DestroyNotify(event) => self.x11_window_left(event.window),
            Event::MapRequest(event) => {
                let _ = wm.connection.change_window_attributes(
                    event.window,
                    &ChangeWindowAttributesAux::new()
                        .event_mask(EventMask::PROPERTY_CHANGE | EventMask::FOCUS_CHANGE),
                );
                let state = wm.connection.get_property(
                    false,
                    event.window,
                    wm.atoms._NET_WM_STATE,
                    AtomEnum::ATOM,
                    0,
                    4096,
                );
                let properties = wm.read_all(event.window);
                let states: Vec<u32> = state
                    .ok()
                    .and_then(|cookie| cookie.reply().ok())
                    .and_then(|reply| reply.value32().map(Iterator::collect))
                    .unwrap_or_default();
                if let Some(window) = wm.windows.get_mut(&event.window) {
                    window.properties = properties;
                    window.wants = window.wants.asked(&states, &wm.atoms, |_| true);
                    wm.set_wm_state(event.window, NORMAL_STATE);
                    let _ = wm.connection.map_window(event.window);
                }
                self.identify_x11_window(event.window);
                self.x11_upscaling_changed();
            }
            Event::UnmapNotify(event) => self.dissociate(event.window),
            Event::FocusIn(event) => self.x11_focused(event, sequence),
            Event::ConfigureRequest(event) => self.x11_configure_request(event),
            Event::ConfigureNotify(event) => self.x11_configured(event),
            Event::PropertyNotify(event) => {
                if !self.x11_transfer_property(&event) {
                    self.x11_property(event.window, event.atom);
                }
            }
            Event::ClientMessage(event) => self.x11_message(event),
            Event::SelectionRequest(event) => self.x11_selection_request(event),
            Event::SelectionNotify(event) => self.x11_selection_notify(event),
            Event::XfixesSelectionNotify(event) => self.x11_selection_owner(event),
            Event::XkbBellNotify(event) => {
                let window = self.x11_surface(event.window);
                self.ring_bell(window);
            }
            _ => {}
        }
    }

    fn x11_window_appeared(&mut self, id: u32, override_redirect: bool, geometry: Rect) {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        wm.client_seen(id, self.activation.inputs);
        wm.windows
            .insert(id, X11Window::new(override_redirect, geometry));
        self.x11_windows_changed();
    }

    fn x11_window_left(&mut self, id: u32) {
        self.dissociate(id);
        if let Some(wm) = self.xwayland.wm.as_mut() {
            wm.window_gone(id);
        }
        self.x11_windows_changed();
    }

    fn x11_reparented(&mut self, event: ReparentNotifyEvent) {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        let known = wm.windows.contains_key(&event.window);
        if event.parent != wm.root {
            if known {
                self.x11_window_left(event.window);
            }
            return;
        }
        if known {
            return;
        }
        let Some(geometry) = wm
            .connection
            .get_geometry(event.window)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
        else {
            return;
        };
        let geometry = Rect::new(
            geometry.x.into(),
            geometry.y.into(),
            geometry.width.into(),
            geometry.height.into(),
        );
        self.x11_window_appeared(event.window, event.override_redirect, geometry);
    }

    pub(crate) fn x11_surface(&self, id: u32) -> Option<ObjectId> {
        self.xwayland.wm.as_ref()?.windows.get(&id)?.surface.clone()
    }

    fn x11_configure_request(&mut self, event: ConfigureRequestEvent) {
        let surface = self.x11_surface(event.window);
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        let Some(x11) = wm.windows.get(&event.window) else {
            return;
        };
        let mask = event.value_mask;
        let current = x11.geometry;
        let pick = |flag: ConfigWindow, wanted: i32, current: i32| {
            if mask.contains(flag) { wanted } else { current }
        };
        let rect = Rect::new(
            pick(ConfigWindow::X, event.x.into(), current.x0),
            pick(ConfigWindow::Y, event.y.into(), current.y0),
            pick(ConfigWindow::WIDTH, event.width.into(), current.width()),
            pick(ConfigWindow::HEIGHT, event.height.into(), current.height()),
        );
        let inner = wm
            .space(event.window, self.xwayland.scale)
            .logical_rect(x11.properties.inner(rect));
        let surface = surface.filter(|surface| {
            self.windows
                .window(surface)
                .is_some_and(|window| window.mapped)
        });
        let Some(surface) = surface else {
            wm.configure(event.window, rect);
            return;
        };
        let moved = (rect.x0, rect.y0) != (current.x0, current.y0);
        wm.confirm_geometry(event.window);
        self.arrange_as_asked(&surface, inner, moved);
    }

    fn x11_configured(&mut self, event: ConfigureNotifyEvent) {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        let Some(x11) = wm.windows.get_mut(&event.window) else {
            return;
        };
        if !x11.override_redirect {
            return;
        }
        x11.geometry = Rect::new(
            event.x.into(),
            event.y.into(),
            event.width.into(),
            event.height.into(),
        );
        let geometry = x11.geometry;
        let position = wm.unmanaged_position(event.window, geometry, self.xwayland.scale);
        if let Some(surface) = &wm.windows[&event.window].surface
            && let Some(unmanaged) = self
                .windows
                .unmanaged
                .iter_mut()
                .find(|unmanaged| unmanaged.surface == *surface)
        {
            unmanaged.position = position;
            self.damaged = true;
        }
    }

    fn x11_property(&mut self, id: u32, atom: u32) {
        let decorations = self.decoration_managers > 0;
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        let Some(mut properties) = wm.windows.get(&id).map(|window| window.properties.clone())
        else {
            return;
        };
        let space = wm.space(id, self.xwayland.scale);
        wm.read(id, atom, &mut properties);
        let window = wm.windows.get_mut(&id).expect("found above");
        if window.properties == properties {
            return;
        }
        let surface = window.surface.clone();
        let title = (window.properties.title != properties.title).then(|| properties.title.clone());
        let class = (window.properties.class != properties.class).then(|| properties.class.clone());
        let urgent = (window.properties.urgent != properties.urgent).then_some(properties.urgent);
        let startup = (window.properties.startup != properties.startup)
            .then(|| properties.startup.clone())
            .flatten();
        let transient_for = (window.properties.transient_for != properties.transient_for)
            .then_some(properties.transient_for);
        let framed = properties.framed();
        let logical = properties.logical(window.geometry, space);
        window.properties = properties;
        let renamed = class.is_some();
        if renamed {
            self.identify_x11_window(id);
        }
        let Some(surface) = surface else {
            if renamed {
                self.x11_upscaling_changed();
            }
            return;
        };
        if title.is_some() || class.is_some() {
            self.describe_window(&surface, title, class);
        }
        if let Some(urgent) = urgent {
            self.x11_urgent(&surface, urgent);
        }
        if let Some(window) = self.windows.window_mut(&surface) {
            window.min_size = logical.min_size;
            window.grid.increment = logical.increment;
            window.grid.base = logical.base;
            window.max_size = logical.max_size;
            if !window.mapped {
                window.geometry = logical.geometry;
                window.size = (logical.inner.width(), logical.inner.height());
            }
        }
        self.set_decorated(&surface, decorations && framed);
        if let Some(parent) = transient_for {
            let parent = parent.and_then(|parent| self.x11_surface(parent));
            self.set_parent(&surface, parent);
        }
        if let Some(token) = startup {
            self.activate_with_token(&token, &surface, false);
        }
        if renamed {
            self.x11_upscaling_changed();
        }
    }

    fn x11_message(&mut self, event: ClientMessageEvent) {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        let atoms = wm.atoms;
        let data = event.data.as_data32();
        if event.type_ == atoms.WL_SURFACE_SERIAL {
            if let Some(window) = wm.windows.get_mut(&event.window) {
                window.serial = Some(u64::from(data[1]) << 32 | u64::from(data[0]));
                self.associate(event.window);
            }
            return;
        }
        if event.type_ == atoms._NET_WM_STATE {
            self.x11_state_request(event.window, data);
            return;
        }
        if event.type_ == atoms.WM_PROTOCOLS && data[0] == atoms._NET_WM_PING {
            self.pong(data[1]);
            return;
        }
        if self.x11_drag_message(event.type_, data) {
            return;
        }
        let Some(surface) = self.x11_surface(event.window) else {
            return;
        };
        if event.type_ == atoms._NET_ACTIVE_WINDOW {
            let focused_x11 = !self.lock.locked
                && self
                    .windows
                    .focused
                    .as_ref()
                    .and_then(|focused| self.windows.window(focused))
                    .is_none_or(|window| matches!(window.shell, Shell::X11(_)));
            let launch = self
                .windows
                .window(&surface)
                .and_then(|window| self.launch_token(&window.listing.app_id));
            if focused_x11 {
                self.activate_window(&surface);
            } else if let Some(token) = launch {
                self.activate_with_token(&token, &surface, false);
            } else {
                self.set_urgent(&surface, true);
            }
        } else if event.type_ == atoms.WM_CHANGE_STATE && data[0] == ICONIC_STATE {
            self.minimize_window(&surface);
        } else if event.type_ == atoms._NET_WM_MOVERESIZE {
            let pointer_on_surface = !self.lock.locked
                && self.seat.buttons > 0
                && self
                    .seat
                    .pointer_focus
                    .as_ref()
                    .is_some_and(|focus| self.windows.root_of(focus) == surface);
            match data[2] {
                MOVE if pointer_on_surface => self.start_move(&surface),
                CANCEL => {
                    self.end_grab();
                }
                direction if pointer_on_surface => {
                    if let Some(&edges) = RESIZE_EDGES.get(direction as usize) {
                        self.start_resize(&surface, edges);
                    }
                }
                _ => {}
            }
        }
    }

    fn x11_state_request(&mut self, id: u32, data: [u32; 5]) {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        let atoms = wm.atoms;
        let Some(x11) = wm.windows.get_mut(&id) else {
            return;
        };
        let window = x11
            .surface
            .as_ref()
            .and_then(|surface| self.windows.window(surface));
        let current = window.map_or(x11.wants, |window| Wants {
            maximized: window.maximized,
            fullscreen: window.fullscreen,
            modal: window.modal,
            above: window.always_on_top,
        });
        let wanted = |current: bool| match data[0] {
            STATE_REMOVE => false,
            STATE_ADD => true,
            _ => !current,
        };
        let names = [data[1], data[2]];
        let wants = current.asked(&names, &atoms, wanted);
        x11.wants = wants;
        let Some((surface, urgent)) = window.map(|window| (window.surface.clone(), window.urgent))
        else {
            return;
        };
        self.set_modal(&surface, wants.modal);
        if wants.maximized != current.maximized {
            self.set_maximized(&surface, wants.maximized);
        }
        if wants.fullscreen != current.fullscreen {
            self.set_fullscreen(&surface, wants.fullscreen, None);
        }
        self.set_always_on_top(&surface, wants.above);
        if names.contains(&atoms._NET_WM_STATE_DEMANDS_ATTENTION) {
            self.x11_urgent(&surface, wanted(urgent));
        }
    }

    fn x11_urgent(&mut self, surface: &ObjectId, urgent: bool) {
        if self.windows.focused.as_ref() != Some(surface) {
            self.set_urgent(surface, urgent);
        }
    }

    fn x11_focused(&mut self, event: FocusInEvent, sequence: u64) {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        let Some(focus) = wm.focus.filter(|&focus| focus != event.event) else {
            return;
        };
        if [NotifyMode::GRAB, NotifyMode::UNGRAB].contains(&event.mode)
            || event.detail == NotifyDetail::POINTER
            || sequence < wm.focused_since
        {
            return;
        }
        if wm.client_of(event.event) != wm.client_of(focus) {
            wm.focus_strayed = true;
            return;
        }
        if self.windows.focused != self.x11_surface(focus) {
            return;
        }
        if let Some(surface) = self.x11_surface(event.event)
            && self.windows.window(&surface).is_some_and(Window::visible)
        {
            self.focus(Some(surface));
        }
    }
}
