use wayland_protocols::wp::tablet::zv2::server::{
    zwp_tablet_seat_v2::ZwpTabletSeatV2,
    zwp_tablet_tool_v2::{self, Capability, Type, ZwpTabletToolV2},
};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, Resource};

use crate::backend::tablet::{ToolAbilities, ToolKind};
use crate::state::State;
use crate::surface::Role;

impl Dispatch<ZwpTabletToolV2, u64> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        tool: &ZwpTabletToolV2,
        request: zwp_tablet_tool_v2::Request,
        _: &u64,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let zwp_tablet_tool_v2::Request::SetCursor { surface, .. } = request else {
            return;
        };
        if let Some(surface) = &surface
            && let Some(cursor) = state.surfaces.get_mut(&surface.id())
        {
            if !matches!(cursor.role, Role::None | Role::Cursor) {
                tool.post_error(
                    zwp_tablet_tool_v2::Error::Role,
                    "the surface already has a role",
                );
                return;
            }
            cursor.role = Role::Cursor;
        }
        state.tool_cursor(tool, surface.is_none());
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &ZwpTabletToolV2, id: &u64) {
        if let Some(tool) = state.tablets.tool_mut(*id) {
            tool.resources.retain(|known| known != resource);
        }
    }
}

impl State {
    pub(crate) fn introduce_tool(&mut self, seat: &ZwpTabletSeatV2, id: u64) {
        let Some(client) = seat.client() else {
            return;
        };
        let Some(tool) = self.tablets.tool_mut(id) else {
            return;
        };
        let Ok(resource) = client.create_resource::<ZwpTabletToolV2, u64, State>(
            &self.display,
            seat.version(),
            id,
        ) else {
            return;
        };
        seat.tool_added(&resource);
        resource._type(tool_type(tool.info.kind));
        if tool.info.serial != 0 {
            resource.hardware_serial(high(tool.info.serial), low(tool.info.serial));
        }
        if tool.info.hardware_id != 0 {
            resource.hardware_id_wacom(high(tool.info.hardware_id), low(tool.info.hardware_id));
        }
        for capability in capabilities(tool.info.abilities) {
            resource.capability(capability);
        }
        resource.done();
        tool.resources.push(resource);
    }
}

fn tool_type(kind: ToolKind) -> Type {
    match kind {
        ToolKind::Pen => Type::Pen,
        ToolKind::Eraser => Type::Eraser,
        ToolKind::Brush => Type::Brush,
        ToolKind::Pencil => Type::Pencil,
        ToolKind::Airbrush => Type::Airbrush,
        ToolKind::Mouse => Type::Mouse,
        ToolKind::Lens => Type::Lens,
    }
}

fn capabilities(abilities: ToolAbilities) -> impl Iterator<Item = Capability> {
    [
        (abilities.tilt, Capability::Tilt),
        (abilities.pressure, Capability::Pressure),
        (abilities.distance, Capability::Distance),
        (abilities.rotation, Capability::Rotation),
        (abilities.slider, Capability::Slider),
        (abilities.wheel, Capability::Wheel),
    ]
    .into_iter()
    .filter_map(|(has, capability)| has.then_some(capability))
}

fn high(value: u64) -> u32 {
    (value >> 32) as u32
}

fn low(value: u64) -> u32 {
    value as u32
}
