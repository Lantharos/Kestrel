mod access;
mod activation;
pub(crate) mod alerts;
pub(crate) mod capture;
mod core;
mod display;
mod displays;
pub(crate) mod glass;
mod idle;
mod lock;
mod motion;
pub(crate) mod seat;
pub(crate) mod shell;
mod shortcuts;
mod socket;
pub(crate) mod strings;
mod tablet;
pub(crate) mod text;
pub(crate) mod toplevels;
mod workspaces;
pub(crate) mod xwayland;

use wayland_server::backend::ClientData;
use wayland_server::{Client, DisplayHandle};

pub(crate) use core::{Committed, DmabufFeedback};
pub(crate) use display::DisplayPower;
pub(crate) use displays::DisplayManager;
pub(crate) use socket::Listener;

pub(crate) struct ClientState {
    pub(crate) inputs: u64,
    pub(crate) xwayland: bool,
    pub(crate) trust: crate::trust::Trust,
}

impl ClientData for ClientState {}

pub(crate) fn unconfined(client: &Client) -> bool {
    client
        .get_data::<ClientState>()
        .is_some_and(|data| !data.trust.confined)
}

pub(crate) fn create_globals(display: &DisplayHandle, permitted: &crate::trust::Permitted) {
    core::create_globals(display);
    access::create_global(display);
    activation::create_globals(display);
    alerts::create_globals(display);
    capture::create_globals(display, permitted);
    shell::create_globals(display, permitted);
    text::create_globals(display);
    seat::create_globals(display);
    glass::create_globals(display);
    idle::create_globals(display);
    lock::create_globals(display);
    motion::create_global(display);
    toplevels::create_globals(display, permitted);
    shortcuts::create_globals(display);
    tablet::create_globals(display);
    displays::create_global(display);
    display::create_globals(display);
    workspaces::create_global(display);
    xwayland::create_globals(display);
    crate::output::create_xdg_global(display);
    crate::trust::create_global(display);
}

/// Lets test clients move the pointer and press its buttons, offered only by
/// a headless Kestrel so a real session never gains another way in.
pub(crate) fn create_test_input(display: &DisplayHandle) {
    seat::create_virtual_pointer(display);
}
