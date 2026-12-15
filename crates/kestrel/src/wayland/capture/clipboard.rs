use std::sync::Mutex;

use wayland_protocols::ext::data_control::v1::server::{
    ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::{self, ExtDataControlManagerV1},
    ext_data_control_offer_v1::{self, ExtDataControlOfferV1},
    ext_data_control_source_v1::{self, ExtDataControlSourceV1},
};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::seat::{Board, Selection};
use crate::state::State;
use crate::wayland::ClientState;

const BOARDS: [Board; 2] = [Board::Clipboard, Board::Primary];

fn may_share_clipboard(client: &Client) -> bool {
    client
        .get_data::<ClientState>()
        .is_some_and(|data| data.granted.clipboard)
}

impl GlobalDispatch<ExtDataControlManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ExtDataControlManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, _: &()) -> bool {
        may_share_clipboard(&client)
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
            ext_data_control_manager_v1::Request::GetDataDevice { id, .. } => {
                let device = data_init.init(id, ());
                for board in BOARDS {
                    state.offer_to_control(&device, board);
                }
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
            mime_types
                .lock()
                .expect("source locks are never poisoned")
                .push(mime_type);
        }
    }

    fn destroyed(
        state: &mut Self,
        _: ClientId,
        source: &ExtDataControlSourceV1,
        _: &Mutex<Vec<String>>,
    ) {
        let owned = Some(Selection::Control(source.clone()));
        for board in BOARDS {
            if *state.seat.board(board) == owned {
                state.set_selection(board, None);
            }
        }
    }
}

impl Dispatch<ExtDataControlDeviceV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ExtDataControlDeviceV1,
        request: ext_data_control_device_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        match request {
            ext_data_control_device_v1::Request::SetSelection { source } => {
                state.set_selection(Board::Clipboard, source.map(Selection::Control));
            }
            ext_data_control_device_v1::Request::SetPrimarySelection { source } => {
                state.set_selection(Board::Primary, source.map(Selection::Control));
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, device: &ExtDataControlDeviceV1, _: &()) {
        state.seat.control_devices.retain(|known| known != device);
    }
}

impl Dispatch<ExtDataControlOfferV1, (Board, Selection)> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ExtDataControlOfferV1,
        request: ext_data_control_offer_v1::Request,
        (board, selection): &(Board, Selection),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let ext_data_control_offer_v1::Request::Receive { mime_type, fd } = request {
            state.receive_selection(*board, selection, mime_type, fd);
        }
    }
}

impl State {
    pub(crate) fn announce_to_controls(&self, board: Board) {
        for device in &self.seat.control_devices {
            self.offer_to_control(device, board);
        }
    }

    fn offer_to_control(&self, device: &ExtDataControlDeviceV1, board: Board) {
        let offer = self.control_offer(device, board);
        match board {
            Board::Clipboard => device.selection(offer.as_ref()),
            Board::Primary => device.primary_selection(offer.as_ref()),
        }
    }

    fn control_offer(
        &self,
        device: &ExtDataControlDeviceV1,
        board: Board,
    ) -> Option<ExtDataControlOfferV1> {
        let selection = self.seat.board(board).clone()?;
        let mime_types = selection.mime_types();
        let offer = device
            .client()?
            .create_resource::<ExtDataControlOfferV1, _, State>(
                &self.display,
                device.version(),
                (board, selection),
            )
            .ok()?;
        device.data_offer(&offer);
        for mime_type in mime_types {
            offer.offer(mime_type);
        }
        Some(offer)
    }
}
