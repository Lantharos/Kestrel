use kestrel_protocols::motion::server::kestrel_motion_v1::{self, KestrelMotionV1};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New};

use crate::settings::Animations;
use crate::state::State;

pub(super) fn create_global(display: &DisplayHandle) {
    display.create_global::<State, KestrelMotionV1, ()>(1, ());
}

fn motion_of(animations: Animations) -> kestrel_motion_v1::Motion {
    match animations {
        Animations::Full => kestrel_motion_v1::Motion::Full,
        Animations::Reduced => kestrel_motion_v1::Motion::Reduced,
        Animations::Off => kestrel_motion_v1::Motion::Off,
    }
}

impl GlobalDispatch<KestrelMotionV1, ()> for State {
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelMotionV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let listener = data_init.init(resource, ());
        listener.motion(motion_of(state.animations));
        state.motion_listeners.push(listener);
    }
}

impl Dispatch<KestrelMotionV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &KestrelMotionV1,
        _: kestrel_motion_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(state: &mut Self, _: ClientId, listener: &KestrelMotionV1, _: &()) {
        state.motion_listeners.retain(|known| known != listener);
    }
}

impl State {
    pub(crate) fn set_animations(&mut self, animations: Animations) {
        if animations == self.animations {
            return;
        }
        self.animations = animations;
        for listener in &self.motion_listeners {
            listener.motion(motion_of(animations));
        }
    }
}
