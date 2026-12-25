use std::os::fd::OwnedFd;

use wayland_server::Resource;
use wayland_server::protocol::wl_data_device_manager::DndAction;
use wayland_server::protocol::wl_data_offer::WlDataOffer;

use crate::seat::{Drag, DragSource, Target};
use crate::state::State;
use crate::xwayland::selection::NONE;
use crate::xwayland::selection::drag::{ACCEPTED, EVERY_POSITION, MORE_TYPES};
use crate::xwayland::wm::Wm;

pub(super) struct Outside {
    source: u32,
    offered: Vec<(String, u32)>,
    dropped: bool,
}

impl Wm {
    fn answer(&self, source: u32, action: DndAction) {
        let accepted = if action.is_empty() { 0 } else { ACCEPTED };
        self.tell(
            source,
            self.atoms.XdndStatus,
            [
                self.selections.drags.cover,
                accepted | EVERY_POSITION,
                0,
                0,
                self.atoms.action(action),
            ],
        );
    }

    pub(super) fn finish_outside(&mut self, action: DndAction) {
        let drags = &mut self.selections.drags;
        let cover = drags.cover;
        if let Some(outside) = drags.outside.take_if(|outside| outside.dropped) {
            let accepted = if action.is_empty() { 0 } else { ACCEPTED };
            self.tell(
                outside.source,
                self.atoms.XdndFinished,
                [cover, accepted, self.atoms.action(action), 0, 0],
            );
        }
        self.selections.drags.outside = None;
    }
}

impl State {
    pub(crate) fn x11_drag_owner(&mut self, owner: u32) {
        let held = self.seat.buttons > 0
            && self
                .seat
                .pointer_focus
                .as_ref()
                .and_then(|focus| self.surfaces.get(focus))
                .is_some_and(|surface| surface.xwayland);
        let Some(wm) = &mut self.xwayland.wm else {
            return;
        };
        if owner == wm.window {
            return;
        }
        wm.selections.drags.owned = false;
        if owner == NONE {
            return self.abandon_x11_drag();
        }
        if held {
            self.replace_drag();
        }
        if let Some(wm) = &mut self.xwayland.wm {
            wm.selections.drags.held = held;
        }
        self.follow_x11_drag();
    }

    pub(crate) fn follow_x11_drag(&mut self) {
        let Some(wm) = &self.xwayland.wm else {
            return;
        };
        if !wm.selections.drags.held {
            return;
        }
        let waiting = self.seat.buttons == 0 && wm.selections.drags.outside.is_some();
        if waiting {
            return;
        }
        if self.seat.buttons == 0 || self.lock.locked {
            return self.abandon_x11_drag();
        }
        let outside = self
            .scene
            .hit(&self.surfaces, self.seat.position)
            .and_then(|surface| self.surfaces.get(&surface))
            .is_some_and(|surface| !surface.xwayland);
        if let Some(wm) = &mut self.xwayland.wm {
            wm.cover(outside);
        }
    }

    pub(crate) fn abandon_x11_drag(&mut self) {
        let held = self
            .xwayland
            .wm
            .as_ref()
            .is_some_and(|wm| wm.selections.drags.held);
        if !held {
            return;
        }
        if self.dragging_from_x11() {
            self.cancel_drag();
        } else {
            self.close_x11_drag(DndAction::empty());
        }
    }

    pub(super) fn x11_drag_entered(&mut self, data: [u32; 5]) {
        let Some(wm) = &mut self.xwayland.wm else {
            return;
        };
        if !wm.selections.drags.held {
            return;
        }
        let types = if data[1] & MORE_TYPES != 0 {
            wm.atoms_in(data[0], wm.atoms.XdndTypeList)
        } else {
            data[2..]
                .iter()
                .copied()
                .filter(|&kind| kind != NONE)
                .collect()
        };
        wm.selections.drags.outside = Some(Outside {
            source: data[0],
            offered: wm.mime_types_of(&types),
            dropped: false,
        });
    }

