use rustix::time::{ClockId, clock_gettime};
use wayland_protocols::ext::image_copy_capture::v1::server::ext_image_copy_capture_frame_v1::{
    ExtImageCopyCaptureFrameV1, FailureReason,
};
use wayland_server::Resource;
use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_output::Transform;

use crate::Error;
use crate::capture::{Kind, Phase, Session, Source};
use crate::gpu::unless_lost;
use crate::rect::{Area, Rect};
use crate::render::{Damage, DrawItem, Readback};
use crate::scene::Element;
use crate::state::State;
use crate::surface::BufferData;

impl State {
    pub(crate) fn capture_frame(&mut self, frame: &ExtImageCopyCaptureFrameV1) {
        let Some(session) = self.captures.sessions.iter_mut().find(|session| {
            session
                .frame
                .as_ref()
                .is_some_and(|known| known.resource == *frame)
        }) else {
            frame.failed(FailureReason::Unknown);
            return;
        };
        if session.stopped {
            session.frame = None;
            frame.failed(FailureReason::Stopped);
            return;
        }
        if let Some(pending) = session.frame.as_mut() {
            pending.phase = Phase::Waiting;
        }
        if let (Some(key), Kind::Picture) = (session.source.output(), session.kind) {
            let damage = session.damage.clone();
            if let Some(output) = self.output_mut(key) {
                let bounds = output.rect();
                output.damage.extend(
                    damage
                        .iter()
                        .map(|rect| rect.intersect(bounds))
                        .filter(|rect| !rect.is_empty()),
                );
            }
        }
    }

    pub(crate) fn captures_due(&self) -> bool {
        !self.lock.locked
            && self.captures.sessions.iter().any(|session| {
                drawn(session)
                    && session.dirty
                    && waiting(session)
                    && self.capture_size(session).is_some()
            })
    }

    pub(crate) fn output_readbacks(&mut self, key: u32) -> Result<Vec<Readback>, Error> {
        if self.lock.locked {
            return Ok(Vec::new());
        }
        let mut readbacks = Vec::new();
        for index in 0..self.captures.sessions.len() {
            let session = &self.captures.sessions[index];
            if session.source.output() != Some(key) || session.kind != Kind::Picture {
                continue;
            }
            if let Some(readback) = self.prepare_readback(index)? {
                readbacks.push(readback);
            }
        }
        Ok(readbacks)
    }

    pub(crate) fn watched(&self, source: &Source) -> Option<Rect> {
        let Source::Area(key, area) = source else {
            return None;
        };
        let output = self.output(*key)?;
        Some(output.to_physical(area.intersect(output.rect())))
    }

    pub(crate) fn output_captured(&mut self, key: u32, captured: bool, changed: &Damage) {
        let serial = self.renderer.serial();
        let logical: Vec<Rect> = self
            .output(key)
            .into_iter()
            .flat_map(|output| changed.regions().iter().map(|&r| output.to_logical(r)))
            .collect();
        for index in 0..self.captures.sessions.len() {
            let session = &self.captures.sessions[index];
            if session.source.output() != Some(key)
                || session.kind != Kind::Picture
                || !changed.touches(self.watched(&session.source))
            {
                continue;
            }
            let session = &mut self.captures.sessions[index];
            session.damage.extend(&logical);
            if session.damage.len() > 32 {
                let all = session
                    .damage
                    .drain(..)
                    .fold(Rect::default(), |all, rect| all.union(rect));
                session.damage.push(all);
            }
            if waiting(session)
                && let Some(frame) = session.frame.as_mut()
                && frame.readback.is_some()
            {
                if !captured {
                    fail(session, FailureReason::Unknown);
                    continue;
                }
                frame.phase = Phase::Copying(serial);
                frame.taken = clock_gettime(ClockId::Monotonic);
                frame.damage = std::mem::take(&mut session.damage);
            }
        }
    }

    pub(crate) fn capture_drawn(&mut self) -> Result<(), Error> {
        if self.lock.locked {
            return Ok(());
        }
        for index in 0..self.captures.sessions.len() {
            let session = &self.captures.sessions[index];
            if !drawn(session) || !session.dirty || !waiting(session) {
                continue;
            }
            let Some(readback) = self.prepare_readback(index)? else {
                continue;
            };
            if let Err(error) = unless_lost(self.draw_capture(index, &readback))? {
                self.fail_capture(index, &error);
                continue;
            }
            let serial = self.renderer.serial();
            let session = &mut self.captures.sessions[index];
            session.dirty = false;
            session.damage.clear();
            if let Some(frame) = session.frame.as_mut() {
                frame.phase = Phase::Copying(serial);
                frame.taken = clock_gettime(ClockId::Monotonic);
            }
        }
        Ok(())
    }

    fn draw_capture(&mut self, index: usize, readback: &Readback) -> Result<(), Error> {
        let session = &self.captures.sessions[index];
        let (size, source, kind) = (session.size, session.source.clone(), session.kind);
        let items = match (&source, kind) {
            (Source::Window(root), Kind::Picture) => self.window_items(root, session.paints_cursor),
            _ => self.pointer_items(&source)?,
        };
        self.renderer.capture(&items, size, readback)
    }

