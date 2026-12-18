use std::time::Duration;

use kestrel_protocols::color::server::{
    kestrel_color_manager_v1::{self, KestrelColorManagerV1},
    kestrel_color_output_v1::{KestrelColorOutputV1, Mode},
};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::state::State;
use crate::wayland::unconfined;

impl GlobalDispatch<KestrelColorManagerV1, ()> for State {
    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }

    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelColorManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<KestrelColorManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        manager: &KestrelColorManagerV1,
        request: kestrel_color_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            kestrel_color_manager_v1::Request::SetTemperature { kelvin, duration } => {
                state.color.set_temperature(
                    manager.id(),
                    f64::from(kelvin),
                    Duration::from_millis(duration.into()),
                );
            }
            kestrel_color_manager_v1::Request::GetOutput { id, .. } => {
                data_init.init(id, ()).mode(Mode::Default);
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, manager: &KestrelColorManagerV1, _: &()) {
        state.color.setter_gone(&manager.id());
    }
}

impl Dispatch<KestrelColorOutputV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &KestrelColorOutputV1,
        _: kestrel_protocols::color::server::kestrel_color_output_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}
