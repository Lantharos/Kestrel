mod pad;
mod pens;
mod tool;

use wayland_protocols::wp::tablet::zv2::server::{
    zwp_tablet_manager_v2::{self, ZwpTabletManagerV2},
    zwp_tablet_seat_v2::{self, ZwpTabletSeatV2},
    zwp_tablet_v2::{self, Bustype, ZwpTabletV2},
};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use kestrel_protocols::pens::server::kestrel_pens_v1::KestrelPensV1;

use crate::state::State;

const MANAGER_VERSION: u32 = 2;
const BUSTYPE_SINCE: u32 = 2;

pub(crate) fn create_globals(display: &DisplayHandle) {
    display.create_global::<State, ZwpTabletManagerV2, ()>(MANAGER_VERSION, ());
    display.create_global::<State, KestrelPensV1, ()>(1, ());
}

impl GlobalDispatch<ZwpTabletManagerV2, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZwpTabletManagerV2>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<ZwpTabletManagerV2, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZwpTabletManagerV2,
        request: zwp_tablet_manager_v2::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_tablet_manager_v2::Request::GetTabletSeat { tablet_seat, .. } = request {
            let seat = data_init.init(tablet_seat, ());
            state.tablets.seats.push(seat.clone());
            let tablets: Vec<u64> = state
                .tablets
                .tablets
                .iter()
                .map(|tablet| tablet.device)
                .collect();
            for device in tablets {
                state.introduce_tablet(&seat, device);
            }
            let tools: Vec<u64> = state
                .tablets
                .tools
                .iter()
                .map(|tool| tool.info.id)
                .collect();
            for id in tools {
                state.introduce_tool(&seat, id);
            }
            let pads: Vec<u64> = state.tablets.pads.iter().map(|pad| pad.device).collect();
            for device in pads {
                state.introduce_pad(&seat, device);
            }
            state.pads_follow_focus();
        }
    }
}

impl Dispatch<ZwpTabletSeatV2, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpTabletSeatV2,
        _: zwp_tablet_seat_v2::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(state: &mut Self, _: ClientId, seat: &ZwpTabletSeatV2, _: &()) {
        state.tablets.seats.retain(|known| known != seat);
    }
}

impl Dispatch<ZwpTabletV2, u64> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpTabletV2,
        _: zwp_tablet_v2::Request,
        _: &u64,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &ZwpTabletV2, device: &u64) {
        if let Some(tablet) = state
            .tablets
            .tablets
            .iter_mut()
            .find(|tablet| tablet.device == *device)
        {
            tablet.resources.retain(|known| known != resource);
        }
    }
}

impl State {
    pub(crate) fn introduce_tablet(&mut self, seat: &ZwpTabletSeatV2, device: u64) {
        let Some(client) = seat.client() else {
            return;
        };
        let Some(tablet) = self
            .tablets
            .tablets
            .iter_mut()
            .find(|tablet| tablet.device == device)
        else {
            return;
        };
        let Ok(resource) = client.create_resource::<ZwpTabletV2, u64, State>(
            &self.display,
            seat.version(),
            device,
        ) else {
            return;
        };
        seat.tablet_added(&resource);
        resource.name(tablet.info.name.clone());
        resource.id(tablet.info.vendor, tablet.info.product);
        if let Some(path) = &tablet.info.path {
            resource.path(path.clone());
        }
        if resource.version() >= BUSTYPE_SINCE
            && let Ok(bustype) = Bustype::try_from(tablet.info.bustype)
        {
            resource.bustype(bustype);
        }
        resource.done();
        tablet.resources.push(resource);
    }
}
