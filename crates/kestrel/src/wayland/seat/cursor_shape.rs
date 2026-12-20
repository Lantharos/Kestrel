use wayland_protocols::wp::cursor_shape::v1::server::{
    wp_cursor_shape_device_v1, wp_cursor_shape_manager_v1,
};
use wayland_server::backend::ObjectId;
use wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use crate::seat::Cursor;
use crate::state::State;

impl GlobalDispatch<wp_cursor_shape_manager_v1::WpCursorShapeManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<wp_cursor_shape_manager_v1::WpCursorShapeManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<wp_cursor_shape_manager_v1::WpCursorShapeManagerV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
        request: wp_cursor_shape_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wp_cursor_shape_manager_v1::Request::GetPointer {
                cursor_shape_device,
                pointer,
            } => {
                data_init.init(cursor_shape_device, pointer.id());
            }
            wp_cursor_shape_manager_v1::Request::GetTabletToolV2 {
                cursor_shape_device,
                tablet_tool,
            } => {
                data_init.init(cursor_shape_device, tablet_tool.id());
            }
            _ => {}
        }
    }
}

impl Dispatch<wp_cursor_shape_device_v1::WpCursorShapeDeviceV1, ObjectId> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        device: &wp_cursor_shape_device_v1::WpCursorShapeDeviceV1,
        request: wp_cursor_shape_device_v1::Request,
        pointer: &ObjectId,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let wp_cursor_shape_device_v1::Request::SetShape { shape, .. } = request {
            let WEnum::Value(shape) = shape else {
                device.post_error(
                    wp_cursor_shape_device_v1::Error::InvalidShape,
                    "unknown cursor shape",
                );
                return;
            };
            if state.seat.borrowed_by_agent(pointer)
                || state
                    .remote
                    .agent
                    .pointers
                    .iter()
                    .any(|p| p.id() == *pointer)
            {
                return;
            }
            if state
                .seat
                .pointer_focus
                .iter()
                .chain(
                    state
                        .tablets
                        .tools
                        .iter()
                        .filter_map(|tool| tool.near.as_ref()?.focus.as_ref()),
                )
                .any(|focus| focus.same_client_as(pointer))
            {
                state.set_cursor(Cursor::Shape(shape.into()));
            }
        }
    }
}
