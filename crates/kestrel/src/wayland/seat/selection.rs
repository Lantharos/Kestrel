use std::os::fd::{AsFd, OwnedFd};

use wayland_protocols::wp::primary_selection::zv1::server::{
    zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1,
    zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1,
};
use wayland_server::Resource;
use wayland_server::protocol::{wl_data_device::WlDataDevice, wl_data_offer::WlDataOffer};

use crate::seat::{Board, Selection};
use crate::state::State;
use crate::wayland::seat::OfferData;

impl State {
    pub(crate) fn set_selection(&mut self, board: Board, selection: Option<Selection>) {
        let previous = self.seat.replace_selection(board, selection);
        if previous != *self.seat.board(board) {
            match previous {
                Some(Selection::Client(source)) => source.cancelled(),
                Some(Selection::Primary(source)) => source.cancelled(),
                Some(Selection::Control(source)) => source.cancelled(),
                _ => {}
            }
        }
        self.announce_selection();
        self.announce_to_controls(board);
        self.claim_x11_selection(board);
    }

    pub(crate) fn receive_selection(
        &mut self,
        board: Board,
        selection: &Selection,
        mime_type: String,
        fd: OwnedFd,
    ) {
        match selection {
            Selection::X11(_) => self.receive_x11_selection(board, mime_type, fd),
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
        for device in self.seat.primary_devices.clone() {
            if focused(device.id()) {
                self.offer_primary(&device);
            }
        }
    }

    pub(crate) fn offer_clipboard(&self, device: &WlDataDevice) {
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

    pub(crate) fn offer_primary(&self, device: &ZwpPrimarySelectionDeviceV1) {
        let Some(selection) = self.seat.primary.clone() else {
            device.selection(None);
            return;
        };
        let Some(client) = device.client() else {
            return;
        };
        let mime_types = selection.mime_types();
        let Ok(offer) = client.create_resource::<ZwpPrimarySelectionOfferV1, _, State>(
            &self.display,
            device.version(),
            selection,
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
