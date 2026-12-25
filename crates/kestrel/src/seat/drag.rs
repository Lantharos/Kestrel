mod agent;
mod source;

use wayland_server::Resource;
use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_data_device::WlDataDevice;
use wayland_server::protocol::wl_data_device_manager::DndAction;
use wayland_server::protocol::wl_data_offer::WlDataOffer;
use wayland_server::protocol::wl_data_source::WlDataSource;

use crate::state::State;
use crate::wayland::seat::OfferData;
use crate::wayland::strings::LONGEST_NAME;
pub(crate) use source::DragSource;

const ACTIONS_SINCE: u32 = 3;

pub(crate) struct Drag {
    pub(crate) source: Option<DragSource>,
    pub(crate) origin: ObjectId,
    pub(crate) icon: Option<ObjectId>,
    pub(crate) slot: Option<i32>,
    pub(crate) position: (f64, f64),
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
    pub(crate) fn new(source: Option<DragSource>, origin: ObjectId, position: (f64, f64)) -> Self {
        Self {
            source,
            origin,
            icon: None,
            slot: None,
            position,
            target: None,
            dropped: false,
        }
    }

    pub(crate) fn source_actions(&self) -> DndAction {
        self.source
            .as_ref()
            .map_or(DndAction::empty(), DragSource::actions)
    }
}

impl Target {
    pub(crate) fn new(
        surface: ObjectId,
        devices: Vec<WlDataDevice>,
        offers: Vec<WlDataOffer>,
    ) -> Self {
        Self {
            surface,
            devices,
            offers,
            accepted: None,
            actions: DndAction::empty(),
            preferred: DndAction::empty(),
            chosen: DndAction::empty(),
        }
    }

    pub(crate) fn action(&self) -> DndAction {
        let decides = self.offers.is_empty()
            || self
                .offers
                .iter()
                .any(|offer| offer.version() >= ACTIONS_SINCE);
        match self.accepted {
            Some(_) if decides => self.chosen,
            Some(_) => DndAction::Copy,
            None => DndAction::empty(),
        }
    }
}

impl State {
    pub(crate) fn start_drag(
        &mut self,
        device: &WlDataDevice,
        source: Option<WlDataSource>,
        origin: ObjectId,
        icon: Option<ObjectId>,
        serial: u32,
    ) {
        let touch = self.seat.touch.holding(serial, &device.id());
        let held = self.seat.buttons > 0
            && self
                .seat
                .pointer_focus
                .as_ref()
                .is_some_and(|focus| focus.same_client_as(&device.id()));
        let grabbing = self.seat.drag.as_ref().is_none_or(|drag| drag.dropped)
            && (touch.is_some() || held || self.tool_grab_allowed(&device.id()));
        if !grabbing {
            if let Some(source) = source {
                source.cancelled();
            }
            return;
        }
        self.replace_drag();
        self.end_grab();
        let (slot, time, position) = match touch {
            Some(point) => {
                self.withdraw_touches(&origin);
                (Some(point.slot), point.time, point.position)
            }
            None => {
                self.set_pointer_focus(None);
                (None, self.seat.moved_at, self.seat.position)
            }
        };
        self.seat.drag = Some(Drag {
            icon,
            slot,
            ..Drag::new(source.map(DragSource::Client), origin, position)
        });
        self.damaged = true;
        self.drag_motion(time, position);
    }

    pub(crate) fn replace_drag(&mut self) {
        if let Some(stale) = self.seat.drag.take() {
            if let Some(source) = stale.source {
                source.cancelled();
            }
            self.close_x11_drag(DndAction::empty());
        }
    }

