use kestrel_protocols::remote_input::server::kestrel_remote_input_session_v1::{
    KestrelRemoteInputSessionV1, Reason,
};
use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use crate::backend::{Event, TouchEvent};
use crate::remote::Injected;
use crate::state::State;

const DROPPED_SINCE: u32 = 2;

pub(crate) struct Delivery {
    pub(crate) injected: Vec<Injected>,
    pub(crate) confined: Option<Confined>,
}

impl Delivery {
    pub(crate) fn unconfined(injected: Vec<Injected>) -> Self {
        Self {
            injected,
            confined: None,
        }
    }
}

pub(crate) struct Confined {
    pub(super) session: KestrelRemoteInputSessionV1,
    pub(super) windows: Vec<ObjectId>,
    pub(super) person_holds: bool,
}

impl Confined {
    pub(crate) fn dropped(&self, reason: Reason) {
        if self.session.version() >= DROPPED_SINCE {
            self.session.dropped(reason);
        }
    }
}

impl State {
    pub(crate) fn blocks(&self, input: &Injected, confined: &Confined) -> Option<Reason> {
        if confined.person_holds {
            return Some(Reason::Held);
        }
        (confined.windows.is_empty() || !self.reaches(input, confined)).then_some(Reason::Elsewhere)
    }

    fn reaches(&self, input: &Injected, confined: &Confined) -> bool {
        match input {
            Injected::Key { .. } => {
                self.windows.focused_layer.is_none()
                    && self.within(self.seat.keyboard_focus.as_ref(), confined)
            }
            Injected::Event(event) => match event.as_ref() {
                Event::PointerAt { x, y, .. } | Event::TouchAt(TouchEvent::Down { x, y, .. }) => {
                    self.within(self.scene.hit(&self.surfaces, (*x, *y)).as_ref(), confined)
                }
                Event::TouchAt(_) => true,
                Event::PointerButton { .. }
                | Event::Axis { .. }
                | Event::AxisSource(_)
                | Event::AxisStop { .. }
                | Event::AxisValue120 { .. } => {
                    self.agent_pointing() && self.within(self.seat.pointer_focus.as_ref(), confined)
                }
                Event::PointerFrame => self.within(self.seat.pointer_focus.as_ref(), confined),
                _ => false,
            },
        }
    }

    fn within(&self, surface: Option<&ObjectId>, confined: &Confined) -> bool {
        let Some(surface) = surface else {
            return false;
        };
        let mut window = self.windows.root_of(&self.root_surface(surface));
        for _ in 0..32 {
            if confined.windows.contains(&window) {
                return true;
            }
            match self
                .windows
                .window(&window)
                .and_then(|known| known.parent.clone())
            {
                Some(parent) => window = parent,
                None => return false,
            }
        }
        false
    }
}
