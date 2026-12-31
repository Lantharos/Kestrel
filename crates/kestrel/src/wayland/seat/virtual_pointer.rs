use wayland_protocols_wlr::virtual_pointer::v1::server::{
    zwlr_virtual_pointer_manager_v1::{self, ZwlrVirtualPointerManagerV1},
    zwlr_virtual_pointer_v1::{self, ZwlrVirtualPointerV1},
};
use wayland_server::protocol::wl_pointer::ButtonState;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, WEnum};

use crate::backend::Event;
use crate::seat::Motion;
use crate::state::State;
use crate::wayland::unconfined;

pub(crate) fn create_global(display: &DisplayHandle) {
    display.create_global::<State, ZwlrVirtualPointerManagerV1, ()>(2, ());
}

impl GlobalDispatch<ZwlrVirtualPointerManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZwlrVirtualPointerManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }
}

impl Dispatch<ZwlrVirtualPointerManagerV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwlrVirtualPointerManagerV1,
        request: zwlr_virtual_pointer_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            zwlr_virtual_pointer_manager_v1::Request::CreateVirtualPointer { id, .. }
            | zwlr_virtual_pointer_manager_v1::Request::CreateVirtualPointerWithOutput {
                id, ..
            } => {
                data_init.init(id, ());
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwlrVirtualPointerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZwlrVirtualPointerV1,
        request: zwlr_virtual_pointer_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let axis = |axis: WEnum<_>| match axis {
            WEnum::Value(axis) => u32::from(axis),
            WEnum::Unknown(axis) => axis,
        };
        let event = match request {
            zwlr_virtual_pointer_v1::Request::Motion { time, dx, dy } => Event::PointerRelative {
                time,
                motion: Motion {
                    delta: (dx, dy),
                    raw: (dx, dy),
                    micros: u64::from(time) * 1000,
                },
            },
            zwlr_virtual_pointer_v1::Request::MotionAbsolute {
                time,
                x,
                y,
                x_extent,
                y_extent,
            } => Event::PointerAbsolute {
                time,
                x: f64::from(x) / f64::from(x_extent.max(1)),
                y: f64::from(y) / f64::from(y_extent.max(1)),
            },
            zwlr_virtual_pointer_v1::Request::Button {
                time,
                button,
                state: pressed,
            } => Event::PointerButton {
                time,
                button,
                pressed: pressed == WEnum::Value(ButtonState::Pressed),
            },
            zwlr_virtual_pointer_v1::Request::Axis {
                time,
                axis: chosen,
                value,
            } => Event::Axis {
                time,
                axis: axis(chosen),
                value,
            },
            zwlr_virtual_pointer_v1::Request::AxisSource { axis_source } => {
                Event::AxisSource(match axis_source {
                    WEnum::Value(source) => u32::from(source),
                    WEnum::Unknown(source) => source,
                })
            }
            zwlr_virtual_pointer_v1::Request::AxisStop { time, axis: chosen } => Event::AxisStop {
                time,
                axis: axis(chosen),
            },
            zwlr_virtual_pointer_v1::Request::AxisDiscrete {
                time,
                axis: chosen,
                value,
                discrete,
            } => {
                state.inject(Event::AxisValue120 {
                    axis: axis(chosen),
                    value: discrete * 120,
                });
                Event::Axis {
                    time,
                    axis: axis(chosen),
                    value,
                }
            }
            zwlr_virtual_pointer_v1::Request::Frame => Event::PointerFrame,
            _ => return,
        };
        state.inject(event);
    }
}
