use wayland_protocols::wp::pointer_constraints::zv1::server::{
    zwp_confined_pointer_v1::{self, ZwpConfinedPointerV1},
    zwp_locked_pointer_v1::{self, ZwpLockedPointerV1},
    zwp_pointer_constraints_v1::{self, Lifetime, ZwpPointerConstraintsV1},
};
use wayland_server::backend::{ClientId, ObjectId};
use wayland_server::protocol::{wl_region::WlRegion, wl_surface::WlSurface};
use wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use crate::seat::{Bound, Constraint};
use crate::state::State;
use crate::surface::Region;
use crate::wayland::core::compositor::region_snapshot;

pub(super) fn create_global(display: &DisplayHandle) {
    display.create_global::<State, ZwpPointerConstraintsV1, ()>(1, ());
}

impl GlobalDispatch<ZwpPointerConstraintsV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZwpPointerConstraintsV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<ZwpPointerConstraintsV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        constraints: &ZwpPointerConstraintsV1,
        request: zwp_pointer_constraints_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let (surface, pointer, region, lifetime, bound) = match request {
            zwp_pointer_constraints_v1::Request::LockPointer {
                id,
                surface,
                region,
                lifetime,
                pointer,
            } => (
                surface,
                pointer,
                region,
                lifetime,
                Bound::Locked(data_init.init(id, ())),
            ),
            zwp_pointer_constraints_v1::Request::ConfinePointer {
                id,
                surface,
                region,
                lifetime,
                pointer,
            } => (
                surface,
                pointer,
                region,
                lifetime,
                Bound::Confined(data_init.init(id, ())),
            ),
            _ => return,
        };
        if pointer.data::<super::tandem::Agent>().is_some()
            || state.seat.borrowed_by_agent(&pointer.id())
        {
            return;
        }
        if state
            .seat
            .constraints
            .iter()
            .any(|constraint| constraint.surface == surface.id())
        {
            constraints.post_error(
                zwp_pointer_constraints_v1::Error::AlreadyConstrained,
                "the surface already has a pointer constraint",
            );
            return;
        }
        let region = state.constraint_region(&surface, region.as_ref());
        state.seat.constraints.push(Constraint {
            surface: surface.id(),
            bound,
            region,
            persistent: lifetime == WEnum::Value(Lifetime::Persistent),
            active: false,
            spent: false,
            hint: None,
        });
        state.update_constraints();
    }
}

impl State {
    fn constraint_region(&self, surface: &WlSurface, region: Option<&WlRegion>) -> Option<Region> {
        let scale = self.surface_x11_scale(&surface.id());
        Some(region_snapshot(region?).scale_down(scale))
    }

    fn set_constraint_region(&mut self, bound: &ObjectId, region: Option<&WlRegion>) {
        let Some(index) = self.constraint_index(bound) else {
            return;
        };
        let surface = self.seat.constraints[index].surface.clone();
        let Some(surface) = self
            .surfaces
            .get(&surface)
            .map(|known| known.resource.clone())
        else {
            return;
        };
        self.seat.constraints[index].region = self.constraint_region(&surface, region);
    }

    fn constraint_index(&self, bound: &ObjectId) -> Option<usize> {
        self.seat
            .constraints
            .iter()
            .position(|constraint| constraint.bound.id() == *bound)
    }

    fn forget_constraint(&mut self, bound: &ObjectId) {
        let Some(index) = self.constraint_index(bound) else {
            return;
        };
        if self.seat.constraints[index].active {
            self.deactivate_constraint(index);
        }
        self.seat.constraints.remove(index);
    }
}

impl Dispatch<ZwpLockedPointerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        locked: &ZwpLockedPointerV1,
        request: zwp_locked_pointer_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        match request {
            zwp_locked_pointer_v1::Request::SetCursorPositionHint {
                surface_x,
                surface_y,
            } => {
                let Some(index) = state.constraint_index(&locked.id()) else {
                    return;
                };
                let surface = state.seat.constraints[index].surface.clone();
                let scale = f64::from(state.surface_x11_scale(&surface));
                state.seat.constraints[index].hint = Some((surface_x / scale, surface_y / scale));
            }
            zwp_locked_pointer_v1::Request::SetRegion { region } => {
                state.set_constraint_region(&locked.id(), region.as_ref());
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, locked: &ZwpLockedPointerV1, _: &()) {
        state.forget_constraint(&locked.id());
    }
}

impl Dispatch<ZwpConfinedPointerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        confined: &ZwpConfinedPointerV1,
        request: zwp_confined_pointer_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let zwp_confined_pointer_v1::Request::SetRegion { region } = request {
            state.set_constraint_region(&confined.id(), region.as_ref());
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, confined: &ZwpConfinedPointerV1, _: &()) {
        state.forget_constraint(&confined.id());
    }
}
