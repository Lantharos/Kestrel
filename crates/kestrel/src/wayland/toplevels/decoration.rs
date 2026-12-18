use wayland_server::backend::{ClientId, ObjectId};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use kestrel_protocols::decoration::server::{
    kestrel_decoration_manager_v1::{self, KestrelDecorationManagerV1},
    kestrel_decoration_v1::{self, KestrelDecorationV1},
};

use crate::state::State;
use crate::surface::Role;
use crate::wayland::unconfined;
use crate::windows::Bar;

impl GlobalDispatch<KestrelDecorationManagerV1, ()> for State {
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelDecorationManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
        state.decoration_managers += 1;
    }

    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }
}

impl Dispatch<KestrelDecorationManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        manager: &KestrelDecorationManagerV1,
        request: kestrel_decoration_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let kestrel_decoration_manager_v1::Request::GetDecoration {
            id,
            surface,
            handle,
        } = request
        else {
            return;
        };
        let Some(wl_surface) = state.surfaces.get_mut(&surface.id()) else {
            data_init.init(id, None);
            return;
        };
        if wl_surface.role != Role::None {
            manager.post_error(
                kestrel_decoration_manager_v1::Error::Role,
                "the surface already has a role",
            );
            return;
        }
        let window = handle.data::<ObjectId>().cloned();
        let resource = data_init.init(id, window.clone());
        let Some(window) = window.and_then(|id| state.windows.window_mut(&id)) else {
            return;
        };
        if window.bar.is_some() {
            manager.post_error(
                kestrel_decoration_manager_v1::Error::DecorationExists,
                "the window already has a title bar",
            );
            return;
        }
        window.bar = Some(Bar {
            surface: surface.id(),
            resource,
            sent: None,
        });
        let window = window.surface.clone();
        if let Some(wl_surface) = state.surfaces.get_mut(&surface.id()) {
            wl_surface.role = Role::Decoration;
        }
        state.configure_bar(&window);
    }

    fn destroyed(state: &mut Self, _: ClientId, _: &KestrelDecorationManagerV1, _: &()) {
        state.decoration_managers -= 1;
    }
}

impl Dispatch<KestrelDecorationV1, Option<ObjectId>> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &KestrelDecorationV1,
        request: kestrel_decoration_v1::Request,
        window: &Option<ObjectId>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let Some(id) = window else {
            return;
        };
        if let kestrel_decoration_v1::Request::GetPopup { popup } = request {
            let bar = state
                .windows
                .window(id)
                .and_then(|window| window.bar.as_ref())
                .map(|bar| bar.surface.clone());
            if let (Some(bar), Some(child)) = (bar, popup.data::<ObjectId>())
                && let Some(popup) = state.windows.popup_mut(child)
            {
                popup.parent = Some(bar);
            }
            return;
        }
        let Some(window) = state.windows.window(id).filter(|window| window.mapped) else {
            return;
        };
        match request {
            kestrel_decoration_v1::Request::Move { serial, .. } => {
                let bar = window.bar.as_ref().map(|bar| bar.surface.clone());
                if !bar.is_some_and(|bar| state.grab_touch(id, &bar, serial, None))
                    && state.seat.buttons > 0
                {
                    state.start_move(id);
                }
            }
            kestrel_decoration_v1::Request::ToggleMaximized => {
                let maximized = window.maximized;
                state.set_maximized(id, !maximized);
            }
            kestrel_decoration_v1::Request::Minimize => state.minimize_window(id),
            kestrel_decoration_v1::Request::Close => state.close_window(id),
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _: ClientId,
        decoration: &KestrelDecorationV1,
        window: &Option<ObjectId>,
    ) {
        let Some(window) = window.as_ref().and_then(|id| state.windows.window_mut(id)) else {
            return;
        };
        if let Some(bar) = window.bar.take_if(|bar| bar.resource == *decoration) {
            if let Some(surface) = state.surfaces.get_mut(&bar.surface) {
                surface.role = Role::None;
            }
            state.damaged = true;
        }
    }
}