    pub(super) fn x11_drag_moved(&mut self, data: [u32; 5]) {
        let Some(wm) = &self.xwayland.wm else {
            return;
        };
        let action = wm.atoms.named_action(data[4]);
        let mime_types = wm
            .selections
            .drags
            .outside
            .as_ref()
            .filter(|outside| outside.source == data[0] && !outside.dropped)
            .map(|outside| {
                outside
                    .offered
                    .iter()
                    .map(|(mime, _)| mime.clone())
                    .collect()
            });
        let (Some(mime_types), Some(origin), false) = (
            mime_types,
            self.seat.pointer_focus.clone(),
            self.lock.locked || self.seat.buttons == 0,
        ) else {
            return self.answer_x11_position(data[0]);
        };
        if self.dragging_from_x11() {
            self.offer_x11_action(action);
        } else {
            self.seat.drag = Some(Drag {
                source: Some(DragSource::X11(mime_types, action)),
                origin,
                icon: None,
                target: None,
                dropped: false,
            });
            self.drag_motion(self.seat.moved_at);
        }
        self.answer_x11_position(data[0]);
    }

    fn offer_x11_action(&mut self, action: DndAction) {
        let Some(drag) = &mut self.seat.drag else {
            return;
        };
        let Some(DragSource::X11(_, actions)) = &mut drag.source else {
            return;
        };
        if std::mem::replace(actions, action) == action {
            return;
        }
        let Some(target) = &drag.target else {
            return;
        };
        let (wanted, preferred) = (target.actions, target.preferred);
        let offers: Vec<WlDataOffer> = target.offers.clone();
        for offer in offers.iter().filter(|offer| offer.version() >= 3) {
            offer.source_actions(action);
        }
        if let Some(offer) = offers.first() {
            self.drag_actions(offer, wanted, preferred);
        }
    }

    pub(super) fn x11_drag_left(&mut self, source: u32) {
        let Some(wm) = &mut self.xwayland.wm else {
            return;
        };
        let left = wm
            .selections
            .drags
            .outside
            .take_if(|outside| outside.source == source && !outside.dropped);
        if left.is_none() {
            return;
        }
        if self.dragging_from_x11() {
            self.leave_drag_target();
            self.seat.drag = None;
        }
        self.follow_x11_drag();
    }

    pub(super) fn x11_drag_dropped(&mut self, source: u32) {
        let Some(wm) = &mut self.xwayland.wm else {
            return;
        };
        let Some(outside) = wm
            .selections
            .drags
            .outside
            .as_mut()
            .filter(|outside| outside.source == source)
        else {
            return;
        };
        outside.dropped = true;
        if self.dragging_from_x11() {
            self.drop_drag();
        } else {
            self.close_x11_drag(DndAction::empty());
        }
    }

    fn answer_x11_position(&self, source: u32) {
        let action = self
            .seat
            .drag
            .as_ref()
            .filter(|_| self.dragging_from_x11())
            .and_then(|drag| drag.target.as_ref())
            .map_or(DndAction::empty(), Target::action);
        if let Some(wm) = &self.xwayland.wm {
            wm.answer(source, action);
        }
    }

    pub(crate) fn answer_x11_drag(&self) {
        let source = self
            .xwayland
            .wm
            .as_ref()
            .and_then(|wm| wm.selections.drags.outside.as_ref())
            .map(|outside| outside.source);
        if let Some(source) = source.filter(|_| self.dragging_from_x11()) {
            self.answer_x11_position(source);
        }
    }

    pub(crate) fn receive_x11_drag(&mut self, mime_type: String, fd: OwnedFd) {
        let Some(wm) = &mut self.xwayland.wm else {
            return;
        };
        let target = wm.selections.drags.outside.as_ref().and_then(|outside| {
            outside
                .offered
                .iter()
                .find(|(offered, _)| *offered == mime_type)
                .map(|&(_, target)| target)
        });
        if let Some(target) = target {
            wm.request(wm.atoms.XdndSelection, target, fd);
        }
    }
}
