use crate::{
    backend::Event,
    remote::{Injected, Remote},
    state::State,
};
use wayland_server::{
    Resource,
    backend::ObjectId,
    protocol::{
        wl_keyboard::{KeyState, WlKeyboard},
        wl_pointer::{Axis, AxisSource, ButtonState, WlPointer},
    },
};
use xkbcommon::xkb;

#[derive(Default)]
pub(crate) struct Agent {
    pub(super) connection: Option<u64>,
    pub(crate) target: Option<ObjectId>,
    pub(crate) pointers: Vec<WlPointer>,
    pub(crate) keyboards: Vec<WlKeyboard>,
    pub(crate) keys: Option<xkb::State>,
    pub(crate) devices: Vec<wayland_server::protocol::wl_data_device::WlDataDevice>,
    pub(crate) last_input: Option<u32>,
    pub(crate) selection: Option<crate::seat::Selection>,
    swallowed: Option<u32>,
    pub(crate) drag: Option<crate::seat::Drag>,
    pub(crate) press: Option<u32>,
    pub(crate) pointer: Option<ObjectId>,
    pub(crate) keyboard: Option<ObjectId>,
}

impl Remote {
    pub(crate) fn independent(&self, window: &ObjectId) -> bool {
        self.agent
            .pointers
            .iter()
            .any(|p| p.id().same_client_as(window))
            && self
                .agent
                .keyboards
                .iter()
                .any(|k| k.id().same_client_as(window))
    }
}

impl State {
    pub(crate) fn agent_devices_changed(&mut self, client: &ObjectId) {
        for window in &self.windows.stack {
            if window.surface.same_client_as(client) {
                self.window_state_changed(&window.surface);
            }
        }
        if self
            .remote
            .agent
            .target
            .as_ref()
            .is_some_and(|id| id.same_client_as(client))
        {
            self.clear_agent()
        }
    }

    pub(crate) fn protected_menu(&self) -> Option<&ObjectId> {
        self.remote.agent.target.as_ref().filter(|_| {
            self.windows
                .popups
                .iter()
                .any(|p| p.shared_grab && p.mapped)
        })
    }

    fn dismiss_agent_menus(&mut self) {
        while let Some(id) = self
            .windows
            .popups
            .iter()
            .find(|p| p.agent_grab && p.mapped && !p.dismissed)
            .map(|p| p.surface.clone())
        {
            self.dismiss_popup(&id);
        }
    }

    pub(crate) fn leave_agent_seat(&mut self) {
        self.restore_agent_keymap();
        self.agent_text_focus(None);
        self.remote.agent.press = None;
        self.cancel_agent_drag();
        self.route_input(None);
        let session = self
            .remote
            .connections
            .iter()
            .find(|c| Some(c.token) == self.remote.agent.connection)
            .and_then(|c| {
                self.remote
                    .sessions
                    .iter_mut()
                    .find(|s| s.resource.id() == c.session)
            });
        if let Some(session) = session {
            session.clipboard = self.remote.agent.selection.take();
        } else {
            self.set_agent_selection(None);
        }
        self.remote.agent.swallowed = None;
        self.dismiss_agent_menus();
        let Some(target) = self.remote.agent.target.take() else {
            return;
        };
        if self.windows.window(&target).is_some() {
            self.configure_window(&target);
        }
        let serial = self.next_serial();
        let agent = &mut self.remote.agent;
        let (pointers, keyboards) = if self.seat.borrowed.is_some() {
            (&self.seat.pointers, &self.seat.keyboards)
        } else {
            (&agent.pointers, &agent.keyboards)
        };
        if let Some(old) = agent.pointer.take()
            && let Some(surface) = self.surfaces.get(&old)
        {
            for p in pointers.iter().filter(|p| p.id().same_client_as(&old)) {
                p.leave(serial, &surface.resource);
                if p.version() >= 5 {
                    p.frame()
                }
            }
        }
        if let Some(old) = agent.keyboard.take()
            && let Some(surface) = self.surfaces.get(&old)
        {
            for k in keyboards.iter().filter(|k| k.id().same_client_as(&old)) {
                k.leave(serial, &surface.resource);
            }
        }
        agent.keys = None;
        agent.connection = None;
        self.return_client();
        self.damaged = true;
    }

