mod core;
pub(crate) mod glass;
mod seat;
pub(crate) mod shell;
pub(crate) mod toplevels;

use wayland_server::DisplayHandle;
use wayland_server::backend::ClientData;

pub(crate) use core::DmabufFeedback;

use crate::state::State;

pub(crate) struct ClientState;

impl ClientData for ClientState {}

pub(crate) fn create_globals(display: &DisplayHandle) {
    core::create_globals(display);
    shell::create_globals(display);
    seat::create_globals(display);
    glass::create_globals(display);
    toplevels::create_globals(display);
    display.create_global::<State, wayland_server::protocol::wl_output::WlOutput, ()>(
        crate::output::VERSION,
        (),
    );
}
