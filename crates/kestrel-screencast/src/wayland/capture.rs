use std::collections::HashMap;
use std::io::ErrorKind;

use wayland_client::backend::WaylandError;
use wayland_client::globals::{GlobalList, GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_shm::{self, WlShm};
use wayland_client::protocol::wl_shm_pool::WlShmPool;
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::ext::image_capture_source::v1::client::ext_image_capture_source_v1::ExtImageCaptureSourceV1;
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1},
    ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1, Options},
    ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
};

use crate::Error;
use crate::wayland::cursor::Cursor;
use crate::wayland::shm::Shm;
use crate::wayland::source::{self, Outputs, Target, Toplevels};

const MOST_FAILURES: u32 = 5;
const MOST_AREAS: usize = 32;

#[derive(Clone, PartialEq)]
pub(crate) struct Constraints {
    pub(crate) size: (u32, u32),
    pub(crate) alpha: bool,
    pub(crate) dmabuf: Option<DmabufOffer>,
}

#[derive(Clone, PartialEq)]
pub(crate) struct DmabufOffer {
    pub(crate) device: u64,
    pub(crate) fourcc: u32,
    pub(crate) modifiers: Vec<u64>,
}

impl Constraints {
    pub(crate) fn stride(&self) -> u32 {
        self.size.0 * 4
    }

    pub(crate) fn len(&self) -> usize {
        self.stride() as usize * self.size.1 as usize
    }

