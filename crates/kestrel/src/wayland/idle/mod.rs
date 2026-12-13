mod notify;

use wayland_protocols::ext::idle_notify::v1::server::ext_idle_notifier_v1::ExtIdleNotifierV1;
use wayland_server::DisplayHandle;

use crate::state::State;

pub(crate) fn create_globals(display: &DisplayHandle) {
    display.create_global::<State, ExtIdleNotifierV1, ()>(1, ());
}
