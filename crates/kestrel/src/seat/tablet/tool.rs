use wayland_protocols::wp::tablet::zv2::server::zwp_tablet_tool_v2::ZwpTabletToolV2;
use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use crate::backend::tablet::{Axes, ToolInfo, ToolKind};
use crate::seat::Cursor;
use crate::state::State;

use super::place::curved;
use super::{Near, Tool};

const BTN_LEFT: u32 = 0x110;
const AXIS_RANGE: f64 = 65535.0;

enum Target {
    Keep,
    Tablet(ObjectId),
    Pointer,
}

impl State {
    pub(super) fn tool_near(&mut self, device: u64, time: u32, info: ToolInfo, axes: Axes) {
        if self.tablets.tool(info.id).is_none() {
            self.tablets.tools.push(Tool {
                info,
                owner: device,
                resources: Vec::new(),
                near: None,
            });
            for seat in self.tablets.seats.clone() {
                self.introduce_tool(&seat, info.id);
            }
        }
        if let Some(tool) = self.tablets.tool_mut(info.id) {
            tool.near = Some(Near {
                device,
                axes,
                focus: None,
                emulating: false,
                tip: false,
                swallowed: false,
                hidden: false,
                serial: 0,
            });
        }
        self.show_pen_cursor(false);
        self.tool_moved(info.id, time, axes);
    }

    pub(crate) fn cancel_tablet_tools(&mut self) {
        let time = self.now();
        let active: Vec<u64> = self
            .tablets
            .tools
            .iter()
            .filter(|tool| tool.near.is_some())
            .map(|tool| tool.info.id)
            .collect();
        for id in active {
            self.tool_away(id, time);
        }
    }

    pub(super) fn tool_away(&mut self, id: u64, time: u32) {
        let Some(near) = self.tablets.tool_mut(id).and_then(|tool| tool.near.take()) else {
            return;
        };
        if near.emulating && near.tip {
            self.pointer_button(time, BTN_LEFT, false);
            self.pointer_frame();
        }
        if !near.emulating
            && let Some(focus) = &near.focus
            && let Some(tool) = self.tablets.tool(id)
        {
            for resource in tool.resources_for(focus) {
                if near.tip {
                    resource.up();
                }
                resource.proximity_out();
                resource.frame(time);
            }
        }
        if !self.tablets.any_near() {
            self.hide_pen_cursor();
            if !near.emulating && self.seat.buttons == 0 {
                self.refocus_pointer();
            }
        }
    }

    pub(super) fn tool_moved(&mut self, id: u64, time: u32, axes: Axes) {
        let (Some(tool), Some(near)) = (self.tablets.tool(id), self.tablets.near(id)) else {
            return;
        };
        let Some(aim) = self.tool_aim(near.device, tool.info.kind, &axes) else {
            return;
        };
        if let Some(near) = self.tablets.near_mut(id) {
            near.axes = merged(near.axes, &axes);
        }
        if !aim.on_screen {
            self.zoom_follows(aim.position);
        }
        self.seat.position = aim.position;
        self.seat.moved_at = time;
        self.cursor_moved = true;
        self.cursor_over_captures();
        self.tool_follow(id, time, Some(axes));
    }

    fn tool_follow(&mut self, id: u64, time: u32, changed: Option<Axes>) {
        let Some(near) = self.tablets.near(id) else {
            return;
        };
        if !near.emulating && near.tip {
            if self.pointer_dragging() {
                return self.drag_motion(time, self.seat.position);
            }
            if self.windows.grab.is_some() {
                self.update_grab();
                return;
            }
        }
        match self.tool_target(id) {
            Target::Keep => {}
            Target::Tablet(surface) => {
                if near.focus.as_ref() != Some(&surface) {
                    let emulating = near.emulating;
                    self.tool_leave(id, time);
                    if emulating {
                        self.set_pointer_focus(None);
                    }
                    self.tool_enter(id, surface, time);
                    return;
                }
            }
            Target::Pointer => {
                self.tool_leave(id, time);
                if let Some(near) = self.tablets.near_mut(id) {
                    near.emulating = true;
                }
                self.show_pen_cursor(self.seat.pointer_cursor == Some(Cursor::Hidden));
            }
        }
        let Some(near) = self.tablets.near(id) else {
            return;
        };
        if near.emulating {
            self.pointer_placed(time, self.seat.position);
            self.pointer_frame();
        } else if let (Some(focus), Some(axes)) = (near.focus.clone(), changed) {
            self.send_axes(id, &focus, &axes);
            self.tool_frame(id, &focus, time);
        }
    }

