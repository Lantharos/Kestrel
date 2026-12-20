use std::os::fd::{AsFd, OwnedFd};

use wayland_server::Resource;
use wayland_server::protocol::{wl_data_device::WlDataDevice, wl_data_offer::WlDataOffer};

use crate::seat::Selection;
use crate::state::State;
use crate::wayland::seat::OfferData;

impl State {
    pub(crate) fn set_selection(&mut self, selection: Option<Selection>) {
        let previous = std::mem::replace(&mut self.seat.selection, selection);
        if previous != self.seat.selection {
            match previous {
                Some(Selection::Client(source)) => source.cancelled(),
                Some(Selection::Control(source)) => source.cancelled(),
                Some(Selection::Saved(saved)) => saved.retire(),
                _ => {}
            }
        }
        self.announce_selection();
        self.announce_to_controls();
        self.claim_x11_selection();
    }

    pub(crate) fn receive_selection(
        &mut self,
        selection: &Selection,
        mime_type: String,
        fd: OwnedFd,
    ) {
        if self.lock.locked {
            return;
        }
        match selection {
            Selection::X11(generation, _) => {
                if matches!(self.seat.selection, Some(Selection::X11(current, _)) if current == *generation)
                {
                    self.receive_x11_selection(mime_type, fd);
                }
            }
            source => source.send(mime_type, fd.as_fd()),
        }
    }

    pub(crate) fn announce_selection(&mut self) {
        let Some(focus) = self.seat.keyboard_focus.clone() else {
            return;
        };
        let focused = |id: wayland_server::backend::ObjectId| id.same_client_as(&focus);
        for device in self.seat.data_devices.clone() {
            if focused(device.id()) {
                self.offer_clipboard(&device);
            }
        }
    }

    pub(crate) fn route_clipboard(&mut self, active: bool) {
        if self.remote.agent.clipboard_active == active || self.seat.borrowed.is_some() {
            return;
        }
        if let Some(window) = self.remote.agent.target.as_ref() {
            let previous = if active {
                &self.seat.selection
            } else {
                &self.remote.agent.selection
            };
            if let Some(saved) = previous.as_ref().and_then(|s| s.save_for_switch(window)) {
                if active {
                    self.set_selection(Some(saved))
                } else {
                    self.set_agent_selection(Some(saved))
                }
            }
        }
        self.remote.agent.clipboard_active = active;
        if self.seat.keyboard_focus.as_ref().is_some_and(|focus| {
            self.remote
                .agent
                .target
                .as_ref()
                .is_some_and(|t| focus.same_client_as(t))
        }) {
            self.announce_selection();
        }
    }

    pub(crate) fn agent_clipboard(&self, id: &wayland_server::backend::ObjectId) -> bool {
        self.seat.borrowed_by_agent(id)
            || (self.remote.agent.clipboard_active
                && self
                    .remote
                    .agent
                    .target
                    .as_ref()
                    .is_some_and(|w| w.same_client_as(id)))
    }

    pub(crate) fn agent_device(&self, device: &WlDataDevice) -> bool {
        !self.lock.locked
            && self
                .remote
                .agent
                .target
                .as_ref()
                .is_some_and(|w| w.same_client_as(&device.id()))
            && (device.data::<super::tandem::Agent>().is_some()
                || self.agent_clipboard(&device.id()))
    }

    pub(crate) fn set_agent_selection(&mut self, selection: Option<Selection>) {
        if self.remote.agent.selection == selection {
            return;
        }
        match std::mem::replace(&mut self.remote.agent.selection, selection) {
            Some(Selection::Client(source)) => source.cancelled(),
            Some(Selection::Control(source)) => source.cancelled(),
            Some(Selection::Saved(saved)) => saved.retire(),
            _ => {}
        }
        self.announce_agent_selection();
    }

    pub(crate) fn announce_agent_selection(&self) {
        for device in self
            .remote
            .agent
            .devices
            .iter()
            .chain(&self.seat.data_devices)
        {
            if self.agent_device(device) {
                self.offer_clipboard(device)
            }
        }
    }

    pub(crate) fn offer_clipboard(&self, device: &WlDataDevice) {
        if self.lock.locked {
            device.selection(None);
            return;
        }
        let agent = self.agent_device(device);
        let selection = if agent {
            &self.remote.agent.selection
        } else {
            &self.seat.selection
        };
        let Some(selection) = selection.clone() else {
            device.selection(None);
            return;
        };
        let Some(client) = device.client() else {
            return;
        };
        let mime_types = selection.mime_types();
        let Ok(offer) = client.create_resource::<WlDataOffer, _, State>(
            &self.display,
            device.version(),
            OfferData {
                source: selection,
                drag: false,
                agent,
            },
        ) else {
            return;
        };
        device.data_offer(&offer);
        for mime_type in mime_types {
            offer.offer(mime_type);
        }
        device.selection(Some(&offer));
    }
}
