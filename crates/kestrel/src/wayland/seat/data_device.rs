use std::sync::Mutex;

use wayland_server::WEnum;
use wayland_server::protocol::wl_data_device_manager::DndAction;
use wayland_server::protocol::{
    wl_data_device, wl_data_device_manager, wl_data_offer, wl_data_source,
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::seat::Selection;
use crate::state::State;
use crate::surface::Role;

pub(crate) struct SourceData {
    pub(crate) mime_types: Vec<String>,
    pub(crate) actions: DndAction,
}

pub(crate) struct OfferData {
    pub(crate) source: Selection,
    pub(crate) drag: bool,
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
                let source = data_init.init(
                    id,
                    Mutex::new(SourceData {
                        mime_types: Vec::new(),
                        actions: DndAction::empty(),
                    }),
                );
                if source.version() < 3
                    && let Some(data) = source.data::<Mutex<SourceData>>()
                {
                    data.lock()
                        .expect("source locks are never poisoned")
                        .actions = DndAction::Copy;
                }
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
        let mut data = data.lock().expect("source locks are never poisoned");
        match request {
            wl_data_source::Request::Offer { mime_type } => data.mime_types.push(mime_type),
            wl_data_source::Request::SetActions {
                dnd_actions: WEnum::Value(actions),
            } => data.actions = actions,
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        source: &wl_data_source::WlDataSource,
        _: &Mutex<SourceData>,
    ) {
        state.drag_source_gone(source);
        if state.seat.selection == Some(Selection::Client(source.clone())) {
            state.set_selection(None);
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
            wl_data_device::Request::StartDrag {
                source,
                origin,
                icon,
                ..
            } => {
                let icon = icon.and_then(|icon| {
                    let surface = state.surfaces.get_mut(&icon.id())?;
                    if !matches!(surface.role, Role::None | Role::DragIcon) {
                        device.post_error(wl_data_device::Error::Role, "the icon has a role");
                        return None;
                    }
                    surface.role = Role::DragIcon;
                    Some(icon.id())
                });
                state.start_drag(device, source, origin.id(), icon);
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
                state.set_selection(source.map(Selection::Client));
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

impl Dispatch<wl_data_offer::WlDataOffer, OfferData> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        offer: &wl_data_offer::WlDataOffer,
        request: wl_data_offer::Request,
        data: &OfferData,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_data_offer::Request::Receive { mime_type, fd } => match &data.source {
                Selection::Client(source) if source.is_alive() => {
                    source.send(mime_type, std::os::fd::AsFd::as_fd(&fd));
                }
                Selection::Client(_) => {}
                Selection::X11(_) => state.receive_x11_selection(mime_type, fd),
            },
            wl_data_offer::Request::Accept { mime_type, .. } if data.drag => {
                state.drag_accepted(mime_type);
            }
            wl_data_offer::Request::SetActions {
                dnd_actions: WEnum::Value(actions),
                preferred_action: WEnum::Value(preferred),
            } if data.drag => state.drag_actions(actions, preferred),
            wl_data_offer::Request::Finish if data.drag => state.finish_drag(offer, true),
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        offer: &wl_data_offer::WlDataOffer,
        data: &OfferData,
    ) {
        if data.drag {
            state.finish_drag(offer, false);
        }
    }
}

impl State {
    pub(crate) fn set_selection(&mut self, selection: Option<Selection>) {
        if let Some(Selection::Client(previous)) =
            std::mem::replace(&mut self.seat.selection, selection)
            && Some(Selection::Client(previous.clone())) != self.seat.selection
        {
            previous.cancelled();
        }
        self.announce_selection();
        self.claim_x11_selection();
    }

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
        let Some(selection) = self.seat.selection.clone() else {
            device.selection(None);
            return;
        };
        let Some(client) = device.client() else {
            return;
        };
        let Ok(offer) = client.create_resource::<wl_data_offer::WlDataOffer, _, State>(
            &self.display,
            device.version(),
            OfferData {
                source: selection.clone(),
                drag: false,
            },
        ) else {
            return;
        };
        device.data_offer(&offer);
        for mime_type in selection.mime_types() {
            offer.offer(mime_type);
        }
        device.selection(Some(&offer));
    }
}
