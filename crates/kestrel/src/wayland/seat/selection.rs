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

    pub(crate) fn offer_clipboard(&self, device: &WlDataDevice) {
        if self.seat.borrowed_by_agent(&device.id()) {
            device.selection(None);
            return;
        }
        let Some(selection) = self.seat.selection.clone() else {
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
