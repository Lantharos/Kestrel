mod constraints;
mod cursor_shape;
mod data_device;
mod gestures;
mod relative;
mod scrolling;
mod selection;
mod sources;
pub(crate) mod tandem;
mod virtual_pointer;
mod warp;

pub(crate) use data_device::{OfferData, SourceData};
pub(crate) use virtual_pointer::create_global as create_virtual_pointer;

use wayland_protocols::wp::cursor_shape::v1::server::wp_cursor_shape_manager_v1::WpCursorShapeManagerV1;
use wayland_server::protocol::{
    wl_data_device_manager, wl_keyboard, wl_pointer, wl_seat, wl_surface::WlSurface, wl_touch,
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::seat::Cursor;
use crate::state::State;
use crate::surface::Role;
use crate::xwayland::Given;

pub(crate) fn create_globals(display: &DisplayHandle) {
    display.create_global::<State, wl_seat::WlSeat, ()>(9, ());
    display.create_global::<State, WpCursorShapeManagerV1, ()>(1, ());
    display.create_global::<State, wl_data_device_manager::WlDataDeviceManager, ()>(3, ());
    gestures::create_global(display);
    tandem::create(display);
    sources::create_global(display);
    constraints::create_global(display);
    relative::create_global(display);
    warp::create_global(display);
}

impl GlobalDispatch<wl_seat::WlSeat, ()> for State {
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<wl_seat::WlSeat>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let seat = data_init.init(resource, ());
        seat.capabilities(state.seat_capabilities());
        if seat.version() >= 2 {
            seat.name("seat0".into());
        }
        state.seat.seats.push(seat);
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        _: &wl_seat::WlSeat,
        request: wl_seat::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_seat::Request::GetPointer { id } => {
                let scale = client
                    .get_credentials(&state.display)
                    .ok()
                    .map_or(1., |c| scrolling::factor(c.pid));
                let pointer = data_init.init(id, scale);
                state.seat.pointers.push(pointer.clone());
                state.seat_devices_changed(&pointer.id());
            }
            wl_seat::Request::GetKeyboard { id } => {
                let keyboard = data_init.init(id, ());
                state.introduce_keyboard(&keyboard);
                state.seat.keyboards.push(keyboard.clone());
                state.seat_devices_changed(&keyboard.id());
            }
            wl_seat::Request::GetTouch { id } => {
                state.seat.touch.resources.push(data_init.init(id, ()));
            }
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        seat: &wl_seat::WlSeat,
        _: &(),
    ) {
        state.seat.seats.retain(|known| known != seat);
    }
}

impl Dispatch<wl_touch::WlTouch, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &wl_touch::WlTouch,
        _: wl_touch::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        touch: &wl_touch::WlTouch,
        _: &(),
    ) {
        state.seat.touch.resources.retain(|known| known != touch);
    }
}

impl Dispatch<wl_pointer::WlPointer, f64> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        pointer: &wl_pointer::WlPointer,
        request: wl_pointer::Request,
        _: &f64,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        state.pointer_request(pointer, request);
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        pointer: &wl_pointer::WlPointer,
        _: &f64,
    ) {
        state.seat.pointers.retain(|known| known != pointer);
        state.seat_devices_changed(&pointer.id());
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &wl_keyboard::WlKeyboard,
        _: wl_keyboard::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        keyboard: &wl_keyboard::WlKeyboard,
        _: &(),
    ) {
        state.seat.keyboards.retain(|known| known != keyboard);
        state.seat_devices_changed(&keyboard.id());
    }
}

impl State {
    fn pointer_request(&mut self, pointer: &wl_pointer::WlPointer, request: wl_pointer::Request) {
        let wl_pointer::Request::SetCursor {
            surface,
            hotspot_x,
            hotspot_y,
            ..
        } = request
        else {
            return;
        };
        let focused = self
            .seat
            .pointer_focus
            .as_ref()
            .is_some_and(|focus| focus.same_client_as(&pointer.id()));
        if focused
            && !self.seat.borrowed_by_agent(&pointer.id())
            && !self.use_cursor_surface(surface, (hotspot_x, hotspot_y))
        {
            pointer.post_error(wl_pointer::Error::Role, "the surface already has a role");
        }
    }

    pub(crate) fn use_cursor_surface(
        &mut self,
        surface: Option<WlSurface>,
        hotspot: (i32, i32),
    ) -> bool {
        let Some(surface) = surface else {
            self.xwayland.cursors.given = None;
            self.set_cursor(Cursor::Hidden);
            return true;
        };
        let Some(cursor) = self.surfaces.get_mut(&surface.id()) else {
            return true;
        };
        if !matches!(cursor.role, Role::None | Role::Cursor) {
            return false;
        }
        cursor.role = Role::Cursor;
        let base_offset = cursor.offset;
        if cursor.xwayland {
            self.xwayland.cursors.given = Some(Given {
                surface: surface.id(),
                hotspot,
                base_offset,
            });
            self.show_x11_cursor();
        } else {
            self.set_cursor(Cursor::Surface {
                surface: surface.id(),
                hotspot,
                base_offset,
            });
        }
        true
    }
}
