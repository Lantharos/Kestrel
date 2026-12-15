use std::sync::Mutex;

use wayland_server::Resource;
use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_data_device::WlDataDevice;
use wayland_server::protocol::wl_data_device_manager::DndAction;
use wayland_server::protocol::wl_data_offer::WlDataOffer;
use wayland_server::protocol::wl_data_source::WlDataSource;

use crate::seat::Selection;
use crate::state::State;
use crate::wayland::seat::{OfferData, SourceData};

const ACTIONS_SINCE: u32 = 3;

pub(crate) struct Drag {
    pub(crate) source: Option<WlDataSource>,
    pub(crate) origin: ObjectId,
    pub(crate) icon: Option<ObjectId>,
    pub(crate) target: Option<Target>,
    pub(crate) dropped: bool,
}

pub(crate) struct Target {
    pub(crate) surface: ObjectId,
    pub(crate) devices: Vec<WlDataDevice>,
    pub(crate) offers: Vec<WlDataOffer>,
    pub(crate) accepted: Option<String>,
    pub(crate) actions: DndAction,
    pub(crate) preferred: DndAction,
    pub(crate) chosen: DndAction,
}

impl Drag {
    pub(crate) fn source_actions(&self) -> DndAction {
        self.source
            .as_ref()
            .and_then(|source| source.data::<Mutex<SourceData>>())
            .map_or(DndAction::empty(), |data| {
                data.lock()
                    .expect("source locks are never poisoned")
                    .actions
            })
    }
}

impl State {
    pub(crate) fn start_drag(
        &mut self,
        device: &WlDataDevice,
        source: Option<WlDataSource>,
        origin: ObjectId,
        icon: Option<ObjectId>,
    ) {
        let grabbing = self.seat.buttons > 0
            && self.seat.drag.as_ref().is_none_or(|drag| drag.dropped)
            && self
                .seat
                .pointer_focus
                .as_ref()
                .is_some_and(|focus| focus.same_client_as(&device.id()));
        if !grabbing {
            if let Some(source) = source {
                source.cancelled();
            }
            return;
        }
        if let Some(stale) = self.seat.drag.take()
            && let Some(source) = stale.source
        {
            source.cancelled();
        }
        self.end_grab();
        self.set_pointer_focus(None);
        self.seat.drag = Some(Drag {
            source,
            origin,
            icon,
            target: None,
            dropped: false,
        });
        self.damaged = true;
        let time = self.seat.moved_at;
        self.drag_motion(time);
    }

    pub(crate) fn drag_motion(&mut self, time: u32) {
        if self.seat.drag.as_ref().is_none_or(|drag| drag.dropped) {
            return;
        }
        if self
            .seat
            .drag
            .as_ref()
            .is_some_and(|drag| drag.icon.is_some())
        {
            self.damaged = true;
        }
        let hit = self.scene.hit(&self.surfaces, self.seat.position);
        let current = self
            .seat
            .drag
            .as_ref()
            .and_then(|drag| drag.target.as_ref())
            .map(|target| target.surface.clone());
        if hit != current {
            self.leave_drag_target();
            if let Some(surface) = hit {
                self.enter_drag_target(surface);
            }
        }
        let Some(target) = self
            .seat
            .drag
            .as_ref()
            .and_then(|drag| drag.target.as_ref())
        else {
            return;
        };
        let Some(origin) = self.global_origin(&target.surface) else {
            return;
        };
        let (x, y) = (
            self.seat.position.0 - f64::from(origin.0),
            self.seat.position.1 - f64::from(origin.1),
        );
        for device in &target.devices {
            device.motion(time, x, y);
        }
    }

    fn enter_drag_target(&mut self, surface: ObjectId) {
        let Some(drag) = &self.seat.drag else {
            return;
        };
        let local = drag.source.is_none();
        if local && !surface.same_client_as(&drag.origin) {
            return;
        }
        let devices: Vec<WlDataDevice> = self
            .seat
            .data_devices
            .iter()
            .filter(|device| device.id().same_client_as(&surface))
            .cloned()
            .collect();
        let (Some(resource), Some(origin)) = (
            self.surfaces
                .get(&surface)
                .map(|known| known.resource.clone()),
            self.global_origin(&surface),
        ) else {
            return;
        };
        if devices.is_empty() {
            return;
        }
        let (x, y) = (
            self.seat.position.0 - f64::from(origin.0),
            self.seat.position.1 - f64::from(origin.1),
        );
        let source_actions = drag.source_actions();
        let serial = self.next_serial();
        let mut offers = Vec::new();
        for device in &devices {
            let offer = self.drag_offer(device, source_actions);
            device.enter(serial, &resource, x, y, offer.as_ref());
            offers.extend(offer);
        }
        let drag = self.seat.drag.as_mut().expect("checked above");
        drag.target = Some(Target {
            surface,
            devices,
            offers,
            accepted: None,
            actions: DndAction::empty(),
            preferred: DndAction::empty(),
            chosen: DndAction::empty(),
        });
    }

