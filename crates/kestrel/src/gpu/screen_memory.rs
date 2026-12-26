use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

use drm::buffer::{Buffer, DrmFourcc};
use drm::control::Device;

use crate::Error;

const TILE: u32 = 64;

pub(crate) struct ScreenMemory(OwnedFd);

pub(crate) struct ScreenBuffer {
    pub(crate) fd: OwnedFd,
    pub(crate) stride: u32,
}

impl AsFd for ScreenMemory {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

impl drm::Device for ScreenMemory {}
impl Device for ScreenMemory {}

impl ScreenMemory {
    pub(crate) fn new(card: OwnedFd) -> Self {
        Self(card)
    }

    pub(crate) fn allocate(&self, (width, height): (u32, u32)) -> Result<ScreenBuffer, Error> {
        let whole_tiles = (width.next_multiple_of(TILE), height.next_multiple_of(TILE));
        let buffer = self.create_dumb_buffer(whole_tiles, DrmFourcc::Xrgb8888, 32)?;
        let stride = buffer.pitch();
        let fd = self.buffer_to_prime_fd(buffer.handle(), drm::CLOEXEC | drm::RDWR);
        self.destroy_dumb_buffer(buffer)?;
        Ok(ScreenBuffer { fd: fd?, stride })
    }
}
