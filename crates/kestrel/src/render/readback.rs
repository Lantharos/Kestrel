use std::collections::HashMap;

use ash::vk;

use crate::Error;
use crate::gpu::{Gpu, HostBuffer};
use crate::render::draw::{Draw, SAMPLED};
use crate::render::texture::TextureId;
use crate::render::{DrawItem, Renderer};

pub(crate) struct Readback {
    pub(crate) id: u32,
    pub(crate) row_length: u32,
}

#[derive(Default)]
pub(crate) struct Readbacks {
    buffers: HashMap<u32, Kept>,
    retired: Vec<Kept>,
    next: u32,
}

struct Kept {
    buffer: HostBuffer,
    last_used: u64,
    canvas: Option<(TextureId, (u32, u32))>,
}

impl Readbacks {
    pub(super) fn destroy(&mut self, gpu: &Gpu) {
        for mut kept in self
            .buffers
            .drain()
            .map(|(_, kept)| kept)
            .chain(self.retired.drain(..))
        {
            kept.buffer.destroy(gpu);
        }
    }

    pub(super) fn targets(
        &mut self,
        readbacks: &[Readback],
        serial: u64,
    ) -> Vec<(vk::Buffer, u32)> {
        readbacks
            .iter()
            .filter_map(|readback| {
                let kept = self.buffers.get_mut(&readback.id)?;
                kept.last_used = serial;
                Some((kept.buffer.buffer, readback.row_length))
            })
            .collect()
    }
}

impl Renderer {
    pub(crate) fn create_readback(&mut self, len: u64) -> Result<u32, Error> {
        let buffer = HostBuffer::new(&self.gpu, len, vk::BufferUsageFlags::TRANSFER_DST)?;
        let readbacks = &mut self.readbacks;
        readbacks.next += 1;
        readbacks.buffers.insert(
            readbacks.next,
            Kept {
                buffer,
                last_used: 0,
                canvas: None,
            },
        );
        Ok(readbacks.next)
    }

    pub(crate) fn has_readback(&self, id: u32) -> bool {
        self.readbacks.buffers.contains_key(&id)
    }

    pub(crate) fn read(&mut self, id: u32, len: u64) -> Option<&[u8]> {
        let kept = self.readbacks.buffers.get_mut(&id)?;
        let len = len.min(kept.buffer.capacity());
        Some(kept.buffer.slice_mut(0, len))
    }

    pub(crate) fn drop_readback(&mut self, id: u32) {
        if let Some(mut kept) = self.readbacks.buffers.remove(&id) {
            if let Some((canvas, _)) = kept.canvas.take() {
                self.textures.remove(canvas);
            }
            self.readbacks.retired.push(kept);
        }
    }

    pub(super) fn collect_readbacks(&mut self, completed: u64) {
        let gpu = &self.gpu;
        self.readbacks.retired.retain_mut(|kept| {
            if kept.last_used > completed {
                return true;
            }
            kept.buffer.destroy(gpu);
            false
        });
    }

    pub(crate) fn capture(
        &mut self,
        items: &[DrawItem],
        size: (u32, u32),
        readback: &Readback,
    ) -> Result<(), Error> {
        let texture = self.canvas(readback.id, size)?;
        self.flush_copies();
        let targets = self
            .readbacks
            .targets(std::slice::from_ref(readback), self.serial);
        let mut draw = Draw::new(self, size, None);
        draw.snapshot(items, texture);
        let image = draw.image_of(texture);
        draw.read_back(image, size, &SAMPLED, &targets);
        self.textures.get_mut(texture).last_used = self.serial;
        Ok(())
    }

    fn canvas(&mut self, id: u32, size: (u32, u32)) -> Result<TextureId, Error> {
        let kept = self
            .readbacks
            .buffers
            .get_mut(&id)
            .expect("captures read back into kept buffers");
        if let Some((canvas, known)) = kept.canvas
            && known == size
        {
            return Ok(canvas);
        }
        if let Some((canvas, _)) = kept.canvas.take() {
            self.textures.remove(canvas);
        }
        let canvas = self.textures.create_snapshot(&self.gpu, size)?;
        if let Some(kept) = self.readbacks.buffers.get_mut(&id) {
            kept.canvas = Some((canvas, size));
        }
        Ok(canvas)
    }
}
