use wayland_server::Resource;
use wayland_server::protocol::wl_buffer::WlBuffer;
use wayland_server::protocol::wl_shm::Format;

use crate::Error;
use crate::capture::Session;
use crate::capture::writer::{Job, rows};
use crate::render::Readback;
use crate::render::texture::ClientFormat;
use crate::state::State;
use crate::surface::BufferData;

const BYTES_PER_PIXEL: u32 = 4;

pub(super) fn fourcc(format: Format) -> u32 {
    ClientFormat::from_shm(format as u32)
        .expect("captures offer client formats")
        .fourcc
}

impl State {
    pub(super) fn readback_for(&mut self, index: usize) -> Result<Option<Readback>, Error> {
        self.forget_imports(index);
        let session = &self.captures.sessions[index];
        let Some(buffer) = session
            .frame
            .as_ref()
            .and_then(|frame| frame.buffer.clone())
        else {
            return Ok(None);
        };
        match buffer.data::<BufferData>() {
            Some(BufferData::Shm(_)) => self.memory_readback(index, &buffer),
            Some(BufferData::Dmabuf(_)) => self.imported_readback(index, &buffer),
            None => Ok(None),
        }
    }

    fn memory_readback(
        &mut self,
        index: usize,
        buffer: &WlBuffer,
    ) -> Result<Option<Readback>, Error> {
        self.start_writer()?;
        let session = &self.captures.sessions[index];
        let Some(stride) = shm_stride(buffer, session) else {
            return Ok(None);
        };
        let len = u64::from(stride) * u64::from(session.size.1);
        let kept = session
            .readback
            .filter(|&(id, kept)| kept == len && self.renderer.has_readback(id));
        let id = match kept {
            Some((id, _)) => id,
            None => {
                if let Some((id, _)) = self.captures.sessions[index].readback.take() {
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
            region: self.capture_region(&self.captures.sessions[index].source),
            watched: self.watched(&self.captures.sessions[index].source),
        }))
    }

    fn imported_readback(
        &mut self,
        index: usize,
        buffer: &WlBuffer,
    ) -> Result<Option<Readback>, Error> {
        let Some(BufferData::Dmabuf(dmabuf)) = buffer.data::<BufferData>() else {
            return Ok(None);
        };
        let session = &self.captures.sessions[index];
        let params = &dmabuf.params;
        let fits = params.size == session.size
            && !params.bottom_up
            && params.fourcc == fourcc(session.format())
            && self.renderer.capture_modifiers().contains(&params.modifier);
        if !fits {
            return Ok(None);
        }
        let known = session
            .imports
            .iter()
            .find(|(imported, _)| imported == buffer)
            .map(|&(_, id)| id);
        let id = match known {
            Some(id) => id,
            None => {
                let id = self.renderer.import_readback(params)?;
                self.captures.sessions[index]
                    .imports
                    .push((buffer.clone(), id));
                id
            }
        };
        Ok(Some(Readback {
            id,
            row_length: 0,
            region: self.capture_region(&self.captures.sessions[index].source),
            watched: self.watched(&self.captures.sessions[index].source),
        }))
    }

    pub(super) fn forget_readbacks(&mut self, index: usize) {
        let session = &mut self.captures.sessions[index];
        let kept = session.readback.take().map(|(id, _)| id);
        for id in kept
            .into_iter()
            .chain(session.imports.drain(..).map(|(_, id)| id))
        {
            self.renderer.drop_readback(id);
        }
    }

    fn forget_imports(&mut self, index: usize) {
        let renderer = &mut self.renderer;
        self.captures.sessions[index]
            .imports
            .retain(|(buffer, id)| {
                let usable = buffer.is_alive() && renderer.has_readback(*id);
                if !usable {
                    renderer.drop_readback(*id);
                }
                usable
            });
    }

    pub(super) fn capture_job(&mut self, index: usize) -> Option<Job> {
        let outdated = self.reported_damage(index);
        let session = &self.captures.sessions[index];
        let frame = session.frame.as_ref()?;
        let BufferData::Shm(shm) = frame.buffer.as_ref()?.data::<BufferData>()? else {
            return None;
        };
        let changed = outdated
            .into_iter()
            .chain(frame.outdated.regions().iter().copied());
        let (readback, _) = session.readback?;
        Some(Job {
            frame: frame.resource.clone(),
            readback,
            parts: rows(changed, session.size.1, shm.stride),
            pool: shm.pool.clone(),
            offset: shm.offset as u64,
            memory: self.renderer.lend_readback(readback)?,
        })
    }
}

fn shm_stride(buffer: &WlBuffer, session: &Session) -> Option<u32> {
    let Some(BufferData::Shm(shm)) = buffer.data::<BufferData>() else {
        return None;
    };
    (shm.size == session.size
        && shm.format.fourcc == fourcc(session.format())
        && shm.stride >= session.size.0 * BYTES_PER_PIXEL
        && shm.stride % BYTES_PER_PIXEL == 0)
        .then_some(shm.stride)
}
