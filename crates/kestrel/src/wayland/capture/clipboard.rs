use std::sync::Mutex;

use wayland_protocols::ext::data_control::v1::server::{
    ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::{self, ExtDataControlManagerV1},
    ext_data_control_offer_v1::{self, ExtDataControlOfferV1},
    ext_data_control_source_v1::{self, ExtDataControlSourceV1},
};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::seat::Selection;
use crate::state::State;
use crate::trust::Permitted;
use crate::wayland::ClientState;
use crate::wayland::strings::add_mime_type;

impl GlobalDispatch<ExtDataControlManagerV1, Permitted> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ExtDataControlManagerV1>,
        _: &Permitted,
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, permitted: &Permitted) -> bool {
        client
            .get_data::<ClientState>()
            .is_some_and(|data| data.trust.may_share_clipboard(permitted))
    }
}

impl Dispatch<ExtDataControlManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ExtDataControlManagerV1,
        request: ext_data_control_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            ext_data_control_manager_v1::Request::CreateDataSource { id } => {
                data_init.init(id, Mutex::new(Vec::<String>::new()));
            }
            ext_data_control_manager_v1::Request::GetDataDevice { id, seat } => {
                let device = data_init.init(id, ());
                if seat.data::<crate::wayland::seat::tandem::Agent>().is_some() {
                    device.finished();
                    return;
                }
                state.offer_to_control(&device);
                state.seat.control_devices.push(device);
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtDataControlSourceV1, Mutex<Vec<String>>> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ExtDataControlSourceV1,
        request: ext_data_control_source_v1::Request,
        mime_types: &Mutex<Vec<String>>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let ext_data_control_source_v1::Request::Offer { mime_type } = request {
            add_mime_type(
                &mut mime_types.lock().expect("source locks are never poisoned"),
                mime_type,
            );
        }
    }

    fn destroyed(
        state: &mut Self,
        _: ClientId,
        source: &ExtDataControlSourceV1,
        _: &Mutex<Vec<String>>,
    ) {
        let owned = Some(Selection::Control(source.clone()));
        if state.remote.agent.selection == owned {
            state.set_agent_selection(None);
        }
        if state.seat.selection == owned {
            state.set_selection(None);
        }
    }
}
impl Dispatch<ExtDataControlDeviceV1, ()> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        device: &ExtDataControlDeviceV1,
        request: ext_data_control_device_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if state.lock.locked
            || !client
                .get_data::<ClientState>()
                .is_some_and(|data| data.trust.may_share_clipboard(&state.permitted))
        {
            return;
        }
        if !state.seat.control_devices.contains(device) || state.agent_clipboard(&device.id()) {
            return;
        }
        if let ext_data_control_device_v1::Request::SetSelection { source } = request {
            state.set_selection(source.map(Selection::Control));
        }
    }
    fn destroyed(state: &mut Self, _: ClientId, device: &ExtDataControlDeviceV1, _: &()) {
        state.seat.control_devices.retain(|known| known != device);
    }
}

impl Dispatch<ExtDataControlOfferV1, Selection> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        offer: &ExtDataControlOfferV1,
        request: ext_data_control_offer_v1::Request,
        selection: &Selection,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if state.lock.locked
            || !client
                .get_data::<ClientState>()
                .is_some_and(|data| data.trust.may_share_clipboard(&state.permitted))
        {
            return;
        }
        if state.agent_clipboard(&offer.id()) {
            return;
        }
        if let ext_data_control_offer_v1::Request::Receive { mime_type, fd } = request {
            state.receive_selection(selection, mime_type, fd);
        }
    }
}

impl State {
    pub(crate) fn announce_to_controls(&self) {
        if self.lock.locked {
            return;
        }
        for device in &self.seat.control_devices {
            self.offer_to_control(device);
        }
    }

    fn offer_to_control(&self, device: &ExtDataControlDeviceV1) {
        if self.lock.locked
            || self.agent_clipboard(&device.id())
            || !device.client().is_some_and(|client| {
                client
                    .get_data::<ClientState>()
                    .is_some_and(|data| data.trust.may_share_clipboard(&self.permitted))
            })
        {
            return;
        }
        let offer = self.control_offer(device);
        device.selection(offer.as_ref());
    }
    fn control_offer(&self, device: &ExtDataControlDeviceV1) -> Option<ExtDataControlOfferV1> {
        let selection = self.seat.selection.clone()?;
        let mime_types = selection.mime_types();
        let offer = device
            .client()?
            .create_resource::<ExtDataControlOfferV1, _, State>(
                &self.display,
                device.version(),
                selection,
            )
            .ok()?;
        device.data_offer(&offer);
        for mime_type in mime_types {
            offer.offer(mime_type);
        }
        Some(offer)
    }
}
