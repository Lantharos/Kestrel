use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use crate::seat::drag::Target;
use crate::state::State;

impl State {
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
        self.remote.agent.drag.as_mut().expect("active drag").target =
            Some(Target::new(surface.clone(), devices, offers));
    }
}
