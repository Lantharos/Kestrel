use ash::vk;

use crate::Error;
use crate::gpu::{Gpu, HostBuffer};

const CHUNK_BYTES: u64 = 8 << 20;
const ALIGNMENT: u64 = 16;

pub(crate) struct Slice<'a> {
    pub(crate) buffer: vk::Buffer,
    pub(crate) offset: u64,
    pub(crate) bytes: &'a mut [u8],
}

#[derive(Default)]
pub(crate) struct Staging {
    chunks: Vec<HostBuffer>,
    current: usize,
    used: u64,
}

impl Staging {
    pub(crate) fn reset(&mut self) {
        self.current = 0;
        self.used = 0;
    }

    pub(crate) fn allocate(&mut self, gpu: &Gpu, len: u64) -> Result<Slice<'_>, Error> {
        loop {
            match self.chunks.get(self.current) {
                Some(chunk) if self.used.next_multiple_of(ALIGNMENT) + len <= chunk.capacity() => {
                    break;
                }
                Some(_) if self.current + 1 < self.chunks.len() => {
                    self.current += 1;
                    self.used = 0;
                }
                _ => {
                    let capacity = CHUNK_BYTES.max(len.next_power_of_two());
                    self.chunks.push(HostBuffer::new(
                        gpu,
                        capacity,
                        vk::BufferUsageFlags::TRANSFER_SRC,
                    )?);
                    self.current = self.chunks.len() - 1;
                    self.used = 0;
                }
            }
        }
        let offset = self.used.next_multiple_of(ALIGNMENT);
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
