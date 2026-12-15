use std::sync::Mutex;

use wayland_protocols::wp::primary_selection::zv1::server::{
    zwp_primary_selection_device_manager_v1::{self, ZwpPrimarySelectionDeviceManagerV1},
    zwp_primary_selection_device_v1::{self, ZwpPrimarySelectionDeviceV1},
    zwp_primary_selection_offer_v1::{self, ZwpPrimarySelectionOfferV1},
    zwp_primary_selection_source_v1::{self, ZwpPrimarySelectionSourceV1},
};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::seat::{Board, Selection};
use crate::state::State;

pub(super) fn create_global(display: &DisplayHandle) {
    display.create_global::<State, ZwpPrimarySelectionDeviceManagerV1, ()>(1, ());
}

impl GlobalDispatch<ZwpPrimarySelectionDeviceManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZwpPrimarySelectionDeviceManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<ZwpPrimarySelectionDeviceManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZwpPrimarySelectionDeviceManagerV1,
        request: zwp_primary_selection_device_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            zwp_primary_selection_device_manager_v1::Request::CreateSource { id } => {
                data_init.init(id, Mutex::new(Vec::<String>::new()));
            }
            zwp_primary_selection_device_manager_v1::Request::GetDevice { id, .. } => {
                let device = data_init.init(id, ());
                if let Some(focus) = &state.seat.keyboard_focus
                    && focus.same_client_as(&device.id())
                {
                    state.offer_primary(&device);
                }
                state.seat.primary_devices.push(device);
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpPrimarySelectionSourceV1, Mutex<Vec<String>>> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpPrimarySelectionSourceV1,
        request: zwp_primary_selection_source_v1::Request,
        mime_types: &Mutex<Vec<String>>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let zwp_primary_selection_source_v1::Request::Offer { mime_type } = request {
            mime_types
                .lock()
                .expect("source locks are never poisoned")
                .push(mime_type);
        }
    }

    fn destroyed(
        state: &mut Self,
        _: ClientId,
        source: &ZwpPrimarySelectionSourceV1,
        _: &Mutex<Vec<String>>,
    ) {
        if state.seat.primary == Some(Selection::Primary(source.clone())) {
            state.set_selection(Board::Primary, None);
        }
    }
}

impl Dispatch<ZwpPrimarySelectionDeviceV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        device: &ZwpPrimarySelectionDeviceV1,
        request: zwp_primary_selection_device_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let zwp_primary_selection_device_v1::Request::SetSelection { source, .. } = request else {
            return;
        };
        let focused = state
            .seat
            .keyboard_focus
            .as_ref()
            .is_some_and(|focus| focus.same_client_as(&device.id()));
        if !focused {
            if let Some(source) = source {
                source.cancelled();
            }
            return;
        }
        state.set_selection(Board::Primary, source.map(Selection::Primary));
    }

    fn destroyed(state: &mut Self, _: ClientId, device: &ZwpPrimarySelectionDeviceV1, _: &()) {
        state.seat.primary_devices.retain(|known| known != device);
    }
}

impl Dispatch<ZwpPrimarySelectionOfferV1, Selection> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZwpPrimarySelectionOfferV1,
        request: zwp_primary_selection_offer_v1::Request,
        source: &Selection,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let zwp_primary_selection_offer_v1::Request::Receive { mime_type, fd } = request {
            state.receive_selection(Board::Primary, source, mime_type, fd);
        }
    }
}