    fn focus_agent_keyboard(&mut self, window: &ObjectId, serial: u32) -> bool {
        self.restore_agent_keymap();
        let focus = self
            .windows
            .popups
            .iter()
            .rev()
            .find(|p| p.agent_grab && p.mapped)
            .map(|p| &p.surface)
            .unwrap_or(window);
        if self.remote.agent.keyboard.as_ref() != Some(focus) {
            let Some(surface) = self.surfaces.get(focus) else {
                return false;
            };
            let keyboards = if self.seat.borrowed.is_some() {
                &self.seat.keyboards
            } else {
                &self.remote.agent.keyboards
            };
            for k in keyboards.iter().filter(|k| k.id().same_client_as(window)) {
                if let Some(old) = self
                    .remote
                    .agent
                    .keyboard
                    .as_ref()
                    .and_then(|id| self.surfaces.get(id))
                {
                    k.leave(serial, &old.resource)
                }
                k.enter(serial, &surface.resource, Vec::new());
                k.modifiers(serial, 0, 0, 0, 0);
            }
            let focus = focus.clone();
            self.agent_text_focus(Some(&focus));
            self.remote.agent.keyboard = Some(focus);
            self.announce_agent_selection();
        }
        true
    }

    pub(crate) fn agent_input(&mut self, window: &ObjectId, input: &Injected) -> bool {
        let serial = self.next_serial();
        if matches!(input, Injected::Key { pressed: true, .. })
            || matches!(input,Injected::Event(e) if matches!(**e,Event::PointerButton{pressed:true,..}))
        {
            self.route_input(Some(serial));
        }
        match input {
            Injected::Key { time, key, pressed } => {
                if !self.focus_agent_keyboard(window, serial) {
                    return false;
                }
                let Some(symbols) = &self.shortcuts.symbols else {
                    return false;
                };
                let grab = self.keyboard_grab(true).cloned();
                let agent = &mut self.remote.agent;
                let keys = agent.keys.get_or_insert_with(|| symbols.independent_keys());
                let changed = keys.update_key(
                    xkb::Keycode::new(*key + 8),
                    if *pressed {
                        xkb::KeyDirection::Down
                    } else {
                        xkb::KeyDirection::Up
                    },
                );
                let keyboards = if self.seat.borrowed.is_some() {
                    &self.seat.keyboards
                } else {
                    &agent.keyboards
                };
                let state = if *pressed {
                    KeyState::Pressed
                } else {
                    KeyState::Released
                };
                let modifiers = (changed != 0).then(|| {
                    (
                        keys.serialize_mods(xkb::STATE_MODS_DEPRESSED),
                        keys.serialize_mods(xkb::STATE_MODS_LATCHED),
                        keys.serialize_mods(xkb::STATE_MODS_LOCKED),
                        keys.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE),
                    )
                });
                if let Some(grab) = grab {
                    grab.key(serial, *time, *key, state);
                    if let Some((d, l, k, g)) = modifiers {
                        grab.modifiers(serial, d, l, k, g);
                    }
                    return true;
                }
                for keyboard in keyboards.iter().filter(|k| k.id().same_client_as(window)) {
                    keyboard.key(serial, *time, *key, state);
                    if let Some((d, l, k, g)) = modifiers {
                        keyboard.modifiers(serial, d, l, k, g);
                    }
                }
            }
            Injected::Event(event) => {
                if let Event::PointerAt { time, x, y } = **event {
                    let mut scratch = Vec::new();
                    let Some((hit, (ox, oy))) = self
                        .target_elements(window, &mut scratch)
                        .iter()
                        .rev()
                        .find(|e| {
                            e.window.as_ref() == Some(window)
                                && e.accepts_input(&self.surfaces, (x, y))
                        })
                        .map(|e| (e.surface.clone(), e.origin()))
                    else {
                        return false;
                    };
                    if self.windows.root_of(&self.root_surface(&hit)) != *window
                        || !hit.same_client_as(window)
                    {
                        return false;
                    }
                    let scale = f64::from(self.surface_x11_scale(&hit));
                    let (cx, cy) = ((x - f64::from(ox)) * scale, (y - f64::from(oy)) * scale);
                    let enter = self.remote.agent.pointer.as_ref() != Some(&hit);
                    let Some(frame) = self.capture_bounds(window) else {
                        return false;
                    };
                    self.place_agent((x - f64::from(frame.x0), y - f64::from(frame.y0)));
                    if self.remote.agent.drag.as_ref().is_some_and(|d| !d.dropped) {
                        self.agent_drag_motion(&hit, time, cx, cy);
                        return true;
                    }
                    let pointers = if self.seat.borrowed.is_some() {
                        &self.seat.pointers
                    } else {
                        &self.remote.agent.pointers
                    };
                    if enter
                        && let Some(old) = self
                            .remote
                            .agent
                            .pointer
                            .as_ref()
                            .and_then(|id| self.surfaces.get(id))
                    {
                        for p in pointers.iter().filter(|p| p.id().same_client_as(window)) {
                            p.leave(serial, &old.resource);
                            if p.version() >= 5 {
                                p.frame()
                            }
                        }
                    }
                    let Some(surface) = self.surfaces.get(&hit) else {
                        return false;
                    };
                    for p in pointers.iter().filter(|p| p.id().same_client_as(window)) {
                        if enter {
                            p.enter(serial, &surface.resource, cx, cy)
                        }
                        p.motion(time, cx, cy)
                    }
                    self.remote.agent.pointer = Some(hit);
                    return true;
                }
                if let Event::PointerButton {
                    pressed, button, ..
                } = **event
                {
                    if !pressed && self.remote.agent.swallowed == Some(button) {
                        self.remote.agent.swallowed = None;
                        return true;
                    }
                    if pressed
                        && self.windows.popups.iter().any(|p| p.agent_grab && p.mapped)
                        && self
                            .remote
                            .agent
                            .pointer
                            .as_ref()
                            .is_some_and(|id| self.windows.popup(&self.root_surface(id)).is_none())
                    {
                        self.dismiss_agent_menus();
                        self.remote.agent.swallowed = Some(button);
                        return true;
                    }
                    if pressed && !self.focus_agent_keyboard(window, serial) {
                        return false;
                    }
                    self.remote.agent.press = pressed.then_some(serial);
                    if !pressed && self.remote.agent.drag.as_ref().is_some_and(|d| !d.dropped) {
                        self.complete_drop(true);
                        return true;
                    }
                }
                let Some(hit) = &self.remote.agent.pointer else {
                    return false;
                };
                if self.windows.root_of(&self.root_surface(hit)) != *window {
                    return false;
                }
                let pointers = if self.seat.borrowed.is_some() {
                    &self.seat.pointers
                } else {
                    &self.remote.agent.pointers
                };
                for p in pointers.iter().filter(|p| p.id().same_client_as(window)) {
                    match **event {
                        Event::PointerButton {
                            time,
                            button,
                            pressed,
                        } => p.button(
                            serial,
                            time,
                            button,
                            if pressed {
                                ButtonState::Pressed
                            } else {
                                ButtonState::Released
                            },
                        ),
                        Event::Axis { time, axis, value } => {
                            if let Ok(a) = Axis::try_from(axis) {
                                p.axis(time, a, value)
                            }
                        }
                        Event::AxisSource(source) => {
                            if p.version() >= 5
                                && let Ok(s) = AxisSource::try_from(source)
                            {
                                p.axis_source(s)
                            }
                        }
                        Event::AxisStop { time, axis } => {
                            if p.version() >= 5
                                && let Ok(a) = Axis::try_from(axis)
                            {
                                p.axis_stop(time, a)
                            }
                        }
                        Event::AxisValue120 { axis, value } => {
                            if p.version() >= 8
                                && let Ok(a) = Axis::try_from(axis)
                            {
                                p.axis_value120(a, value)
                            }
                        }
                        Event::PointerFrame => {
                            if p.version() >= 5 {
                                p.frame()
                            }
                        }
                        _ => return false,
                    }
                }
            }
        }
        true
    }
}
