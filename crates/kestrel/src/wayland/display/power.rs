use kestrel_protocols::display_power::server::{
    kestrel_display_power_manager_v1::{self, KestrelDisplayPowerManagerV1},
    kestrel_display_power_v1::{self, KestrelDisplayPowerV1, Mode},
};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, WEnum};

use crate::backend::DisplayRequest;
use crate::state::State;
use crate::wayland::unconfined;

pub(crate) struct DisplayPower {
    pub(crate) on: bool,
    followers: Vec<KestrelDisplayPowerV1>,
}

impl Default for DisplayPower {
    fn default() -> Self {
        Self {
            on: true,
            followers: Vec::new(),
        }
    }
}

fn mode(on: bool) -> Mode {
    if on { Mode::On } else { Mode::Off }
}

impl State {
    pub(crate) fn set_display_power(&mut self, on: bool) {
        if self.display_power.on == on {
            return;
        }
        if !on {
            self.finish_relight();
            self.cancel_click();
        }
        self.display_power.on = on;
        self.update_surface_outputs();
        self.damaged = true;
        self.display_requests.push(DisplayRequest::Asleep(!on));
        if on {
            self.cursor_moved = true;
            self.wake_monitors(None);
            for output in &mut self.outputs {
                output.damage_all();
            }
            self.retry_displays();
        }
        for follower in &self.display_power.followers {
            follower.mode(mode(on));
        }
    }
}

impl GlobalDispatch<KestrelDisplayPowerManagerV1, ()> for State {
    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }

    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelDisplayPowerManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<KestrelDisplayPowerManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &KestrelDisplayPowerManagerV1,
        request: kestrel_display_power_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let kestrel_display_power_manager_v1::Request::GetPower { id } = request {
            let follower = data_init.init(id, ());
            follower.mode(mode(state.display_power.on));
            state.display_power.followers.push(follower);
        }
    }
}

impl Dispatch<KestrelDisplayPowerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &KestrelDisplayPowerV1,
        request: kestrel_display_power_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let kestrel_display_power_v1::Request::SetMode {
            mode: WEnum::Value(mode),
        } = request
        {
            state.set_display_power(mode == Mode::On);
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &KestrelDisplayPowerV1, _: &()) {
        state
            .display_power
            .followers
            .retain(|follower| follower != resource);
    }
}