    fn tool_target(&self, id: u64) -> Target {
        let Some(near) = self.tablets.near(id) else {
            return Target::Keep;
        };
        if near.tip || self.tablets.held.iter().any(|(tool, _)| *tool == id) {
            return Target::Keep;
        }
        let Some(surface) = self.scene.hit(&self.surfaces, self.seat.position) else {
            return Target::Pointer;
        };
        let speaks_tablet = self
            .tablets
            .tool(id)
            .is_some_and(|tool| tool.resources_for(&surface).next().is_some())
            && self
                .tablets
                .tablet(near.device)
                .is_some_and(|tablet| tablet.resource_for(&surface).is_some());
        if speaks_tablet {
            Target::Tablet(surface)
        } else {
            Target::Pointer
        }
    }

    fn tool_enter(&mut self, id: u64, surface: ObjectId, time: u32) {
        let serial = self.next_serial();
        let Some(near) = self.tablets.near_mut(id) else {
            return;
        };
        near.emulating = false;
        near.focus = Some(surface.clone());
        near.serial = serial;
        near.hidden = false;
        let (device, axes) = (near.device, near.axes);
        let (Some(tool), Some(tablet), Some(known)) = (
            self.tablets.tool(id),
            self.tablets.tablet(device),
            self.surfaces.get(&surface),
        ) else {
            return;
        };
        let Some(tablet) = tablet.resource_for(&surface) else {
            return;
        };
        for resource in tool.resources_for(&surface) {
            resource.proximity_in(serial, tablet, &known.resource);
        }
        self.show_pen_cursor(false);
        self.send_axes(id, &surface, &axes);
        self.tool_frame(id, &surface, time);
    }

    fn tool_leave(&mut self, id: u64, time: u32) {
        let Some(focus) = self.tablets.near_mut(id).and_then(|near| near.focus.take()) else {
            return;
        };
        if let Some(tool) = self.tablets.tool(id) {
            for resource in tool.resources_for(&focus) {
                resource.proximity_out();
                resource.frame(time);
            }
        }
    }

    fn send_axes(&self, id: u64, focus: &ObjectId, axes: &Axes) {
        let Some(tool) = self.tablets.tool(id) else {
            return;
        };
        let Some((x, y)) = self.client_position(focus, self.seat.position) else {
            return;
        };
        let curve = if tool.info.kind == ToolKind::Eraser {
            self.tablets.pen.eraser.curve
        } else {
            self.tablets.pen.pen.curve
        };
        for resource in tool.resources_for(focus) {
            send_axes(resource, (x, y), axes, curve);
        }
    }

    pub(super) fn tool_frame(&self, id: u64, focus: &ObjectId, time: u32) {
        if let Some(tool) = self.tablets.tool(id) {
            for resource in tool.resources_for(focus) {
                resource.frame(time);
            }
        }
    }

