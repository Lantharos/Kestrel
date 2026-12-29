mod buffers;
mod cursor;
mod feedback;
mod seat;
mod state;

use std::os::fd::{AsFd, BorrowedFd};

use kestrel_protocols::window::client::{kestrel_window_manager_v1, kestrel_window_state_v1};
use wayland_client::backend::WaylandError;
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::{wl_compositor, wl_seat, wl_surface};
use wayland_client::{Connection, EventQueue, Proxy, QueueHandle};
use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_manager_v1;
use wayland_protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1, wp_fractional_scale_v1,
};
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1;
use wayland_protocols::wp::linux_drm_syncobj::v1::client::wp_linux_drm_syncobj_manager_v1;
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};
use wayland_server::protocol::wl_output::Transform;

use crate::Error;
use crate::backend::cursor::CursorPainter;
use crate::backend::keyboard::Keyboard;
use crate::backend::{DisplayMode, Event, OutputInfo, Xkb};
use crate::remote::AgentUse;
use crate::render::{NewTarget, Presentation};
use crate::seat::DEFAULT_SHAPE;
use buffers::{Buffers, Dmabuf};
use state::{HostState, SCALE_DENOMINATOR, Sizing};

const DRM_FORMAT_ARGB8888: u32 = u32::from_le_bytes(*b"AR24");
const REFRESH_MILLIHERTZ: u32 = 60_000;

pub(crate) struct Host {
    connection: Connection,
    queue: EventQueue<HostState>,
    state: HostState,
    windows: Vec<HostWindow>,
    main_device: u64,
    preferred_formats: Vec<(u32, u64)>,
    shape: Option<u32>,
    painter: CursorPainter,
    agent_use: Option<AgentUse>,
    pub(crate) keyboard: Keyboard,
    _compositor: wl_compositor::WlCompositor,
}

struct HostWindow {
    surface: wl_surface::WlSurface,
    viewport: wp_viewport::WpViewport,
    buffers: Buffers,
    frame_pending: bool,
    _fractional_scale: wp_fractional_scale_v1::WpFractionalScaleV1,
    tandem: Option<kestrel_window_state_v1::KestrelWindowStateV1>,
    _toplevel: xdg_toplevel::XdgToplevel,
    _xdg_surface: xdg_surface::XdgSurface,
}

struct HostGlobals {
    compositor: wl_compositor::WlCompositor,
    wm_base: xdg_wm_base::XdgWmBase,
    viewporter: wp_viewporter::WpViewporter,
    scales: wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
    dmabuf: zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
    syncobj: wp_linux_drm_syncobj_manager_v1::WpLinuxDrmSyncobjManagerV1,
    tandem: Option<kestrel_window_manager_v1::KestrelWindowManagerV1>,
}

impl HostWindow {
    fn open(globals: &HostGlobals, output: u32, qh: &QueueHandle<HostState>) -> Self {
        let surface = globals.compositor.create_surface(qh, ());
        let viewport = globals.viewporter.get_viewport(&surface, qh, ());
        let fractional_scale = globals.scales.get_fractional_scale(&surface, qh, output);
        globals.dmabuf.get_surface_feedback(&surface, qh, ());
        let surface_sync = globals.syncobj.get_surface(&surface, qh, ());
        let xdg_surface = globals.wm_base.get_xdg_surface(&surface, qh, output);
        let toplevel = xdg_surface.get_toplevel(qh, output);
        let tandem = globals
            .tandem
            .as_ref()
            .map(|manager| manager.get_window_state(&toplevel, qh, ()));
        if tandem.is_some() {
            toplevel.set_title("Tandem".into());
            toplevel.set_app_id("com.lantharos.Tandem".into());
        } else {
            toplevel.set_title(if output == 0 {
                "Kestrel".into()
            } else {
                format!("Kestrel {}", output + 1)
            });
            toplevel.set_app_id("com.lantharos.Kestrel".into());
        }
        surface.commit();
        Self {
            surface,
            viewport,
            buffers: Buffers::new(
                globals.dmabuf.clone(),
                globals.syncobj.clone(),
                surface_sync,
            ),
            frame_pending: false,
            _fractional_scale: fractional_scale,
            tandem,
            _toplevel: toplevel,
            _xdg_surface: xdg_surface,
        }
    }
}

