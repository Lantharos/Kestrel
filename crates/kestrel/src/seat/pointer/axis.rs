use wayland_server::Resource;
use wayland_server::protocol::wl_pointer::{Axis, AxisRelativeDirection, AxisSource};

use crate::state::State;

pub(crate) enum AxisEvent {
    Value { time: u32, axis: u32, value: f64 },
    Source(u32),
    Stop { time: u32, axis: u32 },
    Value120 { axis: u32, value: i32 },
    Direction { axis: u32, direction: u32 },
}

impl State {
    pub(crate) fn pointer_axis(&mut self, event: AxisEvent) {
        if matches!(event, AxisEvent::Value { .. }) {
            self.corners.cancel();
            self.cancel_click();
            self.cancel_held_shortcuts();
        }
        if let AxisEvent::Source(source) = event {
            self.seat.smooth_axis = matches!(
                AxisSource::try_from(source),
                Ok(AxisSource::Finger | AxisSource::Continuous)
            );
        }
        if self.board_axis(&event) || self.workspace_scroll(&event) {
            return;
        }
        let Some(focus) = self.seat.pointer_focus.clone() else {
            return;
        };
        for pointer in self.seat.pointers_for(&focus) {
            let version = pointer.version();
            match event {
                AxisEvent::Value { time, axis, value } => {
                    if let Ok(axis) = Axis::try_from(axis) {
                        let scale = if self.seat.smooth_axis {
                            pointer.data::<f64>().copied().unwrap_or(1.)
                        } else {
                            1.
                        };
                        pointer.axis(time, axis, value * scale);
                    }
                }
                AxisEvent::Source(source) if version >= 5 => {
                    if let Ok(source) = AxisSource::try_from(source) {
                        pointer.axis_source(source);
                    }
                }
                AxisEvent::Stop { time, axis } if version >= 5 => {
                    if let Ok(axis) = Axis::try_from(axis) {
                        pointer.axis_stop(time, axis);
                    }
                }
                AxisEvent::Value120 { axis, value } if version >= 8 => {
                    if let Ok(axis) = Axis::try_from(axis) {
                        pointer.axis_value120(axis, value);
                    }
                }
                AxisEvent::Direction { axis, direction } if version >= 9 => {
                    if let (Ok(axis), Ok(direction)) = (
                        Axis::try_from(axis),
                        AxisRelativeDirection::try_from(direction),
                    ) {
                        pointer.axis_relative_direction(axis, direction);
                    }
                }
                _ => {}
            }
        }
    }

    pub(crate) fn pointer_frame(&mut self) {
        self.seat.smooth_axis = false;
        if self.workspace_scroll_frame() {
            return;
        }
        let Some(focus) = self.seat.pointer_focus.clone() else {
            return;
        };
        for pointer in self
            .seat
            .pointers_for(&focus)
            .filter(|pointer| pointer.version() >= 5)
        {
            pointer.frame();
        }
    }
}
