use wayland_client::protocol::{wl_keyboard, wl_pointer, wl_seat};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::wp::cursor_shape::v1::client::{
    wp_cursor_shape_device_v1, wp_cursor_shape_manager_v1,
};

use crate::backend::Event as HostEvent;
use crate::backend::host::state::HostState;

impl Dispatch<wl_seat::WlSeat, ()> for HostState {
    fn event(
        state: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(capabilities),
        } = event
        else {
            return;
        };
        if capabilities.contains(wl_seat::Capability::Pointer) && state.pointer.is_none() {
            let pointer = seat.get_pointer(qh, ());
            state.cursor_device = Some(state.cursor_shapes.get_pointer(&pointer, qh, ()));
            state.pointer = Some(pointer);
        }
        if capabilities.contains(wl_seat::Capability::Keyboard) && state.keyboard.is_none() {
            state.keyboard = Some(seat.get_keyboard(qh, ()));
        }
    }
}

fn raw<T: Into<u32>>(value: WEnum<T>) -> u32 {
    match value {
        WEnum::Value(value) => value.into(),
        WEnum::Unknown(value) => value,
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for HostState {
    fn event(
        state: &mut Self,
        _: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let event = match event {
            wl_pointer::Event::Enter {
                serial,
                surface,
                surface_x,
                surface_y,
            } => {
                state.enter_serial = Some(serial);
                state.pointer_output = state
                    .sizings
                    .iter()
                    .position(|sizing| sizing.surface == surface.id())
                    .unwrap_or_default() as u32;
                HostEvent::PointerEnter {
                    output: state.pointer_output,
                    x: surface_x,
                    y: surface_y,
                }
            }
            wl_pointer::Event::Leave { .. } => {
                state.enter_serial = None;
                HostEvent::PointerLeave
            }
            wl_pointer::Event::Motion {
                time,
                surface_x,
                surface_y,
            } => HostEvent::PointerMotion {
                output: state.pointer_output,
                time,
                x: surface_x,
                y: surface_y,
            },
            wl_pointer::Event::Button {
                time,
                button,
                state: pressed,
                ..
            } => HostEvent::PointerButton {
                time,
                button,
                pressed: pressed == WEnum::Value(wl_pointer::ButtonState::Pressed),
            },
            wl_pointer::Event::Axis { time, axis, value } => HostEvent::Axis {
                time,
                axis: raw(axis),
                value,
            },
            wl_pointer::Event::AxisSource { axis_source } => {
                HostEvent::AxisSource(raw(axis_source))
            }
            wl_pointer::Event::AxisStop { time, axis } => HostEvent::AxisStop {
                time,
                axis: raw(axis),
            },
            wl_pointer::Event::AxisValue120 { axis, value120 } => HostEvent::AxisValue120 {
                axis: raw(axis),
                value: value120,
            },
            wl_pointer::Event::AxisRelativeDirection { axis, direction } => {
                HostEvent::AxisDirection {
                    axis: raw(axis),
                    direction: raw(direction),
                }
            }
            wl_pointer::Event::Frame => HostEvent::PointerFrame,
            _ => return,
        };
        state.events.push(event);
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for HostState {
    fn event(
        state: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let event = match event {
            wl_keyboard::Event::Keymap { format, fd, size } => HostEvent::Keymap {
                format: raw(format),
                fd,
                size,
            },
            wl_keyboard::Event::Enter { keys, .. } => HostEvent::KeyboardEnter {
                keys: keys
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|key| u32::from_ne_bytes(*key))
                    .collect(),
            },
            wl_keyboard::Event::Leave { .. } => HostEvent::KeyboardLeave,
            wl_keyboard::Event::Key {
                time,
                key,
                state: pressed,
                ..
            } => HostEvent::Key {
                time,
                key,
                pressed: pressed == WEnum::Value(wl_keyboard::KeyState::Pressed),
            },
            wl_keyboard::Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => HostEvent::Modifiers {
                depressed: mods_depressed,
                latched: mods_latched,
                locked: mods_locked,
                group,
            },
            wl_keyboard::Event::RepeatInfo { rate, delay } => HostEvent::RepeatInfo { rate, delay },
            _ => return,
        };
        state.events.push(event);
    }
}

delegate_noop!(HostState: wp_cursor_shape_manager_v1::WpCursorShapeManagerV1);
delegate_noop!(HostState: ignore wp_cursor_shape_device_v1::WpCursorShapeDeviceV1);