    pub(super) fn tool_tip(&mut self, id: u64, time: u32, down: bool) {
        let Some(near) = self.tablets.near(id) else {
            return;
        };
        if near.emulating {
            self.pointer_button(time, BTN_LEFT, down);
            self.pointer_frame();
            if let Some(near) = self.tablets.near_mut(id) {
                near.tip = down;
            }
            return;
        }
        let focus = near.focus.clone();
        if down {
            self.activation.pressed();
            self.cancel_held_shortcuts();
            let popup = focus
                .as_ref()
                .and_then(|focus| self.popup_over_layer(focus));
            let swallowed = popup.is_none() && self.activate_under(focus.clone());
            let serial = self.next_serial();
            if let Some(near) = self.tablets.near_mut(id) {
                near.tip = true;
                near.swallowed = swallowed;
                near.serial = serial;
            }
            let Some(focus) = focus.filter(|_| !swallowed) else {
                return;
            };
            if let Ok(client) = self.display.get_client(focus.clone()) {
                self.activation.delivered(serial, client.id());
            }
            if let Some(tool) = self.tablets.tool(id) {
                for resource in tool.resources_for(&focus) {
                    resource.down(serial);
                }
            }
            self.tool_frame(id, &focus, time);
            if let Some(popup) = popup {
                self.popup_parent_pressed(&popup);
            }
            return;
        }
        let swallowed = self.tablets.near_mut(id).is_some_and(|near| {
            near.tip = false;
            std::mem::take(&mut near.swallowed)
        });
        if self.pointer_dragging() {
            self.drop_drag();
        } else if !self.end_grab()
            && !swallowed
            && let Some(focus) = focus
        {
            if let Some(tool) = self.tablets.tool(id) {
                for resource in tool.resources_for(&focus) {
                    resource.up();
                }
            }
            self.tool_frame(id, &focus, time);
        }
        self.tool_follow(id, time, None);
    }

    pub(crate) fn tool_grab_allowed(&self, client_of: &ObjectId) -> bool {
        self.tablets.tools.iter().any(|tool| {
            tool.near.as_ref().is_some_and(|near| {
                !near.emulating
                    && (near.tip
                        || self
                            .tablets
                            .held
                            .iter()
                            .any(|(held, _)| *held == tool.info.id))
                    && near
                        .focus
                        .as_ref()
                        .is_some_and(|focus| focus.same_client_as(client_of))
            })
        })
    }

    pub(crate) fn tool_cursor(&mut self, resource: &ZwpTabletToolV2, hidden: bool) {
        let Some(id) = resource.data::<u64>().copied() else {
            return;
        };
        let Some(near) = self.tablets.near_mut(id) else {
            return;
        };
        let focused = near
            .focus
            .as_ref()
            .is_some_and(|focus| focus.same_client_as(&resource.id()));
        if !focused || near.emulating || near.hidden == hidden {
            return;
        }
        near.hidden = hidden;
        self.show_pen_cursor(hidden);
    }
}

fn merged(mut last: Axes, changed: &Axes) -> Axes {
    last.position = changed.position;
    last.delta = changed.delta;
    last.pressure = changed.pressure.or(last.pressure);
    last.distance = changed.distance.or(last.distance);
    last.tilt = changed.tilt.or(last.tilt);
    last.rotation = changed.rotation.or(last.rotation);
    last.slider = changed.slider.or(last.slider);
    last.wheel = changed.wheel;
    last
}

fn send_axes(resource: &ZwpTabletToolV2, (x, y): (f64, f64), axes: &Axes, curve: [f64; 4]) {
    resource.motion(x, y);
    if let Some(pressure) = axes.pressure {
        resource.pressure((curved(pressure, curve) * AXIS_RANGE).round() as u32);
    }
    if let Some(distance) = axes.distance {
        resource.distance((distance.clamp(0.0, 1.0) * AXIS_RANGE).round() as u32);
    }
    if let Some((tilt_x, tilt_y)) = axes.tilt {
        resource.tilt(tilt_x, tilt_y);
    }
    if let Some(rotation) = axes.rotation {
        resource.rotation(rotation);
    }
    if let Some(slider) = axes.slider {
        resource.slider((slider.clamp(-1.0, 1.0) * AXIS_RANGE).round() as i32);
    }
    if let Some((degrees, clicks)) = axes.wheel {
        resource.wheel(degrees, clicks);
    }
}
