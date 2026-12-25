mod buffers;
mod frames;
mod pointer;
mod recordings;
mod sample;
mod writer;

use rustix::time::Timespec;

use kestrel_protocols::window_recordings::server::kestrel_window_recordings_v1::KestrelWindowRecordingsV1;
use wayland_protocols::ext::image_copy_capture::v1::server::{
    ext_image_copy_capture_frame_v1::{ExtImageCopyCaptureFrameV1, FailureReason},
    ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1,
};
use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_buffer::WlBuffer;
use wayland_server::protocol::wl_shm::Format;

pub(crate) use pointer::Pointer;
pub(crate) use recordings::Recording;

use crate::rect::Rect;
use crate::state::State;

#[derive(Clone, PartialEq)]
pub(crate) enum Source {
    Output(u32),
    Area(u32, Rect),
    Window(ObjectId),
}

impl Source {
    pub(crate) fn output(&self) -> Option<u32> {
        match self {
            Self::Output(key) | Self::Area(key, _) => Some(*key),
            Self::Window(_) => None,
        }
    }

    pub(crate) fn within(&self, other: &Self) -> bool {
        self == other || matches!(other, Self::Output(_)) && self.output() == other.output()
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Kind {
    Picture,
    Pointer,
}

pub(crate) struct Session {
    pub(crate) resource: ExtImageCopyCaptureSessionV1,
    pub(crate) source: Source,
    pub(crate) kind: Kind,
    pub(crate) size: (u32, u32),
    pub(crate) damage: Vec<Rect>,
    pub(crate) dirty: bool,
    pub(crate) frame: Option<Frame>,
    pub(crate) readback: Option<(u32, u64)>,
    pub(crate) imports: Vec<(WlBuffer, u32)>,
    pub(crate) stopped: bool,
    pub(crate) paints_cursor: bool,
    pub(crate) cursor_inside: bool,
    pub(crate) recording: Option<Recording>,
}

pub(crate) struct Frame {
    pub(crate) resource: ExtImageCopyCaptureFrameV1,
    pub(crate) buffer: Option<WlBuffer>,
    pub(crate) outdated: crate::render::Damage,
    pub(crate) phase: Phase,
    pub(crate) damage: Vec<Rect>,
    pub(crate) readback: Option<u32>,
    pub(crate) taken: Timespec,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Phase {
    Attaching,
    Waiting,
    Copying(u64),
    Writing,
}

#[derive(Default)]
pub(crate) struct Captures {
    pub(crate) sessions: Vec<Session>,
    pub(crate) pointers: Vec<Pointer>,
    pub(crate) watchers: Vec<KestrelWindowRecordingsV1>,
    writer: Option<writer::Writer>,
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
            .any(|session| session.source.within(source) && !session.stopped)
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

impl Session {
    fn stop(&mut self) -> bool {
        if self.stopped {
            return false;
        }
        self.stopped = true;
        Recording::end(self);
        self.resource.stopped();
        if let Some(frame) = self.frame.take() {
            frame.resource.failed(FailureReason::Stopped);
        }
        self.paints_cursor
    }

    pub(crate) fn take_back(&mut self, frame: Frame) {
        self.dirty |= matches!(frame.phase, Phase::Copying(_) | Phase::Writing);
        self.damage.extend(frame.damage);
    }

    fn format(&self) -> Format {
        match (&self.source, self.kind) {
            (Source::Output(_) | Source::Area(..), Kind::Picture) => Format::Xrgb8888,
            _ => Format::Argb8888,
        }
    }
}

impl State {
    pub(crate) fn start_capture(
        &mut self,
        resource: ExtImageCopyCaptureSessionV1,
        source: Source,
        kind: Kind,
        paints_cursor: bool,
        recorder: Option<String>,
    ) {
        let mut session = Session {
            resource,
            source,
            kind,
            size: (0, 0),
            damage: vec![Rect::new(0, 0, i32::MAX / 4, i32::MAX / 4)],
            dirty: true,
            frame: None,
            readback: None,
            imports: Vec::new(),
            stopped: false,
            paints_cursor,
            cursor_inside: false,
            recording: recorder.map(Recording::new),
        };
        let Some(size) = self.capture_size(&session) else {
            session.resource.stopped();
            return;
        };
        session.size = size;
        self.announce_constraints(&session);
        self.announce_recording(&mut session);
        self.captures.sessions.push(session);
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
        self.forget_readbacks(index);
        let mut session = self.captures.sessions.remove(index);
        Recording::end(&mut session);
        self.cursor_moved |= session.paints_cursor;
    }

    pub(crate) fn stop_captures(&mut self, source: &Source) {
        for session in &mut self.captures.sessions {
            if session.source.within(source) {
                self.cursor_moved |= session.stop();
            }
        }
        self.stop_pointers(source);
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
        self.track_pointers();
    }

    pub(crate) fn pointer_over(&self, root: &ObjectId) -> bool {
        self.seat
            .pointer_focus
            .as_ref()
            .is_some_and(|focus| self.windows.root_of(&self.root_surface(focus)) == *root)
    }

    pub(crate) fn capture_committed(&mut self, surface: &ObjectId) {
        let root_surface = self.root_surface(surface);
        if self.is_cursor_surface(&root_surface) {
            self.cursor_image_changed();
        }
        let root = self.windows.root_of(&root_surface);
        for session in &mut self.captures.sessions {
            if session.kind == Kind::Picture && session.source == Source::Window(root.clone()) {
                session.dirty = true;
            }
        }
    }

    pub(crate) fn capture_size(&self, session: &Session) -> Option<(u32, u32)> {
        match session.kind {
            Kind::Picture => self.source_size(&session.source),
            Kind::Pointer => Some(self.cursor_capture_size(&session.source)),
        }
    }

    pub(crate) fn source_size(&self, source: &Source) -> Option<(u32, u32)> {
        match source {
            Source::Output(key) => {
                let (width, height) = self.output(*key)?.upright();
                Some((width as u32, height as u32))
            }
            Source::Area(key, area) => {
                let [_, _, width, height] = self.area_pixels(*key, *area)?;
                Some((width, height))
            }
            Source::Window(id) => {
                let frame = self.capture_bounds(id)?;
                let scale = self.largest_scale();
                Some((
                    (f64::from(frame.width()) * scale).ceil() as u32,
                    (f64::from(frame.height()) * scale).ceil() as u32,
                ))
            }
        }
    }

    pub(crate) fn source_place(&self, source: &Source) -> Option<(Rect, f64)> {
        match source {
            Source::Output(key) => self
                .output(*key)
                .map(|output| (output.rect(), output.scale)),
            Source::Area(key, area) => self
                .output(*key)
                .map(|output| (area.intersect(output.rect()), output.scale)),
            Source::Window(id) => self
                .capture_bounds(id)
                .map(|frame| (frame, self.largest_scale())),
        }
    }

    pub(crate) fn capture_region(&self, source: &Source) -> Option<[u32; 4]> {
        match source {
            Source::Area(key, area) => self.area_pixels(*key, *area),
            _ => None,
        }
    }

    fn area_pixels(&self, key: u32, area: Rect) -> Option<[u32; 4]> {
        let output = self.output(key)?;
        let (width, height) = output.upright();
        let local = area.translate(-output.origin.0, -output.origin.1);
        let pixel = |length: i32, limit: i32| {
            ((f64::from(length) * output.scale).round() as i32).clamp(0, limit) as u32
        };
        let (x0, y0) = (pixel(local.x0, width), pixel(local.y0, height));
        let (x1, y1) = (pixel(local.x1, width), pixel(local.y1, height));
        (x1 > x0 && y1 > y0).then_some([x0, y0, x1 - x0, y1 - y0])
    }

    pub(crate) fn capture_bounds(&self, id: &ObjectId) -> Option<Rect> {
        let frame = self.window_frame(id)?;
        Some(self.with_popups(id, frame))
    }

    pub(crate) fn with_popups(&self, id: &ObjectId, frame: Rect) -> Rect {
        self.windows
            .popups_of(id)
            .filter(|p| !p.dismissed)
            .filter_map(|popup| {
                let (x, y) = self.windows.surface_origin(&popup.surface)?;
                let (width, height) = self.surfaces.get(&popup.surface)?.size()?;
                let bounds = Rect::new(x, y, width, height);
                let output = self.output_for(bounds)?;
                Some(bounds.intersect(output.rect()))
            })
            .fold(frame, Rect::union)
    }

    pub(crate) fn window_frame(&self, id: &ObjectId) -> Option<Rect> {
        let window = self.windows.window(id).filter(|window| window.mapped)?;
        Some(window.outer(self.windows.frame(window, &self.surfaces)?))
    }

    pub(super) fn announce_constraints(&self, session: &Session) {
        let resource = &session.resource;
        resource.buffer_size(session.size.0, session.size.1);
        resource.shm_format(session.format());
        let modifiers = self.renderer.capture_modifiers();
        if !modifiers.is_empty() {
            resource.dmabuf_device(self.renderer.gpu().render_device.to_ne_bytes().to_vec());
            resource.dmabuf_format(
                buffers::fourcc(session.format()),
                modifiers
                    .iter()
                    .flat_map(|modifier| modifier.to_ne_bytes())
                    .collect(),
            );
        }
        resource.done();
    }
}
