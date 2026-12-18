use kestrel_protocols::pens::server::kestrel_pens_v1::{self, KestrelPensV1, Kind};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New};

use crate::state::State;
use crate::wayland::unconfined;

impl GlobalDispatch<KestrelPensV1, ()> for State {
    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }

    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelPensV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let pens = data_init.init(resource, ());
        state.list_pens(&pens);
        state.tablets.pens.push(pens);
    }
}

impl Dispatch<KestrelPensV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &KestrelPensV1,
        _: kestrel_pens_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(state: &mut Self, _: ClientId, pens: &KestrelPensV1, _: &()) {
        state.tablets.pens.retain(|known| known != pens);
    }
}

impl State {
    pub(crate) fn announce_pens(&self) {
        for pens in &self.tablets.pens {
            self.list_pens(pens);
        }
    }

    fn list_pens(&self, pens: &KestrelPensV1) {
        for tablet in &self.tablets.tablets {
            let kind = if tablet.info.screen {
                Kind::Screen
            } else {
                Kind::Tablet
            };
            pens.pen(tablet.id(), tablet.info.name.clone(), kind);
        }
        pens.done();
    }
}
