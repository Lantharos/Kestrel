use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use crate::seat::{Cursor, DEFAULT_SHAPE};
use crate::state::State;

impl State {
    pub(super) fn send_pointer_position(&mut self) {
        if self.seat.buttons == 0 {
            self.refocus_pointer();
        }
        let Some(focus) = self.seat.pointer_focus.clone() else {
            return;
        };
        let Some((x, y)) = self.client_pointer_position(&focus) else {
            return;
        };
        for pointer in self.seat.pointers_for(&focus) {
            pointer.motion(self.seat.moved_at, x, y);
        }
    }

    fn client_pointer_position(&self, surface: &ObjectId) -> Option<(f64, f64)> {
        self.client_position(surface, self.seat.position)
    }

    pub(crate) fn client_position(
        &self,
        surface: &ObjectId,
        (x, y): (f64, f64),
    ) -> Option<(f64, f64)> {
        let element = self
            .scene
            .elements
            .iter()
            .find(|e| e.surface == *surface && e.copy.is_none())?;
        let origin = element.origin();
        let (x, y) = element.input_point((x, y));
        let scale = f64::from(self.surface_x11_scale(surface));
        Some((
            (x - f64::from(origin.0)) * scale,
            (y - f64::from(origin.1)) * scale,
        ))
    }

    pub(crate) fn refocus_pointer(&mut self) {
        if self.seat.outside_host {
            return;
        }
        let target = self.scene.hit(&self.surfaces, self.seat.position);
        let edge = self.edge_at(target.as_ref());
        match &edge {
            Some(edge) => {
                self.set_pointer_focus(None);
                self.set_cursor(Cursor::Shape(edge.cursor()));
            }
            None => {
                if self.seat.edge.is_some() {
                    self.set_cursor(Cursor::Shape(DEFAULT_SHAPE));
                }
                self.set_pointer_focus(target);
            }
        }
        self.seat.edge = edge;
    }

    pub(crate) fn set_pointer_focus(&mut self, target: Option<ObjectId>) {
        if self.seat.pointer_focus == target {
            return;
        }
        self.cancel_click();
        let serial = self.next_serial();
        if let Some(old) = self.seat.pointer_focus.take()
            && let Some(surface) = self.surfaces.get(&old)
        {
            for pointer in self.seat.pointers_for(&old) {
                pointer.leave(serial, &surface.resource);
                if pointer.version() >= 5 {
                    pointer.frame();
                }
            }
        }
        match &target {
            Some(new) => {
                if let (Some(surface), Some((x, y))) =
                    (self.surfaces.get(new), self.client_pointer_position(new))
                {
                    for pointer in self.seat.pointers_for(new) {
                        pointer.enter(serial, &surface.resource, x, y);
                        if pointer.version() >= 5 {
                            pointer.frame();
                        }
                    }
                }
            }
            None => self.set_cursor(Cursor::Shape(DEFAULT_SHAPE)),
        }
        self.seat.pointer_focus = target;
        self.refresh_cursor_warp();
        self.update_constraints();
    }

    pub(crate) fn root_surface(&self, surface: &ObjectId) -> ObjectId {
        let mut current = surface.clone();
        while let Some(parent) = self
            .surfaces
            .get(&current)
            .and_then(|surface| surface.subsurface.as_ref())
            .map(|subsurface| subsurface.parent.clone())
        {
            current = parent;
        }
        current
    }
}
