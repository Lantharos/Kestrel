use wayland_protocols::wp::tablet::zv2::server::{
    zwp_tablet_seat_v2::ZwpTabletSeatV2,
    zwp_tablet_tool_v2::{ButtonState, ZwpTabletToolV2},
    zwp_tablet_v2::ZwpTabletV2,
};
use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use crate::backend::{PenEvent, PenTool};
use crate::seat::Cursor;
use crate::state::State;

const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const BTN_MIDDLE: u32 = 0x112;
const BTN_STYLUS: u32 = 0x14b;
const BTN_STYLUS2: u32 = 0x14c;
const PRESSURE_RANGE: f64 = 65535.0;

#[derive(Clone, PartialEq)]
enum Target {
    Tablet(ObjectId),
    Pointer,
}

struct Near {
    tool: PenTool,
    target: Option<Target>,
    down: bool,
    pressure: f64,
}

#[derive(Default)]
pub(crate) struct Pens {
    pub(crate) seats: Vec<ZwpTabletSeatV2>,
    pub(crate) tablets: Vec<ZwpTabletV2>,
    pub(crate) tools: Vec<(PenTool, ZwpTabletToolV2)>,
    pub(crate) known: Vec<PenTool>,
    near: Option<Near>,
}

impl Pens {
    fn serves(&self, surface: &ObjectId) -> bool {
        self.seats
            .iter()
            .any(|seat| seat.id().same_client_as(surface))
    }

    fn tablet_for(&self, surface: &ObjectId) -> Option<&ZwpTabletV2> {
        self.tablets
            .iter()
            .find(|tablet| Resource::id(*tablet).same_client_as(surface))
    }

    fn tool_for(&self, tool: PenTool, surface: &ObjectId) -> Option<&ZwpTabletToolV2> {
        self.tools
            .iter()
            .find(|(known, resource)| *known == tool && resource.id().same_client_as(surface))
            .map(|(_, resource)| resource)
    }

    pub(crate) fn hovered(&self) -> Option<&ObjectId> {
        match self.near.as_ref()?.target.as_ref()? {
            Target::Tablet(surface) => Some(surface),
            Target::Pointer => None,
        }
    }
}

impl State {
    pub(crate) fn pen(&mut self, event: PenEvent) {
        match event {
            PenEvent::Near {
                time,
                tool,
                x,
                y,
                pressure,
            } => {
                if !self.seat.pens.known.contains(&tool) {
                    self.seat.pens.known.push(tool);
                    self.introduce_tool(tool);
                }
                self.seat.pens.near = Some(Near {
                    tool,
                    target: None,
                    down: false,
                    pressure,
                });
                self.pen_moved(time, (x, y));
            }
            PenEvent::Motion {
                time,
                x,
                y,
                pressure,
            } => {
                if let Some(near) = &mut self.seat.pens.near {
                    near.pressure = pressure;
                }
                self.pen_moved(time, (x, y));
            }
            PenEvent::Tip { time, down } => self.pen_tip(time, down),
            PenEvent::Button {
                time,
                button,
                pressed,
            } => self.pen_button(time, button, pressed),
            PenEvent::Far { time } => {
                if self.seat.pens.near.as_ref().is_some_and(|near| near.down) {
                    self.pen_tip(time, false);
                }
                self.retarget_pen(time, None);
                self.seat.pens.near = None;
            }
        }
    }

    fn pen_moved(&mut self, time: u32, (x, y): (f64, f64)) {
        let bounds = self.layout_bounds();
        let Some(near) = &self.seat.pens.near else {
            return;
        };
        if bounds.is_empty() {
            return;
        }
        let position = (
            f64::from(bounds.x0) + x * f64::from(bounds.width()),
            f64::from(bounds.y0) + y * f64::from(bounds.height()),
        );
        if !near.down {
            let target = match self.scene.hit(&self.surfaces, position) {
                Some(surface) if self.seat.pens.serves(&surface) => Target::Tablet(surface),
                _ => Target::Pointer,
            };
            self.retarget_pen(time, Some(target));
        }
        let Some(near) = &self.seat.pens.near else {
            return;
        };
        let (tool, pressure) = (near.tool, near.pressure);
        match near.target.clone() {
            Some(Target::Tablet(surface)) => {
                self.seat.position = position;
                self.seat.moved_at = time;
                self.cursor_moved = true;
                if matches!(self.seat.cursor, Cursor::Surface { .. }) {
                    self.damaged = true;
                }
                let (Some(resource), Some((x, y))) = (
                    self.seat.pens.tool_for(tool, &surface),
                    self.client_position(&surface, position),
                ) else {
                    return;
                };
                resource.motion(x, y);
                resource.pressure((pressure * PRESSURE_RANGE) as u32);
                resource.frame(time);
            }
            Some(Target::Pointer) => self.absolute_motion(time, position),
            None => {}
        }
    }

    fn retarget_pen(&mut self, time: u32, target: Option<Target>) {
        let Some(near) = &mut self.seat.pens.near else {
            return;
        };
        if near.target == target {
            return;
        }
        let tool = near.tool;
        let old = std::mem::replace(&mut near.target, target.clone());
        if let Some(Target::Tablet(surface)) = &old
            && let Some(resource) = self.seat.pens.tool_for(tool, surface)
        {
            resource.proximity_out();
            resource.frame(time);
        }
        match &target {
            Some(Target::Tablet(surface)) => {
                self.set_pointer_focus(None);
                let serial = self.next_serial();
                let pens = &self.seat.pens;
                if let (Some(resource), Some(tablet), Some(entered)) = (
                    pens.tool_for(tool, surface),
                    pens.tablet_for(surface),
                    self.surfaces.get(surface),
                ) {
                    resource.proximity_in(serial, tablet, &entered.resource);
                }
            }
            _ if matches!(old, Some(Target::Tablet(_))) => self.refocus_pointer(),
            _ => {}
        }
    }

    fn pen_tip(&mut self, time: u32, down: bool) {
        let Some(near) = &mut self.seat.pens.near else {
            return;
        };
        near.down = down;
        let tool = near.tool;
        match near.target.clone() {
            Some(Target::Tablet(surface)) => {
                if down {
                    self.activation.pressed();
                    self.activate_under(Some(surface.clone()));
                }
                let serial = self.next_serial();
                let Some(resource) = self.seat.pens.tool_for(tool, &surface) else {
                    return;
                };
                if down {
                    resource.down(serial);
                } else {
                    resource.up();
                }
                resource.frame(time);
            }
            Some(Target::Pointer) => {
                self.pointer_button(time, BTN_LEFT, down);
                self.pointer_frame();
            }
            None => {}
        }
    }

    fn pen_button(&mut self, time: u32, button: u32, pressed: bool) {
        let Some(near) = &self.seat.pens.near else {
            return;
        };
        let tool = near.tool;
        match near.target.clone() {
            Some(Target::Tablet(surface)) => {
                let serial = self.next_serial();
                let Some(resource) = self.seat.pens.tool_for(tool, &surface) else {
                    return;
                };
                let state = if pressed {
                    ButtonState::Pressed
                } else {
                    ButtonState::Released
                };
                resource.button(serial, button, state);
                resource.frame(time);
            }
            Some(Target::Pointer) => {
                let emulated = match button {
                    BTN_STYLUS => BTN_MIDDLE,
                    BTN_STYLUS2 => BTN_RIGHT,
                    other => other,
                };
                self.pointer_button(time, emulated, pressed);
                self.pointer_frame();
            }
            None => {}
        }
    }
}