    pub(crate) fn shm_format(&self) -> wl_shm::Format {
        if self.alpha {
            wl_shm::Format::Argb8888
        } else {
            wl_shm::Format::Xrgb8888
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Area {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

pub(crate) enum Outdated {
    Whole,
    Areas(Vec<Area>),
}

impl Outdated {
    pub(crate) fn add(&mut self, areas: &[Area]) {
        if let Self::Areas(known) = self {
            known.extend(areas);
            if known.len() > MOST_AREAS {
                *self = Self::Whole;
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Role {
    Picture,
    Cursor,
}

#[derive(Default)]
pub(crate) struct Offered {
    size: Option<(u32, u32)>,
    formats: Vec<wl_shm::Format>,
    device: Option<u64>,
    dmabuf: HashMap<u32, Vec<u64>>,
}

impl Offered {
    fn agreed(&mut self) -> Option<Constraints> {
        let offered = std::mem::take(self);
        let size = offered.size?;
        let alpha = !offered.formats.contains(&wl_shm::Format::Xrgb8888);
        if alpha && !offered.formats.contains(&wl_shm::Format::Argb8888) {
            return None;
        }
        let dmabuf = offered.device.and_then(|device| {
            let (&fourcc, modifiers) = offered.dmabuf.iter().next()?;
            Some(DmabufOffer {
                device,
                fourcc,
                modifiers: modifiers.clone(),
            })
        });
        Some(Constraints {
            size,
            alpha,
            dmabuf,
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Outcome {
    Pending,
    Ready,
    Failed,
}

#[derive(Default)]
pub(crate) struct Negotiation {
    offered: Offered,
    pub(crate) constraints: Option<Constraints>,
    pub(crate) changed: bool,
    pub(crate) outcome: Option<Outcome>,
    pub(crate) damage: Vec<Area>,
    failures: u32,
}

impl Negotiation {
    pub(crate) fn refused(&self) -> bool {
        self.failures >= MOST_FAILURES
    }
}

#[derive(Default)]
pub(crate) struct Events {
    pub(crate) picture: Negotiation,
    pub(crate) pointer: Negotiation,
    stopped: bool,
    pub(crate) toplevels: Toplevels,
    pub(crate) outputs: Outputs,
    pub(crate) cursor: Option<Cursor>,
}

pub(crate) struct Capture {
    connection: Connection,
    pub(crate) queue: EventQueue<Events>,
    pub(crate) events: Events,
    pub(crate) globals: GlobalList,
    pub(crate) manager: ExtImageCopyCaptureManagerV1,
    pub(crate) source: ExtImageCaptureSourceV1,
    pub(crate) target: Target,
    shm: WlShm,
    options: Options,
    session: ExtImageCopyCaptureSessionV1,
    frame: Option<ExtImageCopyCaptureFrameV1>,
}

impl Capture {
    pub(crate) fn new(target: &Target, paints_cursor: bool) -> Result<Self, Error> {
        let connection = Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init::<Events>(&connection)?;
        let handle = queue.handle();
        let manager: ExtImageCopyCaptureManagerV1 = globals.bind(&handle, 1..=1, ())?;
        let shm: WlShm = globals.bind(&handle, 1..=1, ())?;
        let mut events = Events::default();
        let (source, target) = source::create(target, &globals, &mut queue, &mut events)?;
        let options = if paints_cursor {
            Options::PaintCursors
        } else {
            Options::empty()
        };
        let session = manager.create_session(&source, options, &handle, Role::Picture);
        while events.picture.constraints.is_none() && !events.stopped {
            queue.blocking_dispatch(&mut events)?;
        }
        if events.stopped {
            return Err(Error::Stopped);
        }
        events.picture.changed = false;
        Ok(Self {
            connection,
            queue,
            events,
            globals,
            manager,
            source,
            target,
            shm,
            options,
            session,
            frame: None,
        })
    }

    pub(crate) fn connection(&self) -> &Connection {
        &self.connection
    }

    pub(crate) fn constraints(&self) -> &Constraints {
        self.events
            .picture
            .constraints
            .as_ref()
            .expect("captures start once the constraints arrived")
    }

    pub(crate) fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.events.picture.changed)
    }

    pub(crate) fn capture(&mut self, buffer: &WlBuffer, outdated: &Outdated) -> Result<(), Error> {
        let (width, height) = self.constraints().size;
        self.cancel();
        self.events.picture.damage.clear();
        let handle = self.queue.handle();
        let frame = self.session.create_frame(&handle, Role::Picture);
        frame.attach_buffer(buffer);
        match outdated {
            Outdated::Whole => frame.damage_buffer(0, 0, width as i32, height as i32),
            Outdated::Areas(areas) => {
                for area in areas {
                    frame.damage_buffer(area.x, area.y, area.width, area.height);
                }
            }
        }
        frame.capture();
        self.frame = Some(frame);
        self.queue.flush()?;
        Ok(())
    }

    pub(crate) fn restart(&mut self) -> Result<(), Error> {
        self.cancel();
        self.session.destroy();
        let handle = self.queue.handle();
        self.session =
            self.manager
                .create_session(&self.source, self.options, &handle, Role::Picture);
        self.queue.flush()?;
        Ok(())
    }

    pub(crate) fn cancel(&mut self) {
        if let Some(frame) = self.frame.take() {
            frame.destroy();
        }
        self.events.picture.outcome = None;
    }

    pub(crate) fn wait(&mut self) -> Result<Outcome, Error> {
        while self.events.picture.outcome.is_none() && !self.events.stopped {
            self.queue.blocking_dispatch(&mut self.events)?;
        }
        self.outcome()
    }

    pub(crate) fn dispatch(&mut self) -> Result<Outcome, Error> {
        if let Some(guard) = self.queue.prepare_read() {
            match guard.read() {
                Err(WaylandError::Io(error)) if error.kind() == ErrorKind::WouldBlock => {}
                result => {
                    result?;
                }
            }
        }
        self.queue.dispatch_pending(&mut self.events)?;
        self.queue.flush()?;
        self.outcome()
    }

    fn outcome(&mut self) -> Result<Outcome, Error> {
        if self.events.stopped {
            return Err(Error::Stopped);
        }
        let outcome = self
            .events
            .picture
            .outcome
            .take()
            .unwrap_or(Outcome::Pending);
        if outcome != Outcome::Pending
            && let Some(frame) = self.frame.take()
        {
            frame.destroy();
        }
        if outcome == Outcome::Failed && self.events.picture.refused() {
            return Err(Error::Refused);
        }
        Ok(outcome)
    }

    pub(crate) fn shm_buffer(&self, shm: &Shm, constraints: &Constraints) -> WlBuffer {
        let handle = self.queue.handle();
        let pool = self
            .shm
            .create_pool(shm.fd(), constraints.len() as i32, &handle, ());
        let buffer = pool.create_buffer(
            0,
            constraints.size.0 as i32,
            constraints.size.1 as i32,
            constraints.stride() as i32,
            constraints.shm_format(),
            &handle,
            (),
        );
        pool.destroy();
        buffer
    }

    pub(crate) fn shot(&mut self) -> Result<(Constraints, Vec<u8>), Error> {
        loop {
            let constraints = self.constraints().clone();
            let shm = Shm::new(constraints.len())?;
            let buffer = self.shm_buffer(&shm, &constraints);
            self.capture(&buffer, &Outdated::Whole)?;
            let outcome = self.wait()?;
            buffer.destroy();
            if outcome == Outcome::Ready {
                return Ok((constraints, shm.bytes().to_vec()));
            }
        }
    }
}

impl Events {
    fn negotiation(&mut self, role: Role) -> &mut Negotiation {
        match role {
            Role::Picture => &mut self.picture,
            Role::Cursor => &mut self.pointer,
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, Role> for Events {
    fn event(
        events: &mut Self,
        _: &ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        &role: &Role,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, ext_image_copy_capture_session_v1::Event::Stopped) {
            events.stopped |= role == Role::Picture;
            return;
        }
        let negotiation = events.negotiation(role);
        let offered = &mut negotiation.offered;
        match event {
            ext_image_copy_capture_session_v1::Event::BufferSize { width, height } => {
                offered.size = Some((width, height));
            }
            ext_image_copy_capture_session_v1::Event::ShmFormat {
                format: WEnum::Value(format),
            } => offered.formats.push(format),
            ext_image_copy_capture_session_v1::Event::DmabufDevice { device } => {
                offered.device = device.try_into().ok().map(u64::from_ne_bytes);
            }
            ext_image_copy_capture_session_v1::Event::DmabufFormat { format, modifiers } => {
                let modifiers = modifiers
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|bytes| u64::from_ne_bytes(*bytes))
                    .collect();
                offered.dmabuf.insert(format, modifiers);
            }
            ext_image_copy_capture_session_v1::Event::Done => {
                let agreed = offered.agreed();
                if agreed != negotiation.constraints {
                    negotiation.changed = true;
                    negotiation.failures = 0;
                }
                negotiation.constraints = agreed;
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, Role> for Events {
    fn event(
        events: &mut Self,
        _: &ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        &role: &Role,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let negotiation = events.negotiation(role);
        match event {
            ext_image_copy_capture_frame_v1::Event::Damage {
                x,
                y,
                width,
                height,
            } => negotiation.damage.push(Area {
                x,
                y,
                width,
                height,
            }),
            ext_image_copy_capture_frame_v1::Event::Ready => {
                negotiation.outcome = Some(Outcome::Ready);
                negotiation.failures = 0;
            }
            ext_image_copy_capture_frame_v1::Event::Failed { .. } => {
                negotiation.outcome = Some(Outcome::Failed);
                negotiation.failures += 1;
            }
            _ => {}
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Events {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Events: ignore WlShm);
delegate_noop!(Events: WlShmPool);
delegate_noop!(Events: ignore WlBuffer);
delegate_noop!(Events: ExtImageCopyCaptureManagerV1);
