mod color;
mod power;

use kestrel_protocols::color::server::kestrel_color_manager_v1::KestrelColorManagerV1;
use kestrel_protocols::display_power::server::kestrel_display_power_manager_v1::KestrelDisplayPowerManagerV1;
use wayland_server::DisplayHandle;

pub(crate) use power::DisplayPower;

use crate::state::State;

pub(crate) fn create_globals(display: &DisplayHandle) {
    display.create_global::<State, KestrelColorManagerV1, ()>(1, ());
    display.create_global::<State, KestrelDisplayPowerManagerV1, ()>(1, ());
}
