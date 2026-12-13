mod inhibit;
mod notify;

use wayland_protocols::ext::idle_notify::v1::server::ext_idle_notifier_v1::ExtIdleNotifierV1;
use wayland_protocols::wp::idle_inhibit::zv1::server::zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1;
use wayland_server::DisplayHandle;

use crate::state::State;

pub(crate) fn create_globals(display: &DisplayHandle) {
    display.create_global::<State, ExtIdleNotifierV1, ()>(2, ());
    display.create_global::<State, ZwpIdleInhibitManagerV1, ()>(1, ());
}
