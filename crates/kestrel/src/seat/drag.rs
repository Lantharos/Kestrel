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
use crate::wayland::strings::LONGEST_NAME;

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
        let held = self.seat.buttons > 0
            && self
                .seat
                .pointer_focus
                .as_ref()
                .is_some_and(|focus| focus.same_client_as(&device.id()));
        let grabbing = self.seat.drag.as_ref().is_none_or(|drag| drag.dropped)
            && (held || self.tool_grab_allowed(&device.id()));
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
        let Some((x, y)) = self.client_position(&target.surface, self.seat.position) else {
            return;
        };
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
        let (Some(resource), Some((x, y))) = (
            self.surfaces
                .get(&surface)
                .map(|known| known.resource.clone()),
            self.client_position(&surface, self.seat.position),
        ) else {
            return;
        };
        if devices.is_empty() {
            return;
        }
        let source_actions = drag.source_actions();
        let serial = self.next_serial();
        let mut offers = Vec::new();
        for device in &devices {
            let offer = self.drag_offer(device, source_actions, false);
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

    fn drag_offer(
        &self,
        device: &WlDataDevice,
        actions: DndAction,
        agent: bool,
    ) -> Option<WlDataOffer> {
        let drag = if agent {
            &self.remote.agent.drag
        } else {
            &self.seat.drag
        };
        let source = drag.as_ref()?.source.clone()?;
        let offer = device
            .client()?
            .create_resource::<WlDataOffer, _, State>(
                &self.display,
                device.version(),
                OfferData {
                    agent,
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

    fn offered_drag(&mut self, offer: &WlDataOffer) -> Option<&mut Drag> {
        let agent = offer.data::<OfferData>()?.agent;
        let drag = if agent {
            self.remote.agent.drag.as_mut()?
        } else {
            self.seat.drag.as_mut()?
        };
        drag.target.as_ref()?.offers.contains(offer).then_some(drag)
    }
    pub(crate) fn drag_accepted(&mut self, offer: &WlDataOffer, mime_type: Option<String>) {
        let Some(drag) = self.offered_drag(offer) else {
            return;
        };
        let Some(target) = drag.target.as_mut() else {
            return;
        };
        let mime_type = mime_type.filter(|mime_type| mime_type.len() <= LONGEST_NAME);
        target.accepted.clone_from(&mime_type);
        if let Some(source) = &drag.source {
            source.target(mime_type);
        }
    }

    pub(crate) fn drag_actions(
        &mut self,
        offer: &WlDataOffer,
        actions: DndAction,
        preferred: DndAction,
    ) {
        let Some(drag) = self.offered_drag(offer) else {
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
        self.complete_drop(false)
    }
    pub(crate) fn complete_drop(&mut self, agent: bool) {
        let Some(drag) = (if agent {
            self.remote.agent.drag.as_mut()
        } else {
            self.seat.drag.as_mut()
        }) else {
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
            if agent {
                return self.cancel_agent_drag();
            }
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
            if !agent {
                self.refocus_pointer();
            }
        } else if agent {
            self.remote.agent.drag = None;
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
        let Some(drag) = self.offered_drag(offer).filter(|d| d.dropped) else {
            return;
        };
        if let Some(source) = &drag.source {
            if performed {
                source.dnd_finished();
            } else {
                source.cancelled();
            }
        }
        if offer.data::<OfferData>().is_some_and(|d| d.agent) {
            self.remote.agent.drag = None;
        } else {
            self.end_drag();
        }
    }

    pub(crate) fn drag_source_gone(&mut self, source: &WlDataSource) {
        if self
            .remote
            .agent
            .drag
            .as_ref()
            .is_some_and(|d| d.source.as_ref() == Some(source))
        {
            self.cancel_agent_drag()
        }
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

    pub(crate) fn cancel_agent_drag(&mut self) {
        let Some(drag) = self.remote.agent.drag.take() else {
            return;
        };
        if let Some(target) = drag.target {
            for device in target.devices {
                device.leave()
            }
        }
        if let Some(source) = drag.source {
            source.cancelled()
        }
    }

    pub(crate) fn agent_drag_motion(&mut self, surface: &ObjectId, time: u32, x: f64, y: f64) {
        let Some(drag) = self.remote.agent.drag.as_mut().filter(|d| !d.dropped) else {
            return;
        };
        if let Some(target) = &drag.target
            && target.surface == *surface
        {
            for device in &target.devices {
                device.motion(time, x, y)
            }
            return;
        }
        if let Some(old) = drag.target.take() {
            for device in old.devices {
                device.leave()
            }
        }
        let actions = drag.source_actions();
        let devices = if self.seat.borrowed.is_some() {
            &self.seat.data_devices
        } else {
            &self.remote.agent.devices
        };
        let devices: Vec<_> = devices
            .iter()
            .filter(|d| d.id().same_client_as(surface))
            .cloned()
            .collect();
        if devices.is_empty() {
            return;
        }
        let serial = self.next_serial();
        let Some(s) = self.surfaces.get(surface) else {
            return;
        };
        let mut offers = Vec::new();
        for device in &devices {
            let offer = self.drag_offer(device, actions, true);
            device.enter(serial, &s.resource, x, y, offer.as_ref());
            offers.extend(offer);
        }
        self.remote.agent.drag.as_mut().expect("active drag").target = Some(Target {
            surface: surface.clone(),
            devices,
            offers,
            accepted: None,
            actions: DndAction::empty(),
            preferred: DndAction::empty(),
            chosen: DndAction::empty(),
        });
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
