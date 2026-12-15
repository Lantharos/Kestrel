use wayland_protocols::ext::session_lock::v1::server::{
    ext_session_lock_manager_v1::{self, ExtSessionLockManagerV1},
    ext_session_lock_surface_v1::{self, ExtSessionLockSurfaceV1},
    ext_session_lock_v1::{self, Error, ExtSessionLockV1},
};
use wayland_server::backend::{ClientId, ObjectId};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::lock::LockSurface;
use crate::state::State;
use crate::surface::Role;
use crate::wayland::unconfined;

mod reveal;

pub(crate) fn create_globals(display: &DisplayHandle) {
    display.create_global::<State, ExtSessionLockManagerV1, ()>(1, ());
    reveal::create_globals(display);
}

impl GlobalDispatch<ExtSessionLockManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ExtSessionLockManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }
}

impl Dispatch<ExtSessionLockManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ExtSessionLockManagerV1,
        request: ext_session_lock_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let ext_session_lock_manager_v1::Request::Lock { id } = request {
            let lock = data_init.init(id, ());
            state.lock_session(lock);
        }
    }
}

impl Dispatch<ExtSessionLockV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        lock: &ExtSessionLockV1,
        request: ext_session_lock_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            ext_session_lock_v1::Request::GetLockSurface {
                id,
                surface,
                output,
            } => {
                let resource = data_init.init(id, surface.id());
                if !state.lock.owned_by(lock) {
                    return;
                }
                let valid = state
                    .surfaces
                    .get(&surface.id())
                    .is_some_and(|surface| surface.role == Role::None && surface.content.is_none());
                if !valid {
                    lock.post_error(Error::Role, "the surface already has a role or a buffer");
                    return;
                }
                let output = output.data::<u32>().copied();
                if output.is_some()
                    && state
                        .lock
                        .surfaces
                        .iter()
                        .any(|existing| existing.output == output)
                {
                    lock.post_error(
                        Error::DuplicateOutput,
                        "the output already has a lock surface",
                    );
                    return;
                }
                if let Some(wl_surface) = state.surfaces.get_mut(&surface.id()) {
                    wl_surface.role = Role::Lock;
                }
                state.lock.surfaces.push(LockSurface {
                    surface: surface.id(),
                    resource,
                    output,
                    configures: Vec::new(),
                    acked: None,
                    mapped: false,
                });
                state.configure_lock_surfaces();
            }
            ext_session_lock_v1::Request::UnlockAndDestroy => {
                if !state.lock.owned_by(lock) || !state.lock.announced {
                    lock.post_error(
                        Error::InvalidUnlock,
                        "the session can only be unlocked once it was locked",
                    );
                    return;
                }
                state.unlock_session();
            }
            ext_session_lock_v1::Request::Destroy
                if state.lock.owned_by(lock) && state.lock.announced =>
            {
                lock.post_error(
                    Error::InvalidDestroy,
                    "a lock that holds the session is ended by unlocking it",
                );
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, lock: &ExtSessionLockV1, _: &()) {
        state.abandon_lock(lock);
    }
}

impl Dispatch<ExtSessionLockSurfaceV1, ObjectId> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ExtSessionLockSurfaceV1,
        request: ext_session_lock_surface_v1::Request,
        surface: &ObjectId,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let ext_session_lock_surface_v1::Request::AckConfigure { serial } = request {
            state.ack_lock_configure(surface, serial);
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, _: &ExtSessionLockSurfaceV1, surface: &ObjectId) {
        state.forget_lock_surface(surface);
    }
}
