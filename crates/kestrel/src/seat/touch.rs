use wayland_server::Resource;
use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_seat::Capability;
use wayland_server::protocol::wl_touch::WlTouch;

use crate::backend::TouchEvent;
use crate::output::{Output, inverse, map_point};
use crate::state::State;

const BUILT_IN_PANELS: [&str; 3] = ["eDP", "LVDS", "DSI"];

struct Point {
    slot: i32,
    surface: ObjectId,
}

#[derive(Default)]
pub(crate) struct Touch {
    pub(crate) resources: Vec<WlTouch>,
    pub(crate) available: bool,
    points: Vec<Point>,
    framed: Vec<ObjectId>,
}

impl Touch {
    fn for_surface(&self, surface: &ObjectId) -> impl Iterator<Item = &WlTouch> {
        self.resources
            .iter()
            .filter(move |touch| touch.id().same_client_as(surface))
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
        if self.seat.touch.available {
            capabilities |= Capability::Touch;
        }
        capabilities
    }

    pub(crate) fn touchscreen_changed(&mut self, available: bool) {
        self.seat.touch.available = available;
        let capabilities = self.seat_capabilities();
        for seat in &self.seat.seats {
            seat.capabilities(capabilities);
        }
    }

    pub(crate) fn touch(&mut self, event: TouchEvent) {
        let placed = match event {
            TouchEvent::Down { time, slot, x, y } => {
                let Some((x, y)) = self.touch_position((x, y)) else {
                    return;
                };
                TouchEvent::Down { time, slot, x, y }
            }
            TouchEvent::Motion { time, slot, x, y } => {
                let Some((x, y)) = self.touch_position((x, y)) else {
                    return;
                };
                TouchEvent::Motion { time, slot, x, y }
            }
            event => event,
        };
        self.touch_at(placed);
    }

    pub(crate) fn touch_at(&mut self, event: TouchEvent) {
        match event {
            TouchEvent::Down { time, slot, x, y } => self.touch_down(time, slot, (x, y)),
            TouchEvent::Motion { time, slot, x, y } => {
                let position = (x, y);
                let Some(point) = self
                    .seat
                    .touch
                    .points
                    .iter()
                    .find(|point| point.slot == slot)
                else {
                    return;
                };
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
                let serial = self.next_serial();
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
            TouchEvent::Cancel => {
                let touch = &mut self.seat.touch;
                touch.framed.clear();
                for point in std::mem::take(&mut touch.points) {
                    for resource in touch.for_surface(&point.surface) {
                        resource.cancel();
                    }
                }
            }
        }
    }

    fn touch_down(&mut self, time: u32, slot: i32, position: (f64, f64)) {
        let Some(surface) = self.scene.hit(&self.surfaces, position) else {
            return;
        };
        if self.seat.touch.points.is_empty() {
            self.activate_under(Some(surface.clone()));
        }
        let (Some(resource), Some((x, y))) = (
            self.surfaces
                .get(&surface)
                .map(|known| known.resource.clone()),
            self.client_position(&surface, position),
        ) else {
            return;
        };
        let serial = self.next_serial();
        for touch in self.seat.touch.for_surface(&surface) {
            touch.down(serial, time, &resource, slot, x, y);
        }
        self.seat.touch.touched(&surface);
        self.seat.touch.points.push(Point { slot, surface });
    }

    fn touch_position(&self, position: (f64, f64)) -> Option<(f64, f64)> {
        Some(on_output(self.built_in_output()?, position))
    }

    pub(crate) fn built_in_output(&self) -> Option<&Output> {
        self.outputs
            .iter()
            .find(|output| {
                BUILT_IN_PANELS
                    .iter()
                    .any(|panel| output.info.name.starts_with(panel))
            })
            .or(self.outputs.first())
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