    fn drag_offer(&self, device: &WlDataDevice, actions: DndAction) -> Option<WlDataOffer> {
        let source = self.seat.drag.as_ref()?.source.clone()?;
        let offer = device
            .client()?
            .create_resource::<WlDataOffer, _, State>(
                &self.display,
                device.version(),
                OfferData {
                    source: Selection::Client(source.clone()),
                    drag: true,
                },
            )
            .ok()?;
        device.data_offer(&offer);
        for mime_type in source
            .data::<Mutex<SourceData>>()
            .map_or_else(Vec::new, |data| {
                data.lock()
                    .expect("source locks are never poisoned")
                    .mime_types
                    .clone()
            })
        {
            offer.offer(mime_type);
        }
        if offer.version() >= ACTIONS_SINCE {
            offer.source_actions(actions);
        }
        Some(offer)
    }

    fn leave_drag_target(&mut self) {
        let Some(target) = self.seat.drag.as_mut().and_then(|drag| drag.target.take()) else {
            return;
        };
        for device in &target.devices {
            device.leave();
        }
        if let Some(source) = self
            .seat
            .drag
            .as_ref()
            .and_then(|drag| drag.source.as_ref())
        {
            source.target(None);
        }
    }

    pub(crate) fn drag_accepted(&mut self, mime_type: Option<String>) {
        let Some(drag) = self.seat.drag.as_mut() else {
            return;
        };
        let Some(target) = drag.target.as_mut() else {
            return;
        };
        target.accepted.clone_from(&mime_type);
        if let Some(source) = &drag.source {
            source.target(mime_type);
        }
    }

    pub(crate) fn drag_actions(&mut self, actions: DndAction, preferred: DndAction) {
        let Some(drag) = self.seat.drag.as_mut() else {
            return;
        };
        let offered = drag.source_actions();
        let Some(target) = drag.target.as_mut() else {
            return;
        };
        target.actions = actions;
        target.preferred = preferred;
        let possible = offered & actions;
        let chosen = if possible.contains(preferred) && !preferred.is_empty() {
            preferred
        } else {
            [DndAction::Copy, DndAction::Move, DndAction::Ask]
                .into_iter()
                .find(|action| possible.contains(*action))
                .unwrap_or(DndAction::empty())
        };
        if chosen == target.chosen {
            return;
        }
        target.chosen = chosen;
        for offer in target
            .offers
            .iter()
            .filter(|offer| offer.version() >= ACTIONS_SINCE)
        {
            offer.action(chosen);
        }
        if let Some(source) = drag
            .source
            .as_ref()
            .filter(|source| source.version() >= ACTIONS_SINCE)
        {
            source.action(chosen);
        }
    }

    pub(crate) fn drop_drag(&mut self) {
        let Some(drag) = self.seat.drag.as_mut() else {
            return;
        };
        let accepted = drag.target.as_ref().is_some_and(|target| {
            let negotiated = target
                .offers
                .iter()
                .all(|offer| offer.version() < ACTIONS_SINCE)
                || !target.chosen.is_empty();
            drag.source.is_none() || (target.accepted.is_some() && negotiated)
        });
        if !accepted {
            return self.cancel_drag();
        }
        let target = drag.target.as_ref().expect("accepted drops have a target");
        for device in &target.devices {
            device.drop();
        }
        let finishes = target
            .offers
            .iter()
            .any(|offer| offer.version() >= ACTIONS_SINCE);
        if let Some(source) = drag
            .source
            .as_ref()
            .filter(|source| source.version() >= ACTIONS_SINCE)
        {
            source.dnd_drop_performed();
            if !finishes {
                source.dnd_finished();
            }
        }
        if finishes {
            drag.dropped = true;
            self.damaged |= drag.icon.take().is_some();
            self.refocus_pointer();
        } else {
            self.end_drag();
        }
    }

    pub(crate) fn cancel_drag(&mut self) {
        if self.seat.drag.is_none() {
            return;
        }
        self.leave_drag_target();
        if let Some(source) = self
            .seat
            .drag
            .as_ref()
            .and_then(|drag| drag.source.as_ref())
        {
            source.cancelled();
        }
        self.end_drag();
    }

    pub(crate) fn finish_drag(&mut self, offer: &WlDataOffer, performed: bool) {
        let ours = self.seat.drag.as_ref().is_some_and(|drag| {
            drag.dropped
                && drag
                    .target
                    .as_ref()
                    .is_some_and(|target| target.offers.contains(offer))
        });
        if !ours {
            return;
        }
        if let Some(source) = self
            .seat
            .drag
            .as_ref()
            .and_then(|drag| drag.source.as_ref())
        {
            if performed {
                source.dnd_finished();
            } else {
                source.cancelled();
            }
        }
        self.end_drag();
    }

    pub(crate) fn drag_source_gone(&mut self, source: &WlDataSource) {
        if self
            .seat
            .drag
            .as_ref()
            .is_some_and(|drag| drag.source.as_ref() == Some(source))
        {
            self.leave_drag_target();
            self.end_drag();
        }
    }

    pub(crate) fn drag_forget(&mut self, id: &ObjectId) {
        let Some(drag) = self.seat.drag.as_mut() else {
            return;
        };
        if drag.icon.as_ref() == Some(id) {
            drag.icon = None;
            self.damaged = true;
        }
        if drag
            .target
            .as_ref()
            .is_some_and(|target| target.surface == *id)
        {
            drag.target = None;
        }
    }

    fn end_drag(&mut self) {
        if let Some(drag) = self.seat.drag.take() {
            self.damaged |= drag.icon.is_some();
        }
        if self.seat.buttons == 0 {
            self.refocus_pointer();
        }
    }
}
