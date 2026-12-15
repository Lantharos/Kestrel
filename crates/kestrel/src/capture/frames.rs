use std::time::{SystemTime, UNIX_EPOCH};

use wayland_protocols::ext::image_copy_capture::v1::server::ext_image_copy_capture_frame_v1::{
    ExtImageCopyCaptureFrameV1, FailureReason,
};
use wayland_server::Resource;
use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_output::Transform;

use crate::Error;
use crate::capture::{Phase, Session, Source, announce};
use crate::rect::{Area, Rect};
use crate::render::{DrawItem, Readback, texture::ClientFormat};
use crate::scene::Element;
use crate::state::State;
use crate::surface::BufferData;

const BYTES_PER_PIXEL: u32 = 4;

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
        match &session.source {
            Source::Output(key) => {
                let key = *key;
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
            Source::Window(_) => session.dirty = true,
        }
    }

    pub(crate) fn captures_due(&self) -> bool {
        self.captures.sessions.iter().any(|session| {
            matches!(session.source, Source::Window(_)) && session.dirty && waiting(session)
        })
    }

    pub(crate) fn output_readbacks(&mut self, key: u32) -> Result<Vec<Readback>, Error> {
        let damage = self
            .output(key)
            .map(|output| output.damage.clone())
            .unwrap_or_default();
        let mut readbacks = Vec::new();
        for index in 0..self.captures.sessions.len() {
            if self.captures.sessions[index].source != Source::Output(key) {
                continue;
            }
            self.captures.sessions[index].damage.extend(&damage);
            if let Some(readback) = self.prepare_readback(index)? {
                readbacks.push(readback);
            }
        }
        Ok(readbacks)
    }

    pub(crate) fn output_captured(&mut self, key: u32) {
        let serial = self.renderer.serial();
        for session in &mut self.captures.sessions {
            if session.source == Source::Output(key)
                && waiting(session)
                && session.readback.is_some()
                && let Some(frame) = session.frame.as_mut()
            {
                frame.phase = Phase::Copying(serial);
                frame.damage = std::mem::take(&mut session.damage);
            }
        }
    }

    pub(crate) fn capture_windows(&mut self) -> Result<(), Error> {
        for index in 0..self.captures.sessions.len() {
            let session = &self.captures.sessions[index];
            let Source::Window(root) = session.source.clone() else {
                continue;
            };
            if !session.dirty || !waiting(session) {
                continue;
            }
            let Some(readback) = self.prepare_readback(index)? else {
                continue;
            };
            let size = self.captures.sessions[index].size;
            let paints_cursor = self.captures.sessions[index].paints_cursor;
            let items = self.window_items(&root, paints_cursor);
            self.renderer.capture(&items, size, &readback)?;
            let serial = self.renderer.serial();
            let session = &mut self.captures.sessions[index];
            session.dirty = false;
            session.damage.clear();
            if let Some(frame) = session.frame.as_mut() {
                frame.phase = Phase::Copying(serial);
            }
        }
        Ok(())
    }

    fn window_items(&self, root: &ObjectId, paints_cursor: bool) -> Vec<DrawItem> {
        let scale = self.largest_scale() as f32;
        let mut cursor = Vec::new();
        if paints_cursor && self.pointer_over(root) {
            self.push_cursor(&mut cursor);
        }
        let elements: Vec<&Element> = self
            .scene
            .elements
            .iter()
            .filter(|element| element.window.as_ref() == Some(root))
            .chain(&cursor)
            .collect();
        let Some(frame) = elements
            .iter()
            .find_map(|element| element.look)
            .map(|look| look.frame)
        else {
            return Vec::new();
        };
        elements
            .into_iter()
            .map(|element| {
                let destination =
                    Area::of(element.rect.translate(-frame.x0, -frame.y0)).scale(scale);
                DrawItem::plain(element.texture, destination, element.source)
            })
            .collect()
    }

    fn prepare_readback(&mut self, index: usize) -> Result<Option<Readback>, Error> {
        let session = &self.captures.sessions[index];
        if !waiting(session) {
            return Ok(None);
        }
        let current = self.capture_size(&session.source);
        let session = &mut self.captures.sessions[index];
        let Some(size) = current else {
            return Ok(None);
        };
        if size != session.size {
            session.size = size;
            announce(&session.resource, &session.source, size);
            fail(session, FailureReason::BufferConstraints);
            return Ok(None);
        }
        let Some(stride) = session
            .frame
            .as_ref()
            .and_then(|frame| frame.buffer.as_ref())
            .and_then(|buffer| shm_stride(buffer, session))
        else {
            fail(session, FailureReason::BufferConstraints);
            return Ok(None);
        };
        let len = u64::from(stride) * u64::from(size.1);
        let kept = session
            .readback
            .filter(|&(id, kept)| kept == len && self.renderer.has_readback(id));
        let id = match kept {
            Some((id, _)) => id,
            None => {
                if let Some((id, _)) = session.readback.take() {
                    self.renderer.drop_readback(id);
                }
                let id = self.renderer.create_readback(len)?;
                self.captures.sessions[index].readback = Some((id, len));
                id
            }
        };
        Ok(Some(Readback {
            id,
            row_length: stride / BYTES_PER_PIXEL,
        }))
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
            let written = self.write_capture(index);
            let damage = self.reported_damage(index);
            let session = &mut self.captures.sessions[index];
            let frame = session.frame.take().expect("checked above");
            if !written {
                frame.resource.failed(FailureReason::Unknown);
                continue;
            }
            frame.resource.transform(Transform::Normal);
            for rect in damage {
                frame
                    .resource
                    .damage(rect.x0, rect.y0, rect.width(), rect.height());
            }
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default();
            frame.resource.presentation_time(
                (now.as_secs() >> 32) as u32,
                now.as_secs() as u32,
                now.subsec_nanos(),
            );
            frame.resource.ready();
        }
    }

    fn write_capture(&mut self, index: usize) -> bool {
        let session = &self.captures.sessions[index];
        let Some((id, len)) = session.readback else {
            return false;
        };
        let Some(BufferData::Shm(shm)) = session
            .frame
            .as_ref()
            .and_then(|frame| frame.buffer.as_ref())
            .and_then(|buffer| buffer.data::<BufferData>())
        else {
            return false;
        };
        let (pool, offset) = (shm.pool.clone(), shm.offset as u64);
        self.renderer
            .read(id, len)
            .is_some_and(|bytes| pool.write(offset, bytes).is_ok())
    }

    fn reported_damage(&self, index: usize) -> Vec<Rect> {
        let session = &self.captures.sessions[index];
        let full = Rect::new(0, 0, session.size.0 as i32, session.size.1 as i32);
        let Source::Output(key) = session.source else {
            return vec![full];
        };
        let (Some(output), Some(frame)) = (self.output(key), session.frame.as_ref()) else {
            return vec![full];
        };
        let bounds = output.rect();
        frame
            .damage
            .iter()
            .map(|rect| rect.intersect(bounds))
            .filter(|rect| !rect.is_empty())
            .map(|rect| output.to_physical(rect).intersect(full))
            .collect()
    }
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
    }
}

fn shm_stride(
    buffer: &wayland_server::protocol::wl_buffer::WlBuffer,
    session: &Session,
) -> Option<u32> {
    let Some(BufferData::Shm(shm)) = buffer.data::<BufferData>() else {
        return None;
    };
    let fourcc = ClientFormat::from_shm(session.source.format() as u32)?.fourcc;
    (shm.size == session.size
        && shm.format.fourcc == fourcc
        && shm.stride >= session.size.0 * BYTES_PER_PIXEL
        && shm.stride % BYTES_PER_PIXEL == 0)
        .then_some(shm.stride)
}