    fn fail_capture(&mut self, index: usize, error: &Error) {
        eprintln!("kestrel: a capture failed: {error}");
        self.forget_readbacks(index);
        fail(&mut self.captures.sessions[index], FailureReason::Unknown);
    }

    fn window_items(&self, root: &ObjectId, paints_cursor: bool) -> Vec<DrawItem> {
        let scale = self.largest_scale() as f32;
        let mut cursor = Vec::new();
        if paints_cursor && self.pointer_over(root) {
            self.push_cursor(&mut cursor);
        }
        let mut scratch = Vec::new();
        let elements: Vec<&Element> = self
            .target_elements(root, &mut scratch)
            .iter()
            .filter(|element| element.window.as_ref() == Some(root))
            .chain(&cursor)
            .collect();
        let Some(frame) = self.capture_bounds(root) else {
            return Vec::new();
        };
        elements
            .into_iter()
            .map(|element| {
                let destination =
                    Area::of(element.rect.translate(-frame.x0, -frame.y0)).scale(scale);
                DrawItem {
                    edge: element.edge,
                    ..DrawItem::plain(element.texture, destination, element.source)
                }
            })
            .collect()
    }

    fn prepare_readback(&mut self, index: usize) -> Result<Option<Readback>, Error> {
        let session = &self.captures.sessions[index];
        if !waiting(session) {
            return Ok(None);
        }
        let Some(size) = self.capture_size(session) else {
            return Ok(None);
        };
        if size != self.captures.sessions[index].size {
            self.captures.sessions[index].size = size;
            self.announce_constraints(&self.captures.sessions[index]);
            fail(
                &mut self.captures.sessions[index],
                FailureReason::BufferConstraints,
            );
            return Ok(None);
        }
        let readback = match unless_lost(self.readback_for(index))? {
            Ok(readback) => readback,
            Err(error) => {
                self.fail_capture(index, &error);
                return Ok(None);
            }
        };
        let session = &mut self.captures.sessions[index];
        match &readback {
            Some(readback) => {
                if let Some(frame) = session.frame.as_mut() {
                    frame.readback = Some(readback.id);
                }
            }
            None => fail(session, FailureReason::BufferConstraints),
        }
        Ok(readback)
    }

    pub(crate) fn deliver_captures(&mut self) {
        let completed = self.renderer.completed();
        for index in 0..self.captures.sessions.len() {
            let session = &self.captures.sessions[index];
            let Some(frame) = session.frame.as_ref() else {
                continue;
            };
            let Phase::Copying(serial) = frame.phase else {
                continue;
            };
            if serial > completed {
                continue;
            }
            let imported = matches!(
                frame.buffer.as_ref().and_then(|b| b.data::<BufferData>()),
                Some(BufferData::Dmabuf(_))
            );
            if imported {
                let copied = frame.readback.is_some();
                self.finish_capture(index, copied);
            } else if let Some(job) = self.capture_job(index)
                && let Some(writer) = &mut self.captures.writer
            {
                writer.write(job);
                if let Some(frame) = &mut self.captures.sessions[index].frame {
                    frame.phase = Phase::Writing;
                }
            } else {
                self.finish_capture(index, false);
            }
        }
    }

    pub(super) fn finish_capture(&mut self, index: usize, copied: bool) {
        let damage = self.reported_damage(index);
        let session = &mut self.captures.sessions[index];
        if !copied {
            fail(session, FailureReason::Unknown);
            return;
        }
        let Some(frame) = session.frame.take() else {
            return;
        };
        frame.resource.transform(Transform::Normal);
        for rect in damage {
            frame
                .resource
                .damage(rect.x0, rect.y0, rect.width(), rect.height());
        }
        let seconds = frame.taken.tv_sec as u64;
        frame.resource.presentation_time(
            (seconds >> 32) as u32,
            seconds as u32,
            frame.taken.tv_nsec as u32,
        );
        frame.resource.ready();
    }

    pub(super) fn reported_damage(&self, index: usize) -> Vec<Rect> {
        let session = &self.captures.sessions[index];
        let full = Rect::new(0, 0, session.size.0 as i32, session.size.1 as i32);
        let (Some(key), Kind::Picture) = (session.source.output(), session.kind) else {
            return vec![full];
        };
        let (Some(output), Some(frame)) = (self.output(key), session.frame.as_ref()) else {
            return vec![full];
        };
        let (bounds, shift) = match &session.source {
            Source::Area(_, area) => (
                area.intersect(output.rect()),
                (output.origin.0 - area.x0, output.origin.1 - area.y0),
            ),
            _ => (output.rect(), (0, 0)),
        };
        frame
            .damage
            .iter()
            .map(|rect| rect.intersect(bounds))
            .filter(|rect| !rect.is_empty())
            .map(|rect| {
                output
                    .to_physical(rect.translate(shift.0, shift.1))
                    .intersect(full)
            })
            .collect()
    }
}

fn drawn(session: &Session) -> bool {
    matches!(session.source, Source::Window(_)) || session.kind == Kind::Pointer
}

fn waiting(session: &Session) -> bool {
    session
        .frame
        .as_ref()
        .is_some_and(|frame| frame.phase == Phase::Waiting)
}

fn fail(session: &mut Session, reason: FailureReason) {
    if let Some(frame) = session.frame.take() {
        frame.resource.failed(reason);
        session.damage.extend(frame.damage);
    }
}
