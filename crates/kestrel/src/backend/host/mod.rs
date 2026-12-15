mod buffers;
mod feedback;
mod seat;
mod state;

use std::os::fd::{AsFd, BorrowedFd};

use wayland_client::backend::WaylandError;
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::{wl_compositor, wl_seat, wl_surface};
use wayland_client::{Connection, EventQueue};
use wayland_protocols::wp::cursor_shape::v1::client::{
    wp_cursor_shape_device_v1::Shape, wp_cursor_shape_manager_v1,
};
use wayland_protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1, wp_fractional_scale_v1,
};
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1;
use wayland_protocols::wp::linux_drm_syncobj::v1::client::wp_linux_drm_syncobj_manager_v1;
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

use crate::Error;
use crate::backend::{DisplayMode, Event, OutputInfo};
use crate::render::{NewTarget, Presentation};
use buffers::{Buffers, Dmabuf};
use state::{HostState, OUTPUT, SCALE_DENOMINATOR};

const DRM_FORMAT_ARGB8888: u32 = u32::from_le_bytes(*b"AR24");
const REFRESH_MILLIHERTZ: u32 = 60_000;

pub(crate) struct Host {
    connection: Connection,
    queue: EventQueue<HostState>,
    state: HostState,
    surface: wl_surface::WlSurface,
    viewport: wp_viewport::WpViewport,
    buffers: Buffers,
    main_device: u64,
    preferred_formats: Vec<(u32, u64)>,
    frame_pending: bool,
    _compositor: wl_compositor::WlCompositor,
    _fractional_scale: wp_fractional_scale_v1::WpFractionalScaleV1,
    _toplevel: xdg_toplevel::XdgToplevel,
    _xdg_surface: xdg_surface::XdgSurface,
}

impl Host {
    pub(crate) fn open(size: (u32, u32)) -> Result<Self, Error> {
        let connection = Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init::<HostState>(&connection)?;
        let qh = queue.handle();

        let compositor: wl_compositor::WlCompositor = globals.bind(&qh, 4..=6, ())?;
        let wm_base: xdg_wm_base::XdgWmBase = globals.bind(&qh, 1..=6, ())?;
        let viewporter: wp_viewporter::WpViewporter = globals.bind(&qh, 1..=1, ())?;
        let scales: wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1 =
            globals.bind(&qh, 1..=1, ())?;
        let cursor_shapes: wp_cursor_shape_manager_v1::WpCursorShapeManagerV1 =
            globals.bind(&qh, 1..=1, ())?;
        let _seat: wl_seat::WlSeat = globals.bind(&qh, 5..=9, ())?;
        let dmabuf: zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1 = globals.bind(&qh, 4..=5, ())?;
        let syncobj: wp_linux_drm_syncobj_manager_v1::WpLinuxDrmSyncobjManagerV1 =
            globals.bind(&qh, 1..=1, ())?;

        let surface = compositor.create_surface(&qh, ());
        let viewport = viewporter.get_viewport(&surface, &qh, ());
        let fractional_scale = scales.get_fractional_scale(&surface, &qh, ());
        dmabuf.get_surface_feedback(&surface, &qh, ());
        let surface_sync = syncobj.get_surface(&surface, &qh, ());
        let xdg_surface = wm_base.get_xdg_surface(&surface, &qh, ());
        let toplevel = xdg_surface.get_toplevel(&qh, ());
        toplevel.set_title("Kestrel".into());
        toplevel.set_app_id("com.lantharos.Kestrel".into());
        surface.commit();

        let mut state = HostState::new(size, cursor_shapes);
        while !state.configured || state.formats.is_none() {
            queue.blocking_dispatch(&mut state)?;
        }
        let formats = state.formats.take().expect("the loop waited for formats");
        state.events.clear();
        state.reconfigured = false;

        let mut host = Self {
            connection,
            queue,
            state,
            surface,
            viewport,
            buffers: Buffers::new(dmabuf, syncobj, surface_sync),
            main_device: formats.main_device,
            preferred_formats: formats.preferred,
            frame_pending: false,
            _compositor: compositor,
            _fractional_scale: fractional_scale,
            _toplevel: toplevel,
            _xdg_surface: xdg_surface,
        };
        let info = host.output_info();
        host.state.events.push(Event::OutputAdded(info));
        Ok(host)
    }

