mod frames;
mod permission;

use wayland_protocols::ext::image_copy_capture::v1::server::{
    ext_image_copy_capture_frame_v1::{ExtImageCopyCaptureFrameV1, FailureReason},
    ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1,
};
use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_buffer::WlBuffer;
use wayland_server::protocol::wl_shm::Format;

pub(crate) use permission::allowed;

use crate::rect::Rect;
use crate::state::State;

#[derive(Clone, PartialEq)]
pub(crate) enum Source {
    Output(u32),
    Window(ObjectId),
}

pub(crate) struct Session {
    pub(crate) resource: ExtImageCopyCaptureSessionV1,
    pub(crate) source: Source,
    pub(crate) size: (u32, u32),
    pub(crate) damage: Vec<Rect>,
    pub(crate) dirty: bool,
    pub(crate) frame: Option<Frame>,
    pub(crate) readback: Option<(u32, u64)>,
    pub(crate) stopped: bool,
    pub(crate) paints_cursor: bool,
    pub(crate) cursor_inside: bool,
}

pub(crate) struct Frame {
    pub(crate) resource: ExtImageCopyCaptureFrameV1,
    pub(crate) buffer: Option<WlBuffer>,
    pub(crate) phase: Phase,
    pub(crate) damage: Vec<Rect>,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Phase {
    Attaching,
    Waiting,
    Copying(u64),
}

#[derive(Default)]
pub(crate) struct Captures {
    pub(crate) sessions: Vec<Session>,
}

impl Captures {
    pub(crate) fn paint_cursors(&self) -> bool {
        self.sessions
            .iter()
            .any(|session| session.paints_cursor && !session.stopped)
    }

    pub(crate) fn watch(&self, source: &Source) -> bool {
        self.sessions
            .iter()
            .any(|session| session.source == *source && !session.stopped)
    }

    pub(crate) fn session_mut(
        &mut self,
        resource: &ExtImageCopyCaptureSessionV1,
    ) -> Option<&mut Session> {
        self.sessions
            .iter_mut()
            .find(|session| session.resource == *resource)
    }
}

impl Source {
    fn format(&self) -> Format {
        match self {
            Self::Output(_) => Format::Xrgb8888,
            Self::Window(_) => Format::Argb8888,
        }
    }
}

impl State {
    pub(crate) fn start_capture(
        &mut self,
        resource: ExtImageCopyCaptureSessionV1,
        source: Source,
        paints_cursor: bool,
    ) {
        let Some(size) = self.capture_size(&source) else {
            resource.stopped();
            return;
        };
        announce(&resource, &source, size);
        let damage = vec![Rect::new(0, 0, i32::MAX / 4, i32::MAX / 4)];
        self.captures.sessions.push(Session {
            resource,
            source,
            size,
            damage,
            dirty: true,
            frame: None,
            readback: None,
            stopped: false,
            paints_cursor,
            cursor_inside: false,
        });
        self.cursor_moved |= paints_cursor;
    }

    pub(crate) fn end_capture(&mut self, resource: &ExtImageCopyCaptureSessionV1) {
        let Some(index) = self
            .captures
            .sessions
            .iter()
            .position(|session| session.resource == *resource)
        else {
            return;
        };
        let session = self.captures.sessions.remove(index);
        self.cursor_moved |= session.paints_cursor;
        if let Some((id, _)) = session.readback {
            self.renderer.drop_readback(id);
        }
    }

    pub(crate) fn stop_captures(&mut self, source: &Source) {
        for session in &mut self.captures.sessions {
            if session.source != *source || session.stopped {
                continue;
            }
            session.stopped = true;
            self.cursor_moved |= session.paints_cursor;
            session.resource.stopped();
            if let Some(frame) = session.frame.take() {
                frame.resource.failed(FailureReason::Stopped);
            }
        }
    }

    pub(crate) fn cursor_over_captures(&mut self) {
        for index in 0..self.captures.sessions.len() {
            let session = &self.captures.sessions[index];
            let Source::Window(root) = &session.source else {
                continue;
            };
            if !session.paints_cursor {
                continue;
            }
            let inside = self.pointer_over(root);
            let session = &mut self.captures.sessions[index];
            session.dirty |= inside || session.cursor_inside;
            session.cursor_inside = inside;
        }
    }

    pub(crate) fn pointer_over(&self, root: &ObjectId) -> bool {
        self.seat
            .pointer_focus
            .as_ref()
            .is_some_and(|focus| self.windows.root_of(&self.root_surface(focus)) == *root)
    }

    pub(crate) fn capture_committed(&mut self, surface: &ObjectId) {
        let root = self.windows.root_of(&self.root_surface(surface));
        for session in &mut self.captures.sessions {
            if session.source == Source::Window(root.clone()) {
                session.dirty = true;
            }
        }
    }

    pub(crate) fn capture_size(&self, source: &Source) -> Option<(u32, u32)> {
        match source {
            Source::Output(key) => {
                let (width, height) = self.output(*key)?.upright();
                Some((width as u32, height as u32))
            }
            Source::Window(id) => {
                let window = self.windows.window(id).filter(|window| window.mapped)?;
                let frame = window.outer(self.windows.frame(window, &self.surfaces)?);
                let scale = self.largest_scale();
                Some((
                    (f64::from(frame.width()) * scale).ceil() as u32,
                    (f64::from(frame.height()) * scale).ceil() as u32,
                ))
            }
        }
    }
}

fn announce(resource: &ExtImageCopyCaptureSessionV1, source: &Source, size: (u32, u32)) {
    resource.buffer_size(size.0, size.1);
    resource.shm_format(source.format());
    resource.done();
}
