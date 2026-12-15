use std::io::ErrorKind;

use wayland_client::backend::WaylandError;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_shm::{self, WlShm};
use wayland_client::protocol::wl_shm_pool::WlShmPool;
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1},
    ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1, Options},
    ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
};

use crate::Error;
use crate::shm::Shm;
use crate::source::{self, Outputs, Subject, Toplevels};

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Layout {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) alpha: bool,
}

impl Layout {
    pub(crate) fn stride(self) -> u32 {
        self.width * 4
    }

    fn format(self) -> wl_shm::Format {
        if self.alpha {
            wl_shm::Format::Argb8888
        } else {
            wl_shm::Format::Xrgb8888
        }
    }

    fn len(self) -> usize {
        self.stride() as usize * self.height as usize
    }
}

#[derive(Default)]
pub(crate) struct Events {
    offered: Option<(u32, u32)>,
    formats: Vec<wl_shm::Format>,
    layout: Option<Layout>,
    negotiated: bool,
    stopped: bool,
    frame: Option<Outcome>,
    pub(crate) toplevels: Toplevels,
    pub(crate) outputs: Outputs,
}

#[derive(Clone, Copy, PartialEq)]
enum Outcome {
    Ready,
    Failed,
}

pub(crate) enum Frame<'a> {
    Pending,
    Ready(Layout, &'a [u8]),
    Retry,
}

pub(crate) struct Capture {
    connection: Connection,
    queue: EventQueue<Events>,
    events: Events,
    shm: WlShm,
    session: ExtImageCopyCaptureSessionV1,
    target: Option<(Layout, Shm, WlBuffer)>,
    frame: Option<ExtImageCopyCaptureFrameV1>,
}

impl Capture {
    pub(crate) fn new(subject: &Subject) -> Result<Self, Error> {
        let connection = Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init::<Events>(&connection)?;
        let handle = queue.handle();
        let shm: WlShm = globals.bind(&handle, 1..=1, ())?;
        let manager: ExtImageCopyCaptureManagerV1 = globals.bind(&handle, 1..=1, ())?;
        let mut events = Events::default();
        let source = source::create(&subject.target, &globals, &mut queue, &mut events)?;
        let options = if subject.cursor {
            Options::PaintCursors
        } else {
            Options::empty()
        };
        let session = manager.create_session(&source, options, &handle, ());
        while !events.negotiated && !events.stopped {
            queue.blocking_dispatch(&mut events)?;
        }
        let mut capture = Self {
            connection,
            queue,
            events,
            shm,
            session,
            target: None,
            frame: None,
        };
        capture.ensure_target()?;
        Ok(capture)
    }

    pub(crate) fn layout(&self) -> Layout {
        self.target
            .as_ref()
            .map(|(layout, ..)| *layout)
            .expect("capture starts with a target")
    }

    pub(crate) fn connection(&self) -> &Connection {
        &self.connection
    }

    pub(crate) fn request(&mut self) -> Result<(), Error> {
        self.ensure_target()?;
        let (layout, _, buffer) = self.target.as_ref().ok_or(Error::Stopped)?;
        let handle = self.queue.handle();
        let frame = self.session.create_frame(&handle, ());
        frame.attach_buffer(buffer);
        frame.damage_buffer(0, 0, layout.width as i32, layout.height as i32);
        frame.capture();
        self.frame = Some(frame);
        self.events.frame = None;
        self.queue.flush()?;
        Ok(())
    }

    pub(crate) fn wait(&mut self) -> Result<Frame<'_>, Error> {
        while self.events.frame.is_none() && !self.events.stopped {
            self.queue.blocking_dispatch(&mut self.events)?;
        }
        self.frame()
    }

    pub(crate) fn dispatch(&mut self) -> Result<Frame<'_>, Error> {
        if let Some(guard) = self.queue.prepare_read() {
            match guard.read() {
                Err(WaylandError::Io(error)) if error.kind() == ErrorKind::WouldBlock => {}
                result => {
                    result?;
                }
            }
        }
        self.queue.dispatch_pending(&mut self.events)?;
        self.frame()
    }

    fn frame(&mut self) -> Result<Frame<'_>, Error> {
        if self.events.stopped {
            return Err(Error::Stopped);
        }
        let Some(outcome) = self.events.frame.take() else {
            return Ok(Frame::Pending);
        };
        if let Some(frame) = self.frame.take() {
            frame.destroy();
        }
        let (layout, shm, _) = self.target.as_ref().ok_or(Error::Stopped)?;
        Ok(match outcome {
            Outcome::Ready => Frame::Ready(*layout, &shm.bytes()[..layout.len()]),
            Outcome::Failed => Frame::Retry,
        })
    }

    fn ensure_target(&mut self) -> Result<(), Error> {
        if self.events.stopped {
            return Err(Error::Stopped);
        }
        let layout = self.events.layout.ok_or(Error::Format)?;
        if self
            .target
            .as_ref()
            .is_some_and(|(known, ..)| *known == layout)
        {
            return Ok(());
        }
        if let Some((_, _, buffer)) = self.target.take() {
            buffer.destroy();
        }
        let shm = Shm::new(layout.len())?;
        let handle = self.queue.handle();
        let pool = self
            .shm
            .create_pool(shm.fd(), layout.len() as i32, &handle, ());
        let buffer = pool.create_buffer(
            0,
            layout.width as i32,
            layout.height as i32,
            layout.stride() as i32,
            layout.format(),
            &handle,
            (),
        );
        pool.destroy();
        self.target = Some((layout, shm, buffer));
        Ok(())
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, ()> for Events {
    fn event(
        events: &mut Self,
        _: &ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_image_copy_capture_session_v1::Event::BufferSize { width, height } => {
                events.offered = Some((width, height));
            }
            ext_image_copy_capture_session_v1::Event::ShmFormat {
                format: WEnum::Value(format),
            } => events.formats.push(format),
            ext_image_copy_capture_session_v1::Event::Done => {
                events.negotiated = true;
                events.layout = events.agreed();
                events.formats.clear();
            }
            ext_image_copy_capture_session_v1::Event::Stopped => events.stopped = true,
            _ => {}
        }
    }
}

impl Events {
    fn agreed(&self) -> Option<Layout> {
        let (width, height) = self.offered?;
        let alpha = !self.formats.contains(&wl_shm::Format::Xrgb8888);
        (!alpha || self.formats.contains(&wl_shm::Format::Argb8888)).then_some(Layout {
            width,
            height,
            alpha,
        })
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, ()> for Events {
    fn event(
        events: &mut Self,
        _: &ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_image_copy_capture_frame_v1::Event::Ready => events.frame = Some(Outcome::Ready),
            ext_image_copy_capture_frame_v1::Event::Failed { .. } => {
                events.frame = Some(Outcome::Failed);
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