impl Host {
    pub(crate) fn open(
        size: (u32, u32),
        outputs: u32,
        xkb: &Xkb,
        group: u32,
        physical_mm: Option<(i32, i32)>,
    ) -> Result<Self, Error> {
        let connection = Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init::<HostState>(&connection)?;
        let qh = queue.handle();

        let cursor_shapes: wp_cursor_shape_manager_v1::WpCursorShapeManagerV1 =
            globals.bind(&qh, 1..=1, ())?;
        let _seat: wl_seat::WlSeat = globals.bind(&qh, 5..=9, ())?;
        let tandem = physical_mm
            .map(|_| globals.bind(&qh, 5..=5, ()))
            .transpose()?;
        let shared = HostGlobals {
            compositor: globals.bind(&qh, 4..=6, ())?,
            wm_base: globals.bind(&qh, 1..=6, ())?,
            viewporter: globals.bind(&qh, 1..=1, ())?,
            scales: globals.bind(&qh, 1..=1, ())?,
            dmabuf: globals.bind(&qh, 4..=5, ())?,
            syncobj: globals.bind(&qh, 1..=1, ())?,
            tandem,
        };

        let mut state = HostState::new(cursor_shapes);
        state.workspace = physical_mm.map(|mm| (size, mm));
        let windows: Vec<HostWindow> = (0..outputs.max(1))
            .map(|output| {
                let window = HostWindow::open(&shared, output, &qh);
                state.sizings.push(Sizing::new(window.surface.id(), size));
                window
            })
            .collect();
        while !state.sizings.iter().all(|sizing| sizing.configured) || state.formats.is_none() {
            queue.blocking_dispatch(&mut state)?;
        }
        let formats = state.formats.take().expect("the loop waited for formats");
        state.events.clear();
        for sizing in &mut state.sizings {
            sizing.reconfigured = false;
        }

        let mut host = Self {
            connection,
            queue,
            state,
            windows,
            main_device: formats.main_device,
            preferred_formats: formats.preferred,
            shape: Some(DEFAULT_SHAPE),
            painter: CursorPainter::default(),
            agent_use: None,
            keyboard: Keyboard::new(xkb, group)?,
            _compositor: shared.compositor,
        };
        let keymap = host.keyboard.keymap_event()?;
        host.state.events.push(keymap);
        for output in 0..host.windows.len() as u32 {
            let info = host.output_info(output);
            host.state.events.push(Event::OutputAdded(info));
        }
        Ok(host)
    }

    fn display_mode(&self, output: u32) -> DisplayMode {
        DisplayMode {
            size: self.physical_size(output),
            refresh: REFRESH_MILLIHERTZ,
        }
    }

    fn output_info(&self, output: u32) -> OutputInfo {
        OutputInfo {
            key: output,
            name: format!("KESTREL-{}", output + 1),
            make: "Lantharos".into(),
            model: "Kestrel".into(),
            serial: String::new(),
            modes: vec![self.display_mode(output)],
            refused: Vec::new(),
            preferred: self.display_mode(output),
            physical_mm: self.state.workspace.map_or((0, 0), |(_, mm)| mm),
            mounted: Transform::Normal,
            mode: self.physical_size(output),
            refresh: REFRESH_MILLIHERTZ,
            scale_120: self
                .state
                .workspace
                .map_or(self.state.sizings[output as usize].scale, |(size, mm)| {
                    crate::output::default_scale(size, mm)
                }),
            fourcc: DRM_FORMAT_ARGB8888,
            formats: self.preferred_formats.clone(),
            scanout_formats: Vec::new(),
            overlay_formats: Vec::new(),
            vrr_capable: false,
            largest: self.physical_size(output),
            colord: None,
        }
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.connection.as_fd()
    }

