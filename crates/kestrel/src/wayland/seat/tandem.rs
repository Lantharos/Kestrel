use crate::seat::Seat;
use crate::state::State;
use wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
    backend::{ClientId, ObjectId},
    protocol::{
        wl_data_device::WlDataDevice,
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
        state.seat_devices_changed(&seat.id());
    }
}

impl Dispatch<WlPointer, Agent> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        pointer: &WlPointer,
        request: wayland_server::protocol::wl_pointer::Request,
        _: &Agent,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if state.seat.settled_on_agent(&pointer.id()) {
            state.pointer_request(pointer, request);
        }
    }
    fn destroyed(state: &mut Self, _: ClientId, res: &WlPointer, _: &Agent) {
        state.remote.agent.pointers.retain(|p| p != res);
        state.seat.pointers.retain(|p| p != res);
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
        state.seat.keyboards.retain(|k| k != res);
        state.agent_devices_changed(&res.id());
    }
}

fn for_agent(resource: &impl Resource) -> bool {
    resource.data::<Agent>().is_some()
}

fn move_matching<T>(from: &mut Vec<T>, to: &mut Vec<T>, matches: impl Fn(&T) -> bool) -> bool {
    let known = to.len();
    to.extend(from.extract_if(.., |device| matches(device)));
    to.len() > known
}

impl Seat {
    pub(crate) fn settled_on_agent(&self, client: &ObjectId) -> bool {
        self.pointers
            .iter()
            .any(|pointer| for_agent(pointer) && pointer.id().same_client_as(client))
            || self
                .keyboards
                .iter()
                .any(|keyboard| for_agent(keyboard) && keyboard.id().same_client_as(client))
    }

    fn holds_own_devices(&self, client: &ObjectId) -> bool {
        self.pointers
            .iter()
            .any(|pointer| !for_agent(pointer) && pointer.id().same_client_as(client))
            || self
                .keyboards
                .iter()
                .any(|keyboard| !for_agent(keyboard) && keyboard.id().same_client_as(client))
    }
}

impl State {
    pub(crate) fn seat_devices_changed(&mut self, client: &ObjectId) {
        let agent = &mut self.remote.agent;
        let seat = &mut self.seat;
        let settles = !seat.holds_own_devices(client);
        let introduced = seat.keyboards.len();
        let pointer = |p: &WlPointer| for_agent(p) && p.id().same_client_as(client);
        let keyboard = |k: &WlKeyboard| for_agent(k) && k.id().same_client_as(client);
        let device = |d: &WlDataDevice| for_agent(d) && d.id().same_client_as(client);
        let moved = if settles {
            move_matching(&mut agent.pointers, &mut seat.pointers, pointer)
                | move_matching(&mut agent.keyboards, &mut seat.keyboards, keyboard)
                | move_matching(&mut agent.devices, &mut seat.data_devices, device)
        } else {
            move_matching(&mut seat.pointers, &mut agent.pointers, pointer)
                | move_matching(&mut seat.keyboards, &mut agent.keyboards, keyboard)
                | move_matching(&mut seat.data_devices, &mut agent.devices, device)
        };
        if !moved {
            return;
        }
        self.text.settle_inputs(client, settles);
        let introduced = self
            .seat
            .keyboards
            .get(introduced..)
            .unwrap_or_default()
            .to_vec();
        for keyboard in introduced {
            self.introduce_keyboard(&keyboard);
        }
        self.agent_devices_changed(client);
    }
}