    pub(crate) fn drag_motion(&mut self, time: u32, position: (f64, f64)) {
        if self.dragging_from_x11() && self.seat.buttons == 0 {
            return;
        }
        let Some(drag) = self.seat.drag.as_mut().filter(|drag| !drag.dropped) else {
            return;
        };
        drag.position = position;
        self.seat.moved_at = time;
        self.damaged |= drag.icon.is_some();
        let current = drag.target.as_ref().map(|target| target.surface.clone());
        let hit = self.scene.hit(&self.surfaces, position);
        if hit != current {
            self.leave_drag_target();
            if let Some(surface) = hit {
                self.enter_drag_target(surface, position);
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
        let Some((x, y)) = self.client_position(&target.surface, position) else {
            return;
        };
        for device in &target.devices {
            device.motion(time, x, y);
        }
        self.move_over_x11(time, (x, y));
    }

    fn enter_drag_target(&mut self, surface: ObjectId, position: (f64, f64)) {
        let Some(drag) = &self.seat.drag else {
            return;
        };
        let local = drag.source.is_none();
        if local && !surface.same_client_as(&drag.origin) {
            return;
        }
        let source_actions = drag.source_actions();
        if self.enter_x11_target(&surface) {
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
            self.client_position(&surface, position),
        ) else {
            return;
        };
        if devices.is_empty() {
            return;
        }
        let serial = self.next_serial();
        let mut offers = Vec::new();
        for device in &devices {
            let offer = self.drag_offer(device, source_actions, false);
            device.enter(serial, &resource, x, y, offer.as_ref());
            offers.extend(offer);
        }
        let drag = self.seat.drag.as_mut().expect("checked above");
        drag.target = Some(Target::new(surface, devices, offers));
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
        let offered = drag.as_ref()?.source.as_ref()?.offer();
        let offer = device
            .client()?
            .create_resource::<WlDataOffer, _, State>(
                &self.display,
                device.version(),
                OfferData {
                    agent,
                    source: offered.clone(),
                    drag: true,
                },
            )
            .ok()?;
        device.data_offer(&offer);
        for mime_type in offered.mime_types() {
            offer.offer(mime_type);
        }
        if offer.version() >= ACTIONS_SINCE {
            offer.source_actions(actions);
        }
        Some(offer)
    }

    pub(crate) fn leave_drag_target(&mut self) {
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
        self.leave_x11_target();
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
        self.answer_x11_drag();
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
        if let Some(source) = &drag.source {
            source.action(chosen);
        }
        self.answer_x11_drag();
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
        let accepted = drag
            .target
            .as_ref()
            .is_some_and(|target| drag.source.is_none() || !target.action().is_empty());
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
        let finishes = target.devices.is_empty()
            || target
                .offers
                .iter()
                .any(|offer| offer.version() >= ACTIONS_SINCE);
        if let Some(source) = &drag.source {
            source.dropped();
            if !finishes {
                source.finished();
            }
        }
        if finishes {
            drag.dropped = true;
            self.damaged |= drag.icon.take().is_some();
            if !agent {
                self.drop_on_x11();
                self.refocus_pointer();
            }
        } else if agent {
            self.remote.agent.drag = None;
        } else {
            self.end_drag(true);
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
        self.end_drag(false);
    }

    pub(crate) fn finish_drag(&mut self, offer: &WlDataOffer, performed: bool) {
        let Some(drag) = self.offered_drag(offer).filter(|d| d.dropped) else {
            return;
        };
        if let Some(source) = &drag.source {
            if performed {
                source.finished();
            } else {
                source.cancelled();
            }
        }
        if offer.data::<OfferData>().is_some_and(|d| d.agent) {
            self.remote.agent.drag = None;
        } else {
            self.end_drag(performed);
        }
    }

    pub(crate) fn drag_source_gone(&mut self, source: &WlDataSource) {
        let gone = |drag: &Option<Drag>| {
            drag.as_ref().is_some_and(
                |drag| matches!(&drag.source, Some(DragSource::Client(known)) if known == source),
            )
        };
        if gone(&self.remote.agent.drag) {
            self.cancel_agent_drag()
        }
        if gone(&self.seat.drag) {
            self.leave_drag_target();
            self.end_drag(false);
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
        let Some(target) = drag.target.as_ref().filter(|target| target.surface == *id) else {
            return;
        };
        if !drag.dropped {
            drag.target = None;
            self.answer_x11_drag();
        } else if target.devices.is_empty() {
            self.finish_over_x11(false);
        }
    }

    pub(crate) fn end_drag(&mut self, performed: bool) {
        if let Some(drag) = self.seat.drag.take() {
            self.damaged |= drag.icon.is_some();
            let target = drag.target.filter(|_| performed);
            self.close_x11_drag(target.map_or(DndAction::empty(), |target| target.action()));
        }
        if self.seat.buttons == 0 {
            self.refocus_pointer();
        }
    }
}