    pub(crate) fn main_device(&self) -> u64 {
        self.main_device
    }

    pub(crate) fn in_tandem_window(&self) -> bool {
        self.state.workspace.is_some()
    }

    pub(crate) fn show_agent_use(&mut self, agent_use: Option<AgentUse>) {
        if std::mem::replace(&mut self.agent_use, agent_use) == agent_use {
            return;
        }
        let shown = match agent_use {
            None => kestrel_window_state_v1::AgentUse::None,
            Some(AgentUse::Using) => kestrel_window_state_v1::AgentUse::Using,
            Some(AgentUse::Paused) => kestrel_window_state_v1::AgentUse::Paused,
        };
        for state in self.windows.iter().filter_map(|w| w.tandem.as_ref()) {
            state.set_agent_use(shown);
        }
    }

    fn physical_size(&self, output: u32) -> (u32, u32) {
        if let Some((size, _)) = self.state.workspace {
            return size;
        }
        let sizing = &self.state.sizings[output as usize];
        let scaled = |length: u32| {
            ((length * sizing.scale + SCALE_DENOMINATOR / 2) / SCALE_DENOMINATOR).max(1)
        };
        (scaled(sizing.size.0), scaled(sizing.size.1))
    }

    pub(crate) fn ready(&self, output: u32) -> bool {
        self.windows
            .get(output as usize)
            .is_some_and(|window| !window.frame_pending)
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
        for output in 0..self.windows.len() as u32 {
            if std::mem::take(&mut self.state.sizings[output as usize].reconfigured) {
                let info = self.output_info(output);
                self.state.events.push(Event::OutputChanged(info));
            }
        }
        let mut events = Vec::new();
        for event in std::mem::take(&mut self.state.events) {
            match event {
                Event::Frame { output, .. } => {
                    if let Some(window) = self.windows.get_mut(output as usize) {
                        window.frame_pending = false;
                    }
                    events.push(event);
                }
                Event::KeyboardEnter { keys } => {
                    self.keyboard.release_all(&mut events);
                    self.keyboard.hold(&keys, &mut events);
                    events.push(Event::KeyboardEnter { keys });
                }
                Event::KeyboardLeave => {
                    events.push(event);
                    self.keyboard.release_all(&mut events);
                }
                Event::Key { time, key, pressed } => {
                    self.keyboard.key(time, key, pressed, &mut events);
                }
                event => events.push(event),
            }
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

    pub(crate) fn add_target(&mut self, output: u32, target: NewTarget) {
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
        if let Some(window) = self.windows.get_mut(output as usize) {
            window
                .buffers
                .add(target.id, image, target.timeline, &self.queue.handle());
        }
    }

    pub(crate) fn remove_target(&mut self, id: u32) {
        for window in &mut self.windows {
            window.buffers.remove(id);
        }
    }

    pub(crate) fn present(&mut self, output: u32, presentation: Presentation) {
        let Some(window) = self.windows.get(output as usize) else {
            return;
        };
        window.surface.attach(
            Some(window.buffers.attach(
                presentation.target,
                presentation.acquire,
                presentation.release,
            )),
            0,
            0,
        );
        for rect in &presentation.damage {
            window
                .surface
                .damage_buffer(rect.x0, rect.y0, rect.width(), rect.height());
        }
        self.request_frame(output);
    }

    pub(crate) fn request_frame(&mut self, output: u32) {
        let (width, height) = self.state.sizings[output as usize].size;
        let qh = self.queue.handle();
        let Some(window) = self.windows.get_mut(output as usize) else {
            return;
        };
        window.viewport.set_destination(width as i32, height as i32);
        window.surface.frame(&qh, output);
        window.surface.commit();
        window.frame_pending = true;
    }
}