    fn display_mode(&self) -> DisplayMode {
        DisplayMode {
            size: self.physical_size(),
            refresh: REFRESH_MILLIHERTZ,
        }
    }

    fn output_info(&self) -> OutputInfo {
        OutputInfo {
            key: OUTPUT,
            name: "KESTREL-1".into(),
            make: "Lantharos".into(),
            model: "Kestrel".into(),
            serial: String::new(),
            modes: vec![self.display_mode()],
            preferred: self.display_mode(),
            physical_mm: (0, 0),
            mode: self.physical_size(),
            refresh: REFRESH_MILLIHERTZ,
            scale_120: self.state.scale,
            fourcc: DRM_FORMAT_ARGB8888,
            formats: self.preferred_formats.clone(),
        }
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.connection.as_fd()
    }

    pub(crate) fn main_device(&self) -> u64 {
        self.main_device
    }

    fn physical_size(&self) -> (u32, u32) {
        let (width, height) = self.state.size;
        let scaled = |length: u32| {
            ((length * self.state.scale + SCALE_DENOMINATOR / 2) / SCALE_DENOMINATOR).max(1)
        };
        (scaled(width), scaled(height))
    }

    pub(crate) fn ready(&self) -> bool {
        !self.frame_pending
    }

    pub(crate) fn dispatch(&mut self) -> Result<Vec<Event>, Error> {
        if let Some(guard) = self.queue.prepare_read() {
            match guard.read() {
                Ok(_) => {}
                Err(WaylandError::Io(error)) if error.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(error) => return Err(error.into()),
            }
        }
        self.queue.dispatch_pending(&mut self.state)?;
        if std::mem::take(&mut self.state.reconfigured) {
            let info = self.output_info();
            self.state.events.push(Event::OutputChanged(info));
        }
        let events = std::mem::take(&mut self.state.events);
        if events
            .iter()
            .any(|event| matches!(event, Event::Frame { .. }))
        {
            self.frame_pending = false;
        }
        Ok(events)
    }

    pub(crate) fn flush(&self) -> Result<(), Error> {
        match self.connection.flush() {
            Err(WaylandError::Io(error)) if error.kind() == std::io::ErrorKind::WouldBlock => {
                Ok(())
            }
            result => Ok(result?),
        }
    }

    pub(crate) fn set_cursor_shape(&self, shape: u32) {
        let (Some(device), Some(serial)) = (&self.state.cursor_device, self.state.enter_serial)
        else {
            return;
        };
        if let Ok(shape) = Shape::try_from(shape) {
            device.set_shape(serial, shape);
        }
    }

    pub(crate) fn hide_cursor(&self) {
        if let (Some(pointer), Some(serial)) = (&self.state.pointer, self.state.enter_serial) {
            pointer.set_cursor(serial, None, 0, 0);
        }
    }

    pub(crate) fn add_target(&mut self, target: NewTarget) {
        let image = Dmabuf {
            size: target.size,
            fourcc: target.fourcc,
            modifier: target.modifier,
            planes: target
                .planes
                .iter()
                .map(|plane| (plane.offset, plane.stride))
                .collect(),
            fd: target.memory,
        };
        self.buffers
            .add(target.id, image, target.timeline, &self.queue.handle());
    }

    pub(crate) fn remove_target(&mut self, id: u32) {
        self.buffers.remove(id);
    }

    pub(crate) fn present(&mut self, presentation: Presentation) {
        self.surface.attach(
            Some(self.buffers.attach(
                presentation.target,
                presentation.acquire,
                presentation.release,
            )),
            0,
            0,
        );
        for rect in &presentation.damage {
            self.surface
                .damage_buffer(rect.x0, rect.y0, rect.width(), rect.height());
        }
        self.request_frame();
    }

    pub(crate) fn request_frame(&mut self) {
        let (width, height) = self.state.size;
        self.viewport.set_destination(width as i32, height as i32);
        self.surface.frame(&self.queue.handle(), ());
        self.surface.commit();
        self.frame_pending = true;
    }
}
