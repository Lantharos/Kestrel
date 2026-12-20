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
    pointer: Option<ObjectId>,
    keyboard: Option<ObjectId>,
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

    pub(crate) fn leave_agent_seat(&mut self) {
        if self.remote.agent.target.take().is_none() {
            return;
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

    pub(crate) fn agent_input(&mut self, window: &ObjectId, input: &Injected) -> bool {
        let serial = self.next_serial();
        match input {
            Injected::Key { time, key, pressed } => {
                if self.remote.agent.keyboard.as_ref() != Some(window) {
                    let Some(surface) = self.surfaces.get(window) else {
                        return false;
                    };
                    let keyboards = if self.seat.borrowed.is_some() {
                        &self.seat.keyboards
                    } else {
                        &self.remote.agent.keyboards
                    };
                    for k in keyboards.iter().filter(|k| k.id().same_client_as(window)) {
                        k.enter(serial, &surface.resource, Vec::new());
                        k.modifiers(serial, 0, 0, 0, 0);
                    }
                    self.remote.agent.keyboard = Some(window.clone());
                }
                let Some(symbols) = &self.shortcuts.symbols else {
                    return false;
                };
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
                for k in keyboards.iter().filter(|k| k.id().same_client_as(window)) {
                    k.key(
                        serial,
                        *time,
                        *key,
                        if *pressed {
                            KeyState::Pressed
                        } else {
                            KeyState::Released
                        },
                    );
                    if changed != 0 {
                        k.modifiers(
                            serial,
                            keys.serialize_mods(xkb::STATE_MODS_DEPRESSED),
                            keys.serialize_mods(xkb::STATE_MODS_LATCHED),
                            keys.serialize_mods(xkb::STATE_MODS_LOCKED),
                            keys.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE),
                        );
                    }
                }
            }
            Injected::Event(event) => {
                if let Event::PointerAt { time, x, y } = **event {
                    let Some(hit) = self
                        .scene
                        .elements
                        .iter()
                        .rev()
                        .find(|e| {
                            e.window.as_ref() == Some(window)
                                && e.accepts_input(&self.surfaces, (x, y))
                        })
                        .map(|e| e.surface.clone())
                    else {
                        return false;
                    };
                    if self.windows.root_of(&self.root_surface(&hit)) != *window
                        || !hit.same_client_as(window)
                    {
                        return false;
                    }
                    let Some((cx, cy)) = self.client_position(&hit, (x, y)) else {
                        return false;
                    };
                    let enter = self.remote.agent.pointer.as_ref() != Some(&hit);
                    let Some(frame) = self.window_frame(window) else {
                        return false;
                    };
                    self.place_agent((x - f64::from(frame.x0), y - f64::from(frame.y0)));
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
                let pointers = if self.seat.borrowed.is_some() {
                    &self.seat.pointers
                } else {
                    &self.remote.agent.pointers
                };
                let Some(hit) = &self.remote.agent.pointer else {
                    return false;
                };
                if self.windows.root_of(&self.root_surface(hit)) != *window {
                    return false;
                }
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
