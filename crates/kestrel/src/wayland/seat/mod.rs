mod cursor_shape;
mod data_device;

pub(crate) use data_device::{OfferData, SourceData};

use wayland_protocols::wp::cursor_shape::v1::server::wp_cursor_shape_manager_v1::WpCursorShapeManagerV1;
use wayland_server::protocol::{wl_data_device_manager, wl_keyboard, wl_pointer, wl_seat};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::seat::Cursor;
use crate::state::State;
use crate::surface::Role;

pub(crate) fn create_globals(display: &DisplayHandle) {
    display.create_global::<State, wl_seat::WlSeat, ()>(9, ());
    display.create_global::<State, WpCursorShapeManagerV1, ()>(1, ());
    display.create_global::<State, wl_data_device_manager::WlDataDeviceManager, ()>(3, ());
}

impl GlobalDispatch<wl_seat::WlSeat, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<wl_seat::WlSeat>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let seat = data_init.init(resource, ());
        seat.capabilities(wl_seat::Capability::Pointer | wl_seat::Capability::Keyboard);
        if seat.version() >= 2 {
            seat.name("seat0".into());
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &wl_seat::WlSeat,
        request: wl_seat::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_seat::Request::GetPointer { id } => {
                let pointer = data_init.init(id, ());
                state.seat.pointers.push(pointer);
            }
            wl_seat::Request::GetKeyboard { id } => {
                let keyboard = data_init.init(id, ());
                state.introduce_keyboard(&keyboard);
                state.seat.keyboards.push(keyboard);
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        pointer: &wl_pointer::WlPointer,
        request: wl_pointer::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let wl_pointer::Request::SetCursor {
            surface,
            hotspot_x,
            hotspot_y,
            ..
        } = request
        else {
            return;
        };
        let focused = state
            .seat
            .pointer_focus
            .as_ref()
            .is_some_and(|focus| focus.same_client_as(&pointer.id()));
        if !focused {
            return;
        }
        let Some(surface) = surface else {
            state.set_cursor(Cursor::Hidden);
            return;
        };
        let Some(cursor) = state.surfaces.get_mut(&surface.id()) else {
            return;
        };
        if !matches!(cursor.role, Role::None | Role::Cursor) {
            pointer.post_error(wl_pointer::Error::Role, "the surface already has a role");
            return;
        }
        cursor.role = Role::Cursor;
        let base_offset = cursor.offset;
        state.set_cursor(Cursor::Surface {
            surface: surface.id(),
            hotspot: (hotspot_x, hotspot_y),
            base_offset,
        });
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        pointer: &wl_pointer::WlPointer,
        _: &(),
    ) {
        state.seat.pointers.retain(|known| known != pointer);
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
    }
}
