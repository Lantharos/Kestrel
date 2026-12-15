use kestrel_protocols::input_mode::server::{
    kestrel_input_mode_manager_v1::{self, KestrelInputModeManagerV1},
    kestrel_input_mode_v1::{self, KestrelInputModeV1},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New};

use crate::state::State;

impl GlobalDispatch<KestrelInputModeManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelInputModeManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<KestrelInputModeManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &KestrelInputModeManagerV1,
        request: kestrel_input_mode_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let kestrel_input_mode_manager_v1::Request::GetInputMode { id } = request {
            let mode = data_init.init(id, ());
            mode.touch(u32::from(state.text.touch));
            state.text.input_modes.push(mode);
        }
    }
}

impl Dispatch<KestrelInputModeV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &KestrelInputModeV1,
        request: kestrel_input_mode_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let kestrel_input_mode_v1::Request::Destroy = request {
            state.text.input_modes.retain(|mode| mode != resource);
        }
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        resource: &KestrelInputModeV1,
        _: &(),
    ) {
        state.text.input_modes.retain(|mode| mode != resource);
    }
}

impl State {
    pub(crate) fn set_touch_mode(&mut self, touch: bool) {
        if self.text.touch == touch {
            return;
        }
        self.text.touch = touch;
        for mode in &self.text.input_modes {
            mode.touch(u32::from(touch));
        }
    }
}
