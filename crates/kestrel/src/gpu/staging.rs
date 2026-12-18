use ash::vk;

use crate::Error;
use crate::gpu::{Gpu, HostBuffer};

const UPLOAD_CHUNK: u64 = 8 << 20;
const UPLOAD_ALIGNMENT: u64 = 16;
const UNIFORM_CHUNK: u64 = 64 << 10;
const UNIFORM_ALIGNMENT: u64 = 256;

pub(crate) struct Slice<'a> {
    pub(crate) buffer: vk::Buffer,
    pub(crate) offset: u64,
    pub(crate) bytes: &'a mut [u8],
}

pub(crate) struct Staging {
    chunks: Vec<HostBuffer>,
    current: usize,
    used: u64,
    idle_excess: u32,
    usage: vk::BufferUsageFlags,
    alignment: u64,
    chunk: u64,
}

impl Staging {
    pub(crate) fn uploads() -> Self {
        Self::new(
            vk::BufferUsageFlags::TRANSFER_SRC,
            UPLOAD_ALIGNMENT,
            UPLOAD_CHUNK,
        )
    }

    pub(crate) fn uniforms() -> Self {
        Self::new(
            vk::BufferUsageFlags::UNIFORM_BUFFER,
            UNIFORM_ALIGNMENT,
            UNIFORM_CHUNK,
        )
    }

    fn new(usage: vk::BufferUsageFlags, alignment: u64, chunk: u64) -> Self {
        Self {
            chunks: Vec::new(),
            current: 0,
            used: 0,
            idle_excess: 0,
            usage,
            alignment,
            chunk,
        }
    }

    pub(crate) fn reset(&mut self, gpu: &Gpu) {
        if self.chunks.len() > 1 && self.current == 0 {
            self.idle_excess += 1;
            if self.idle_excess >= 60 {
                for mut extra in self.chunks.drain(1..) {
                    extra.destroy(gpu);
                }
                self.idle_excess = 0;
            }
        } else {
            self.idle_excess = 0;
        }
        self.current = 0;
        self.used = 0;
    }

    pub(crate) fn allocate(&mut self, gpu: &Gpu, len: u64) -> Result<Slice<'_>, Error> {
        loop {
            match self.chunks.get(self.current) {
                Some(chunk)
                    if self.used.next_multiple_of(self.alignment) + len <= chunk.capacity() =>
                {
                    break;
                }
                Some(_) if self.current + 1 < self.chunks.len() => {
                    self.current += 1;
                    self.used = 0;
                }
                _ => {
                    let capacity = self.chunk.max(len.next_power_of_two());
                    self.chunks
                        .push(HostBuffer::new(gpu, capacity, self.usage)?);
                    self.current = self.chunks.len() - 1;
                    self.used = 0;
                }
            }
        }
        let offset = self.used.next_multiple_of(self.alignment);
        self.used = offset + len;
        let chunk = &mut self.chunks[self.current];
        Ok(Slice {
            buffer: chunk.buffer,
            offset,
            bytes: chunk.slice_mut(offset, len),
        })
    }

    pub(crate) fn destroy(&mut self, gpu: &Gpu) {
        for chunk in &mut self.chunks {
            chunk.destroy(gpu);
        }
    }
}
