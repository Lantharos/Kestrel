use wayland_protocols::wp::tablet::zv2::server::{
    zwp_tablet_manager_v2::{self, ZwpTabletManagerV2},
    zwp_tablet_seat_v2::{self, ZwpTabletSeatV2},
    zwp_tablet_tool_v2::{self, Capability, Type, ZwpTabletToolV2},
    zwp_tablet_v2::{self, ZwpTabletV2},
};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::backend::PenTool;
use crate::state::State;

const TABLET_NAME: &str = "Drawing tablet";

pub(super) fn create_global(display: &DisplayHandle) {
    display.create_global::<State, ZwpTabletManagerV2, ()>(1, ());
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
        client: &Client,
        _: &ZwpTabletManagerV2,
        request: zwp_tablet_manager_v2::Request,
        _: &(),
        display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_tablet_manager_v2::Request::GetTabletSeat { tablet_seat, .. } = request {
            let seat = data_init.init(tablet_seat, ());
            if let Ok(tablet) = client.create_resource::<ZwpTabletV2, (), Self>(display, 1, ()) {
                seat.tablet_added(&tablet);
                tablet.name(TABLET_NAME.into());
                tablet.done();
                state.seat.pens.tablets.push(tablet);
            }
            for tool in state.seat.pens.known.clone() {
                state.add_tool(client, display, &seat, tool);
            }
            state.seat.pens.seats.push(seat);
        }
    }
}

impl State {
    pub(crate) fn introduce_tool(&mut self, tool: PenTool) {
        let display = self.display.clone();
        for seat in self.seat.pens.seats.clone() {
            if let Some(client) = seat.client() {
                self.add_tool(&client, &display, &seat, tool);
            }
        }
    }

    fn add_tool(
        &mut self,
        client: &Client,
        display: &DisplayHandle,
        seat: &ZwpTabletSeatV2,
        tool: PenTool,
    ) {
        let Ok(resource) = client.create_resource::<ZwpTabletToolV2, (), Self>(display, 1, ())
        else {
            return;
        };
        seat.tool_added(&resource);
        resource._type(if tool.eraser { Type::Eraser } else { Type::Pen });
        resource.hardware_serial((tool.serial >> 32) as u32, tool.serial as u32);
        resource.capability(Capability::Pressure);
        resource.done();
        self.seat.pens.tools.push((tool, resource));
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
        state.seat.pens.seats.retain(|known| known != seat);
    }
}

impl Dispatch<ZwpTabletV2, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpTabletV2,
        _: zwp_tablet_v2::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(state: &mut Self, _: ClientId, tablet: &ZwpTabletV2, _: &()) {
        state.seat.pens.tablets.retain(|known| known != tablet);
    }
}

impl Dispatch<ZwpTabletToolV2, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        tool: &ZwpTabletToolV2,
        request: zwp_tablet_tool_v2::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let zwp_tablet_tool_v2::Request::SetCursor {
            surface,
            hotspot_x,
            hotspot_y,
            ..
        } = request
            && state
                .seat
                .pens
                .hovered()
                .is_some_and(|hovered| hovered.same_client_as(&tool.id()))
            && !state.use_cursor_surface(surface, (hotspot_x, hotspot_y), tool)
        {
            tool.post_error(
                zwp_tablet_tool_v2::Error::Role,
                "the surface already has a role",
            );
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, tool: &ZwpTabletToolV2, _: &()) {
        state
            .seat
            .pens
            .tools
            .retain(|(_, resource)| resource != tool);
    }
}
