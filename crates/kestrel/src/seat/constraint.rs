use wayland_protocols::wp::pointer_constraints::zv1::server::{
    zwp_confined_pointer_v1::ZwpConfinedPointerV1, zwp_locked_pointer_v1::ZwpLockedPointerV1,
};
use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use crate::rect::Rect;
use crate::state::State;
use crate::surface::Region;

pub(crate) enum Bound {
    Locked(ZwpLockedPointerV1),
    Confined(ZwpConfinedPointerV1),
}

impl Bound {
    pub(crate) fn id(&self) -> ObjectId {
        match self {
            Self::Locked(locked) => locked.id(),
            Self::Confined(confined) => confined.id(),
        }
    }

    fn activated(&self) {
        match self {
            Self::Locked(locked) => locked.locked(),
            Self::Confined(confined) => confined.confined(),
        }
    }

    fn deactivated(&self) {
        match self {
            Self::Locked(locked) => locked.unlocked(),
            Self::Confined(confined) => confined.unconfined(),
        }
    }
}

pub(crate) struct Constraint {
    pub(crate) surface: ObjectId,
    pub(crate) bound: Bound,
    pub(crate) region: Option<Region>,
    pub(crate) persistent: bool,
    pub(crate) active: bool,
    pub(crate) spent: bool,
    pub(crate) hint: Option<(f64, f64)>,
}

#[derive(Clone, Copy)]
pub(crate) struct Motion {
    pub(crate) delta: (f64, f64),
    pub(crate) raw: (f64, f64),
    pub(crate) micros: u64,
}

impl State {
    pub(crate) fn update_constraints(&mut self) {
        for index in 0..self.seat.constraints.len() {
            let allowed = self.constraint_allowed(&self.seat.constraints[index]);
            let constraint = &mut self.seat.constraints[index];
            if allowed == constraint.active {
                continue;
            }
            if allowed {
                constraint.active = true;
                constraint.bound.activated();
            } else {
                self.deactivate_constraint(index);
            }
        }
    }

    fn constraint_allowed(&self, constraint: &Constraint) -> bool {
        let pointer_over = self.seat.pointer_focus.as_ref() == Some(&constraint.surface);
        let typing_into =
            self.seat.keyboard_focus.as_ref() == Some(&self.root_surface(&constraint.surface));
        !constraint.spent
            && !self.dragging()
            && pointer_over
            && typing_into
            && (constraint.active || self.pointer_in_region(constraint))
    }

    fn pointer_in_region(&self, constraint: &Constraint) -> bool {
        let Some(origin) = self.global_origin(&constraint.surface) else {
            return false;
        };
        let (x, y) = (
            self.seat.position.0 - f64::from(origin.0),
            self.seat.position.1 - f64::from(origin.1),
        );
        constraint
            .region
            .as_ref()
            .is_none_or(|region| region.contains(x, y))
    }

    pub(crate) fn deactivate_constraint(&mut self, index: usize) {
        let constraint = &mut self.seat.constraints[index];
        constraint.active = false;
        constraint.spent |= !constraint.persistent;
        constraint.bound.deactivated();
        let warp = match constraint.bound {
            Bound::Locked(_) => constraint.hint,
            Bound::Confined(_) => None,
        };
        let surface = constraint.surface.clone();
        if let (Some((x, y)), Some(origin)) = (warp, self.global_origin(&surface)) {
            self.seat.position = (f64::from(origin.0) + x, f64::from(origin.1) + y);
            self.cursor_moved = true;
        }
    }

    pub(crate) fn pointer_locked(&self) -> bool {
        self.seat
            .constraints
            .iter()
            .any(|constraint| constraint.active && matches!(constraint.bound, Bound::Locked(_)))
    }

    pub(crate) fn pointer_constrained(&self) -> bool {
        self.seat
            .constraints
            .iter()
            .any(|constraint| constraint.active)
    }

    pub(crate) fn confine(&self, (x, y): (f64, f64)) -> (f64, f64) {
        let Some(constraint) =
            self.seat.constraints.iter().find(|constraint| {
                constraint.active && matches!(constraint.bound, Bound::Confined(_))
            })
        else {
            return (x, y);
        };
        let (Some(origin), Some(size)) = (
            self.global_origin(&constraint.surface),
            self.surfaces
                .get(&constraint.surface)
                .and_then(|surface| surface.size()),
        ) else {
            return (x, y);
        };
        let surface = Rect::new(0, 0, size.0, size.1);
        let areas: Vec<Rect> = match &constraint.region {
            Some(region) => region
                .rects()
                .iter()
                .map(|rect| rect.intersect(surface))
                .filter(|rect| !rect.is_empty())
                .collect(),
            None => vec![surface],
        };
        let local = (x - f64::from(origin.0), y - f64::from(origin.1));
        let nearest = areas
            .iter()
            .map(|area| {
                (
                    local
                        .0
                        .clamp(f64::from(area.x0), f64::from(area.x1) - 1.0 / 256.0),
                    local
                        .1
                        .clamp(f64::from(area.y0), f64::from(area.y1) - 1.0 / 256.0),
                )
            })
            .min_by(|a, b| {
                let distance = |point: &(f64, f64)| (point.0 - local.0).hypot(point.1 - local.1);
                distance(a).total_cmp(&distance(b))
            });
        nearest.map_or((x, y), |point| {
            (point.0 + f64::from(origin.0), point.1 + f64::from(origin.1))
        })
    }

    pub(crate) fn send_relative_motion(&self, motion: Motion) {
        let Some(focus) = &self.seat.pointer_focus else {
            return;
        };
        let scale = f64::from(self.surface_x11_scale(focus));
        let (high, low) = ((motion.micros >> 32) as u32, motion.micros as u32);
        for relative in self
            .seat
            .relative_pointers
            .iter()
            .filter(|relative| relative.id().same_client_as(focus))
        {
            relative.relative_motion(
                high,
                low,
                motion.delta.0 * scale,
                motion.delta.1 * scale,
                motion.raw.0 * scale,
                motion.raw.1 * scale,
            );
        }
    }

    pub(crate) fn constraints_forget(&mut self, surface: &ObjectId) {
        for constraint in &mut self.seat.constraints {
            if constraint.surface == *surface {
                constraint.active = false;
                constraint.spent = true;
            }
        }
    }
}
