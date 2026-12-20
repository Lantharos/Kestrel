use crate::state::State;
use wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
    backend::ClientId,
    protocol::{
        wl_keyboard::WlKeyboard,
        wl_pointer::WlPointer,
        wl_seat::{self, Capability, WlSeat},
    },
};

pub(super) fn create(display: &DisplayHandle) {
    display.create_global::<State, WlSeat, Agent>(9, Agent);
}

pub(crate) struct Agent;
impl GlobalDispatch<WlSeat, Agent> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WlSeat>,
        _: &Agent,
        init: &mut DataInit<'_, Self>,
    ) {
        let seat = init.init(resource, Agent);
        seat.capabilities(Capability::Pointer | Capability::Keyboard);
        if seat.version() >= 2 {
            seat.name("seat-agent".into())
        }
    }
}

impl Dispatch<WlSeat, Agent> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        seat: &WlSeat,
        request: wl_seat::Request,
        _: &Agent,
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_seat::Request::GetPointer { id } => {
                state.remote.agent.pointers.push(init.init(id, Agent))
            }
            wl_seat::Request::GetKeyboard { id } => {
                let keyboard = init.init(id, Agent);
                state.configure_keyboard(&keyboard);
                state.remote.agent.keyboards.push(keyboard);
            }
            wl_seat::Request::GetTouch { .. } => {
                seat.post_error(
                    wl_seat::Error::MissingCapability,
                    "Tandem has no touch device",
                );
                return;
            }
            _ => return,
        }
        state.agent_devices_changed(&seat.id());
    }
}

impl Dispatch<WlPointer, Agent> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlPointer,
        _: wayland_server::protocol::wl_pointer::Request,
        _: &Agent,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
    fn destroyed(state: &mut Self, _: ClientId, res: &WlPointer, _: &Agent) {
        state.remote.agent.pointers.retain(|p| p != res);
        state.agent_devices_changed(&res.id());
    }
}

impl Dispatch<WlKeyboard, Agent> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlKeyboard,
        _: wayland_server::protocol::wl_keyboard::Request,
        _: &Agent,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
    fn destroyed(state: &mut Self, _: ClientId, res: &WlKeyboard, _: &Agent) {
        state.remote.agent.keyboards.retain(|k| k != res);
        state.agent_devices_changed(&res.id());
    }
}
