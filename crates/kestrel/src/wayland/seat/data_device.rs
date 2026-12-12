use std::sync::Mutex;

use wayland_server::protocol::{
    wl_data_device, wl_data_device_manager, wl_data_offer, wl_data_source,
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::state::State;

#[derive(Default)]
pub(crate) struct SourceData {
    mime_types: Vec<String>,
}

impl GlobalDispatch<wl_data_device_manager::WlDataDeviceManager, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<wl_data_device_manager::WlDataDeviceManager>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<wl_data_device_manager::WlDataDeviceManager, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &wl_data_device_manager::WlDataDeviceManager,
        request: wl_data_device_manager::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_data_device_manager::Request::CreateDataSource { id } => {
                data_init.init(id, Mutex::new(SourceData::default()));
            }
            wl_data_device_manager::Request::GetDataDevice { id, .. } => {
                let device = data_init.init(id, ());
                if let Some(focus) = state.seat.keyboard_focus.clone()
                    && focus.same_client_as(&device.id())
                {
                    state.offer_selection(&device);
                }
                state.seat.data_devices.push(device);
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_data_source::WlDataSource, Mutex<SourceData>> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &wl_data_source::WlDataSource,
        request: wl_data_source::Request,
        data: &Mutex<SourceData>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let wl_data_source::Request::Offer { mime_type } = request {
            data.lock()
                .expect("source locks are never poisoned")
                .mime_types
                .push(mime_type);
        }
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        source: &wl_data_source::WlDataSource,
        _: &Mutex<SourceData>,
    ) {
        if state.seat.selection.as_ref() == Some(source) {
            state.seat.selection = None;
            state.announce_selection();
        }
    }
}

impl Dispatch<wl_data_device::WlDataDevice, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        device: &wl_data_device::WlDataDevice,
        request: wl_data_device::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_data_device::Request::StartDrag { source, .. } => {
                if let Some(source) = source {
                    source.cancelled();
                }
            }
            wl_data_device::Request::SetSelection { source, .. } => {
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
                if let Some(previous) = std::mem::replace(&mut state.seat.selection, source)
                    && Some(&previous) != state.seat.selection.as_ref()
                {
                    previous.cancelled();
                }
                state.announce_selection();
            }
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        device: &wl_data_device::WlDataDevice,
        _: &(),
    ) {
        state.seat.data_devices.retain(|known| known != device);
    }
}

impl Dispatch<wl_data_offer::WlDataOffer, wl_data_source::WlDataSource> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &wl_data_offer::WlDataOffer,
        request: wl_data_offer::Request,
        source: &wl_data_source::WlDataSource,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let wl_data_offer::Request::Receive { mime_type, fd } = request
            && source.is_alive()
        {
            source.send(mime_type, std::os::fd::AsFd::as_fd(&fd));
        }
    }
}

impl State {
    pub(crate) fn announce_selection(&mut self) {
        let Some(focus) = self.seat.keyboard_focus.clone() else {
            return;
        };
        let devices: Vec<wl_data_device::WlDataDevice> = self
            .seat
            .data_devices
            .iter()
            .filter(|device| device.id().same_client_as(&focus))
            .cloned()
            .collect();
        for device in devices {
            self.offer_selection(&device);
        }
    }

    fn offer_selection(&self, device: &wl_data_device::WlDataDevice) {
        let Some(source) = self.seat.selection.clone() else {
            device.selection(None);
            return;
        };
        let Some(client) = device.client() else {
            return;
        };
        let Ok(offer) = client.create_resource::<wl_data_offer::WlDataOffer, _, State>(
            &self.display,
            device.version(),
            source.clone(),
        ) else {
            return;
        };
        device.data_offer(&offer);
        if let Some(data) = source.data::<Mutex<SourceData>>() {
            for mime_type in &data
                .lock()
                .expect("source locks are never poisoned")
                .mime_types
            {
                offer.offer(mime_type.clone());
            }
        }
        device.selection(Some(&offer));
    }
}
