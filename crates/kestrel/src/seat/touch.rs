mod screens;
use wayland_server::Resource;
use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_seat::Capability;
use wayland_server::protocol::wl_touch::WlTouch;

use crate::backend::TouchEvent;
use crate::output::{Output, inverse, map_point};
use crate::state::State;

#[derive(Clone)]
pub(super) struct Point {
    serial: u32,
    down: (f64, f64),
    pub(super) time: u32,
    pub(super) position: (f64, f64),
    pub(super) slot: i32,
    surface: ObjectId,
}

#[derive(Default)]
pub(crate) struct Touch {
    pub(crate) resources: Vec<WlTouch>,
    pub(crate) direct_outputs: String,
    screens: Vec<screens::Touchscreen>,
    points: Vec<Point>,
    framed: Vec<ObjectId>,
}

impl Touch {
    fn for_surface(&self, surface: &ObjectId) -> impl Iterator<Item = &WlTouch> {
        self.resources
            .iter()
            .filter(move |touch| touch.id().same_client_as(surface))
    }

    pub(super) fn holding(&self, serial: u32, client_of: &ObjectId) -> Option<Point> {
        self.points
            .iter()
            .find(|point| point.serial == serial && point.surface.same_client_as(client_of))
            .cloned()
    }

    fn touched(&mut self, surface: &ObjectId) {
        if !self
            .framed
            .iter()
            .any(|framed| framed.same_client_as(surface))
        {
            self.framed.push(surface.clone());
        }
    }
}

impl State {
    pub(crate) fn seat_capabilities(&self) -> Capability {
        let mut capabilities = Capability::Pointer | Capability::Keyboard;
        if !self.seat.touch.screens.is_empty() {
            capabilities |= Capability::Touch;
        }
        capabilities
    }

    pub(crate) fn touch(&mut self, mut event: TouchEvent) {
        if let TouchEvent::Down { device, x, y, .. } | TouchEvent::Motion { device, x, y, .. } =
            &mut event
        {
            let Some(output) = self.touchscreen_output(*device) else {
                return;
            };
            (*x, *y) = self.beneath_zoom(output.rect(), on_output(output, (*x, *y)));
        }
        self.touch_at(event);
    }

    pub(crate) fn touch_at(&mut self, event: TouchEvent) {
        self.admin_touch(&event);
        if matches!(event, TouchEvent::Down { .. }) {
            self.activation.pressed();
        }
        if self.board_touch(event) {
            return;
        }
        if let Some(held) = self.touch_grab() {
            match event {
                TouchEvent::Motion { slot, x, y, .. } if held == slot => {
                    self.update_grab_at((x, y));
                    return;
                }
                TouchEvent::Up { slot, .. } if held == slot => {
                    self.finish_grab(false);
                    return;
                }
                TouchEvent::Cancel => {
                    self.finish_grab(true);
                }
                TouchEvent::Down { .. } => return,
                _ => {}
            }
        }
        if let Some(held) = self.touch_drag() {
            match event {
                TouchEvent::Motion {
                    time, slot, x, y, ..
                } if held == slot => {
                    self.drag_motion(time, (x, y));
                    return;
                }
                TouchEvent::Up { slot, .. } if held == slot => {
                    self.drop_drag();
                    return;
                }
                TouchEvent::Down { .. } => return,
                _ => {}
            }
        }
        if self.visual_touch(&event) {
            return;
        }
        match event {
            TouchEvent::Down {
                time, slot, x, y, ..
            } => self.touch_down(time, slot, (x, y)),
            TouchEvent::Motion {
                time, slot, x, y, ..
            } => {
                let position = (x, y);
                let Some(point) = self
                    .seat
                    .touch
                    .points
                    .iter_mut()
                    .find(|point| point.slot == slot)
                else {
                    return;
                };
                point.time = time;
                point.position = position;
                let surface = point.surface.clone();
                let Some((x, y)) = self.client_position(&surface, position) else {
                    return;
                };
                for touch in self.seat.touch.for_surface(&surface) {
                    touch.motion(time, slot, x, y);
                }
                self.seat.touch.touched(&surface);
            }
            TouchEvent::Up { time, slot } => {
                let points = &mut self.seat.touch.points;
                let Some(index) = points.iter().position(|point| point.slot == slot) else {
                    return;
                };
                let surface = points.swap_remove(index).surface;
                let serial = self.touch_serial(&surface);
                for touch in self.seat.touch.for_surface(&surface) {
                    touch.up(serial, time, slot);
                }
                self.seat.touch.touched(&surface);
            }
            TouchEvent::Frame => {
                let touch = &mut self.seat.touch;
                for surface in std::mem::take(&mut touch.framed) {
                    for resource in touch.for_surface(&surface) {
                        resource.frame();
                    }
                }
            }
            TouchEvent::Cancel => self.cancel_client_touches(),
        }
    }

