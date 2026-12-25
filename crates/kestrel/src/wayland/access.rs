use kestrel_protocols::access::server::kestrel_access_v1::{self, Feature, KestrelAccessV1};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New};

use crate::backend::KeysFeature;
use crate::settings::write_setting;
use crate::state::State;
use crate::wayland::unconfined;

const STICKY_KEYS: &str = "/org/gnome/desktop/a11y/keyboard/stickykeys-enable";
const SLOW_KEYS: &str = "/org/gnome/desktop/a11y/keyboard/slowkeys-enable";

pub(crate) fn create_global(display: &DisplayHandle) {
    display.create_global::<State, KestrelAccessV1, ()>(1, ());
}

impl GlobalDispatch<KestrelAccessV1, ()> for State {
    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }

    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelAccessV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let listener = data_init.init(resource, ());
        state.access.listeners.push(listener);
    }
}

impl Dispatch<KestrelAccessV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &KestrelAccessV1,
        request: kestrel_access_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let kestrel_access_v1::Request::Destroy = request {
            state
                .access
                .listeners
                .retain(|listener| listener != resource);
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &KestrelAccessV1, _: &()) {
        state
            .access
            .listeners
            .retain(|listener| listener != resource);
    }
}

impl State {
    pub(crate) fn access_bell(&self) {
        for listener in &self.access.listeners {
            listener.bell();
        }
    }

    pub(crate) fn keys_toggled(&mut self, feature: KeysFeature, enabled: bool) {
        let (path, wire) = match feature {
            KeysFeature::Sticky => (STICKY_KEYS, Feature::StickyKeys),
            KeysFeature::Slow => (SLOW_KEYS, Feature::SlowKeys),
        };
        write_setting(path, Some(enabled.into()));
        for listener in &self.access.listeners {
            listener.keys_toggled(wire, u32::from(enabled));
        }
    }
}
