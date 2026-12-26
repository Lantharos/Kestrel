mod alpha_modifier;
mod buffers;
pub(crate) mod compositor;
mod content_type;
mod fractional_scale;
mod subsurface;
mod timing;
mod viewporter;

use wayland_protocols::wp::alpha_modifier::v1::server::wp_alpha_modifier_v1::WpAlphaModifierV1;
use wayland_protocols::wp::color_representation::v1::server::wp_color_representation_manager_v1::WpColorRepresentationManagerV1;
use wayland_protocols::wp::content_type::v1::server::wp_content_type_manager_v1::WpContentTypeManagerV1;
use wayland_protocols::wp::fractional_scale::v1::server::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1;
use wayland_protocols::wp::linux_dmabuf::zv1::server::zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1;
use wayland_protocols::wp::linux_drm_syncobj::v1::server::wp_linux_drm_syncobj_manager_v1::WpLinuxDrmSyncobjManagerV1;
use wayland_protocols::wp::viewporter::server::wp_viewporter::WpViewporter;
use wayland_server::DisplayHandle;
use wayland_server::protocol::{
    wl_compositor::WlCompositor, wl_shm::WlShm, wl_subcompositor::WlSubcompositor,
};

pub(crate) use buffers::DmabufFeedback;
pub(crate) use viewporter::Committed;

use crate::state::State;

pub(crate) fn create_globals(display: &DisplayHandle) {
    display.create_global::<State, WlCompositor, ()>(compositor::VERSION, ());
    display.create_global::<State, WlSubcompositor, ()>(1, ());
    display.create_global::<State, WlShm, ()>(2, ());
    display.create_global::<State, ZwpLinuxDmabufV1, ()>(5, ());
    display.create_global::<State, WpLinuxDrmSyncobjManagerV1, ()>(1, ());
    display.create_global::<State, WpViewporter, ()>(1, ());
    display.create_global::<State, WpFractionalScaleManagerV1, ()>(1, ());
    display.create_global::<State, WpContentTypeManagerV1, ()>(1, ());
    display.create_global::<State, WpAlphaModifierV1, ()>(1, ());
    display.create_global::<State, WpColorRepresentationManagerV1, ()>(1, ());
    timing::create_globals(display);
}
