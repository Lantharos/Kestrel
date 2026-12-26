use kestrel_protocols::display_hold::server::{
    kestrel_display_hold_manager_v1::{self, KestrelDisplayHoldManagerV1},
    kestrel_display_hold_v1::{self, KestrelDisplayHoldV1},
};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New};

use crate::output::Saved;
use crate::state::State;
use crate::wayland::unconfined;

pub(crate) struct Hold {
    resource: KestrelDisplayHoldV1,
    before: Vec<Saved>,
}

impl State {
    fn hold_layout(&mut self, resource: KestrelDisplayHoldV1) {
        let before = match self.layouts.hold.take() {
            Some(hold) => hold.before,
            None => self.trials.before().unwrap_or(&self.layouts.saved).clone(),
        };
        self.layouts.hold = Some(Hold { resource, before });
    }

    fn release_layout(&mut self, resource: &KestrelDisplayHoldV1) -> Option<Hold> {
        self.layouts.hold.take_if(|hold| hold.resource == *resource)
    }
}

impl GlobalDispatch<KestrelDisplayHoldManagerV1, ()> for State {
    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }

    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelDisplayHoldManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<KestrelDisplayHoldManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &KestrelDisplayHoldManagerV1,
        request: kestrel_display_hold_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let kestrel_display_hold_manager_v1::Request::Hold { id } = request {
            state.hold_layout(data_init.init(id, ()));
        }
    }
}

impl Dispatch<KestrelDisplayHoldV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &KestrelDisplayHoldV1,
        request: kestrel_display_hold_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let kestrel_display_hold_v1::Request::Keep = request
            && state.release_layout(resource).is_some()
        {
            state.layouts.save();
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &KestrelDisplayHoldV1, _: &()) {
        let Some(hold) = state.release_layout(resource) else {
            return;
        };
        if state.cancel_trial() || state.layouts.saved != hold.before {
            state.layouts.saved = hold.before;
            state.layout_changed();
        }
    }
}
