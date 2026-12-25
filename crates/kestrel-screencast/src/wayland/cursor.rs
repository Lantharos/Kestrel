use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_pointer::{self, WlPointer};
use wayland_client::protocol::wl_seat::{self, WlSeat};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_cursor_session_v1::{self, ExtImageCopyCaptureCursorSessionV1},
    ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1,
    ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1,
};

use crate::Error;
use crate::wayland::capture::{Capture, Constraints, Events, Outcome, Role};
use crate::wayland::shm::Shm;

#[derive(Default)]
pub(crate) struct Cursor {
    pub(crate) position: Option<(i32, i32)>,
    pub(crate) hotspot: (i32, i32),
    announced_hotspot: (i32, i32),
    pub(crate) moved: bool,
}

pub(crate) struct Bitmap {
    pub(crate) size: (u32, u32),
    pub(crate) pixels: Vec<u8>,
}

type Shot = (Constraints, Vec<u8>, (i32, i32));

pub(crate) struct CursorImage {
    image: ExtImageCopyCaptureSessionV1,
    target: Option<(Constraints, Shm, WlBuffer)>,
    frame: Option<ExtImageCopyCaptureFrameV1>,
    pub(crate) bitmap: Option<Bitmap>,
    pub(crate) fresh: bool,
}

impl CursorImage {
    pub(crate) fn start(capture: &mut Capture) -> Result<Self, Error> {
        let handle = capture.queue.handle();
        let seat: WlSeat = capture.globals.bind(&handle, 1..=9, ())?;
        let pointer = seat.get_pointer(&handle, ());
        let session =
            capture
                .manager
                .create_pointer_cursor_session(&capture.source, &pointer, &handle, ());
        let image = session.get_capture_session(&handle, Role::Cursor);
        capture.events.cursor = Some(Cursor::default());
        Ok(Self {
            image,
            target: None,
            frame: None,
            bitmap: None,
            fresh: false,
        })
    }

    pub(crate) fn service(&mut self, capture: &mut Capture) -> Result<(), Error> {
        let negotiation = &mut capture.events.pointer;
        match negotiation.outcome.take() {
            Some(Outcome::Ready) => {
                if let Some((constraints, shm, _)) = &self.target {
                    self.bitmap = Some(Bitmap {
                        size: constraints.size,
                        pixels: shm.bytes().to_vec(),
                    });
                    self.fresh = true;
                }
                if let Some(cursor) = capture.events.cursor.as_mut() {
                    cursor.hotspot = cursor.announced_hotspot;
                    cursor.moved = true;
                }
                self.request(capture)?;
            }
            Some(Outcome::Failed) if negotiation.refused() => {
                if let Some(frame) = self.frame.take() {
                    frame.destroy();
                }
            }
            Some(Outcome::Failed) => self.request(capture)?,
            Some(Outcome::Pending) => {}
            None if self.frame.is_none()
                && negotiation.constraints.is_some()
                && !negotiation.refused() =>
            {
                self.request(capture)?;
            }
            None => {}
        }
        Ok(())
    }

    /// The pointer's picture and its top left corner, when it is over what's captured.
    pub(crate) fn shot(mut self, capture: &mut Capture) -> Result<Option<Shot>, Error> {
        loop {
            let cursor = capture.events.cursor.as_ref().expect("started");
            let Some((x, y)) = cursor.position else {
                return Ok(None);
            };
            let corner = (
                x - cursor.announced_hotspot.0,
                y - cursor.announced_hotspot.1,
            );
            match capture.events.pointer.outcome.take() {
                Some(Outcome::Ready) => {
                    return Ok(self
                        .target
                        .map(|(constraints, shm, _)| (constraints, shm.bytes().to_vec(), corner)));
                }
                Some(Outcome::Failed) => return Ok(None),
                Some(Outcome::Pending) | None => {}
            }
            if self.frame.is_none() {
                self.request(capture)?;
            }
            capture.queue.blocking_dispatch(&mut capture.events)?;
        }
    }

    fn request(&mut self, capture: &mut Capture) -> Result<(), Error> {
        if let Some(frame) = self.frame.take() {
            frame.destroy();
        }
        let Some(constraints) = capture.events.pointer.constraints.clone() else {
            return Ok(());
        };
        let handle = capture.queue.handle();
        let outdated = self
            .target
            .as_ref()
            .is_none_or(|(known, ..)| *known != constraints);
        if outdated {
            if let Some((_, _, buffer)) = self.target.take() {
                buffer.destroy();
            }
            let shm = Shm::new(constraints.len())?;
            let buffer = capture.shm_buffer(&shm, &constraints);
            self.target = Some((constraints.clone(), shm, buffer));
        }
        let (_, _, buffer) = self.target.as_ref().expect("the target was just made");
        let frame = self.image.create_frame(&handle, Role::Cursor);
        frame.attach_buffer(buffer);
        frame.damage_buffer(0, 0, constraints.size.0 as i32, constraints.size.1 as i32);
        frame.capture();
        self.frame = Some(frame);
        Ok(())
    }
}

impl Dispatch<ExtImageCopyCaptureCursorSessionV1, ()> for Events {
    fn event(
        events: &mut Self,
        _: &ExtImageCopyCaptureCursorSessionV1,
        event: ext_image_copy_capture_cursor_session_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(cursor) = events.cursor.as_mut() else {
            return;
        };
        match event {
            ext_image_copy_capture_cursor_session_v1::Event::Leave => {
                cursor.position = None;
                cursor.moved = true;
            }
            ext_image_copy_capture_cursor_session_v1::Event::Position { x, y } => {
                cursor.position = Some((x, y));
                cursor.moved = true;
            }
            ext_image_copy_capture_cursor_session_v1::Event::Hotspot { x, y } => {
                cursor.announced_hotspot = (x, y);
            }
            _ => {}
        }
    }
}

impl Dispatch<WlSeat, ()> for Events {
    fn event(
        _: &mut Self,
        _: &WlSeat,
        _: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlPointer, ()> for Events {
    fn event(
        _: &mut Self,
        _: &WlPointer,
        _: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Events: ExtImageCopyCaptureSessionV1);
