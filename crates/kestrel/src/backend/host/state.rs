use std::time::Duration;

use kestrel_protocols::window::client::{kestrel_window_manager_v1, kestrel_window_state_v1};
use wayland_client::backend::ObjectId;

use wayland_client::globals::GlobalListContents;
use wayland_client::protocol::{
    wl_callback, wl_compositor, wl_keyboard, wl_pointer, wl_registry, wl_surface,
};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols::wp::cursor_shape::v1::client::{
    wp_cursor_shape_device_v1, wp_cursor_shape_manager_v1,
};
use wayland_protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1, wp_fractional_scale_v1,
};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

use crate::backend::Event as HostEvent;
use crate::backend::host::feedback::{DmabufFormats, FeedbackBuilder};
use crate::surface::Shown;

pub(crate) const SCALE_DENOMINATOR: u32 = 120;

pub(crate) struct Sizing {
    pub(crate) surface: ObjectId,
    pub(crate) configured: bool,
    pub(crate) reconfigured: bool,
    pub(crate) size: (u32, u32),
    pending_size: (u32, u32),
    pub(crate) scale: u32,
}

impl Sizing {
    pub(crate) fn new(surface: ObjectId, size: (u32, u32)) -> Self {
        Self {
            surface,
            configured: false,
            reconfigured: false,
            size,
            pending_size: size,
            scale: SCALE_DENOMINATOR,
        }
    }
}

type Workspace = ((u32, u32), (i32, i32));

pub(crate) struct HostState {
    pub(crate) workspace: Option<Workspace>,
    pub(crate) sizings: Vec<Sizing>,
    pub(crate) pointer_output: u32,
    pub(crate) events: Vec<HostEvent>,
    pub(crate) pointer: Option<wl_pointer::WlPointer>,
    pub(crate) keyboard: Option<wl_keyboard::WlKeyboard>,
    pub(crate) cursor_shapes: wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
    pub(crate) cursor_device: Option<wp_cursor_shape_device_v1::WpCursorShapeDeviceV1>,
    pub(crate) enter_serial: Option<u32>,
    pub(crate) feedback: FeedbackBuilder,
    pub(crate) formats: Option<DmabufFormats>,
}

impl HostState {
    pub(crate) fn new(cursor_shapes: wp_cursor_shape_manager_v1::WpCursorShapeManagerV1) -> Self {
        Self {
            workspace: None,
            sizings: Vec::new(),
            pointer_output: 0,
            events: Vec::new(),
            pointer: None,
            keyboard: None,
            cursor_shapes,
            cursor_device: None,
            enter_serial: None,
            feedback: FeedbackBuilder::default(),
            formats: None,
        }
    }

    pub(crate) fn physical(&self, output: u32, (x, y): (f64, f64)) -> (f64, f64) {
        if let Some(((w, h), _)) = self.workspace {
            let (width, height) = self.sizings[output as usize].size;
            return (
                x * f64::from(w) / f64::from(width),
                y * f64::from(h) / f64::from(height),
            );
        }
        let scale = f64::from(self.sizings[output as usize].scale) / f64::from(SCALE_DENOMINATOR);
        (x * scale, y * scale)
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for HostState {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for HostState {
    fn event(
        _: &mut Self,
        wm_base: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm_base.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, u32> for HostState {
    fn event(
        state: &mut Self,
        surface: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        &output: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            surface.ack_configure(serial);
            let sizing = &mut state.sizings[output as usize];
            if !sizing.configured || sizing.size != sizing.pending_size {
                sizing.size = sizing.pending_size;
                sizing.reconfigured = true;
            }
            sizing.configured = true;
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, u32> for HostState {
    fn event(
        state: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        &output: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_toplevel::Event::Configure { width, height, .. } if width > 0 && height > 0 => {
                state.sizings[output as usize].pending_size = (width as u32, height as u32);
            }
            xdg_toplevel::Event::Close => state.events.push(HostEvent::Close),
            _ => {}
        }
    }
}

impl Dispatch<wp_fractional_scale_v1::WpFractionalScaleV1, u32> for HostState {
    fn event(
        state: &mut Self,
        _: &wp_fractional_scale_v1::WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        &output: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let sizing = &mut state.sizings[output as usize];
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event
            && sizing.scale != scale
        {
            sizing.scale = scale;
            sizing.reconfigured = true;
        }
    }
}

impl Dispatch<wl_callback::WlCallback, u32> for HostState {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        event: wl_callback::Event,
        &output: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { callback_data } = event {
            state.events.push(HostEvent::Frame {
                output,
                time: Duration::from_millis(callback_data.into()),
                released: None,
                left_screen: Vec::new(),
                shown: Some(Shown {
                    time: Duration::from_millis(callback_data.into()),
                    sequence: 0,
                    hardware: false,
                    zero_copy: false,
                    torn: false,
                }),
            });
        }
    }
}

delegate_noop!(HostState: wl_compositor::WlCompositor);
delegate_noop!(HostState: ignore wl_surface::WlSurface);
delegate_noop!(HostState: kestrel_window_manager_v1::KestrelWindowManagerV1);
delegate_noop!(HostState: kestrel_window_state_v1::KestrelWindowStateV1);
delegate_noop!(HostState: wp_viewporter::WpViewporter);
delegate_noop!(HostState: wp_viewport::WpViewport);
delegate_noop!(HostState: wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1);
