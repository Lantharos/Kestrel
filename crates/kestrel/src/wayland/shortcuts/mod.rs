mod inhibit;
mod prompter;

use kestrel_protocols::shortcuts::server::{
    kestrel_shortcut_manager_v1::{self, KestrelShortcutManagerV1},
    kestrel_shortcut_v1::{self, KestrelShortcutV1},
};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, WEnum};

use crate::shortcuts::{Accelerator, Bound};
use crate::state::State;
use crate::wayland::unconfined;

pub(crate) fn create_globals(display: &DisplayHandle) {
    if crate::confinement::kiosk() {
        return;
    }
    display.create_global::<State, KestrelShortcutManagerV1, ()>(3, ());
    inhibit::create_globals(display);
    prompter::create_global(display);
}

impl GlobalDispatch<KestrelShortcutManagerV1, ()> for State {
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelShortcutManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let manager = data_init.init(resource, ());
        state.introduce_shortcut_manager(manager);
    }

    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }
}

impl Dispatch<KestrelShortcutManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &KestrelShortcutManagerV1,
        request: kestrel_shortcut_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let kestrel_shortcut_manager_v1::Request::Bind {
            id,
            accelerator,
            flags,
        } = request
        else {
            return;
        };
        let resource = data_init.init(id, ());
        let Some(parsed) = Accelerator::parse(&accelerator) else {
            return;
        };
        let flags = match flags {
            WEnum::Value(flags) => flags,
            WEnum::Unknown(_) => kestrel_shortcut_manager_v1::Flags::empty(),
        };
        state.shortcuts.bound.push(Bound {
            accelerator: parsed,
            press: None,
            resource,
            unmaskable: flags.contains(kestrel_shortcut_manager_v1::Flags::Unmaskable),
            lock_screen: flags.contains(kestrel_shortcut_manager_v1::Flags::LockScreen),
            repeats: flags.contains(kestrel_shortcut_manager_v1::Flags::Repeats),
        });
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &KestrelShortcutManagerV1, _: &()) {
        state
            .shortcuts
            .managers
            .retain(|manager| manager != resource);
    }
}

impl Dispatch<KestrelShortcutV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &KestrelShortcutV1,
        request: kestrel_shortcut_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let kestrel_shortcut_v1::Request::ConsumeHeld { serial } = request {
            state
                .input_sources
                .requests
                .push(crate::seat::KeyboardRequest::ConsumeHeld(
                    resource.clone(),
                    serial,
                ));
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &KestrelShortcutV1, _: &()) {
        state.shortcuts.unbind(resource);
    }
}