    pub(crate) fn cancel_client_touches(&mut self) {
        if self.touch_drag().is_some() {
            self.cancel_drag();
        }
        let touch = &mut self.seat.touch;
        touch.framed.clear();
        for point in std::mem::take(&mut touch.points) {
            for resource in touch.for_surface(&point.surface) {
                resource.cancel();
            }
        }
    }

    fn touch_serial(&mut self, surface: &ObjectId) -> u32 {
        let serial = self.next_serial();
        if let Ok(client) = self.display.get_client(surface.clone()) {
            self.activation.delivered(serial, client.id());
        }
        serial
    }

    fn touch_down(&mut self, time: u32, slot: i32, position: (f64, f64)) {
        self.cancel_held_shortcuts();
        let first = self.seat.touch.points.is_empty();
        let target = self.scene.hit(&self.surfaces, position);
        if !self.lock.locked
            && self.windows.grab.is_none()
            && first
            && let Some(edge) = self.resize_edge_at(target.as_ref(), position)
        {
            self.focus(Some(edge.window.clone()));
            self.resize_at(&edge.window, edge.edges, position, Some(slot));
            return;
        }
        let popup = target
            .as_ref()
            .filter(|_| first)
            .and_then(|surface| self.popup_over_layer(surface));
        if first && popup.is_none() && self.activate_under(target.clone()) {
            return;
        }
        let Some(surface) = target else {
            return;
        };
        let (Some(resource), Some((x, y))) = (
            self.surfaces
                .get(&surface)
                .map(|known| known.resource.clone()),
            self.client_position(&surface, position),
        ) else {
            return;
        };
        let serial = self.touch_serial(&surface);
        for touch in self.seat.touch.for_surface(&surface) {
            touch.down(serial, time, &resource, slot, x, y);
        }
        self.seat.touch.touched(&surface);
        self.seat.touch.points.push(Point {
            serial,
            down: position,
            time,
            position,
            slot,
            surface,
        });
        if let Some(popup) = popup {
            self.popup_parent_pressed(&popup);
        }
    }

    pub(crate) fn grab_touch(
        &mut self,
        window: &ObjectId,
        source: &ObjectId,
        serial: u32,
        edges: Option<u32>,
    ) -> bool {
        if self.lock.locked || self.windows.grab.is_some() || self.dragging() {
            return false;
        }
        let Some(point) =
            self.seat.touch.points.iter().find(|point| {
                point.serial == serial && self.root_surface(&point.surface) == *source
            })
        else {
            return false;
        };
        let (slot, down, position) = (point.slot, point.down, point.position);
        match edges {
            Some(edges) => self.resize_at(window, edges, down, Some(slot)),
            None => self.move_at(window, down, Some(slot)),
        }
        if self.touch_grab() == Some(slot) {
            self.withdraw_touches(source);
            self.update_grab_at(position);
        }
        true
    }

    pub(super) fn withdraw_touches(&mut self, client_of: &ObjectId) {
        let touch = &mut self.seat.touch;
        for resource in touch.for_surface(client_of) {
            resource.cancel();
        }
        touch
            .points
            .retain(|point| !point.surface.same_client_as(client_of));
        touch
            .framed
            .retain(|surface| !surface.same_client_as(client_of));
    }

    pub(crate) fn touch_forget(&mut self, surface: &ObjectId) {
        self.seat
            .touch
            .points
            .retain(|point| &point.surface != surface);
    }
}

pub(crate) fn on_output(output: &Output, (x, y): (f64, f64)) -> (f64, f64) {
    let rect = output.rect();
    let (x, y) = map_point(inverse(output.transform), (x, y), (1.0, 1.0));
    (
        f64::from(rect.x0) + x * f64::from(rect.width()),
        f64::from(rect.y0) + y * f64::from(rect.height()),
    )
}
