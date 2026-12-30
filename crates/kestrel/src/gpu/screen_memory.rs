use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::Arc;

use drm::buffer::{Buffer, DrmFourcc};
use drm::control::Device;
use gbm::BufferObjectFlags;

use crate::Error;

const TILE: u32 = 64;
const LINEAR: u64 = 0;

#[derive(Clone)]
pub(crate) struct ScreenCard(Arc<OwnedFd>);

pub(crate) enum ScreenMemory {
    Tiled(gbm::Device<ScreenCard>),
    Linear(ScreenCard),
}

pub(crate) struct ScreenBuffer {
    pub(crate) fd: OwnedFd,
    pub(crate) modifier: u64,
    pub(crate) offset: u32,
    pub(crate) stride: u32,
}

impl AsFd for ScreenCard {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

impl drm::Device for ScreenCard {}
impl Device for ScreenCard {}

impl ScreenCard {
    pub(crate) fn new(card: OwnedFd) -> Self {
        Self(Arc::new(card))
    }

    fn allocate(&self, (width, height): (u32, u32)) -> Result<ScreenBuffer, Error> {
        let whole_tiles = (width.next_multiple_of(TILE), height.next_multiple_of(TILE));
        let buffer = self.create_dumb_buffer(whole_tiles, DrmFourcc::Xrgb8888, 32)?;
        let stride = buffer.pitch();
        let fd = self.buffer_to_prime_fd(buffer.handle(), drm::CLOEXEC | drm::RDWR);
        self.destroy_dumb_buffer(buffer)?;
        Ok(ScreenBuffer {
            fd: fd?,
            modifier: LINEAR,
            offset: 0,
            stride,
        })
    }
}

impl ScreenMemory {
    pub(super) fn tiled(card: ScreenCard) -> Result<Self, Error> {
        Ok(Self::Tiled(gbm::Device::new(card)?))
    }

    pub(crate) fn allocate(
        &self,
        size: (u32, u32),
        fourcc: u32,
        modifiers: impl Iterator<Item = u64>,
    ) -> Result<ScreenBuffer, Error> {
        match self {
            Self::Tiled(device) => allocate_tiled(device, size, fourcc, modifiers),
            Self::Linear(card) => card.allocate(size),
        }
    }
}

fn allocate_tiled(
    device: &gbm::Device<ScreenCard>,
    (width, height): (u32, u32),
    fourcc: u32,
    modifiers: impl Iterator<Item = u64>,
) -> Result<ScreenBuffer, Error> {
    let buffer = device.create_buffer_object_with_modifiers2::<()>(
        width,
        height,
        DrmFourcc::try_from(fourcc)?,
        modifiers.map(Into::into),
        BufferObjectFlags::SCANOUT | BufferObjectFlags::RENDERING,
    )?;
    Ok(ScreenBuffer {
        fd: buffer.fd()?,
        modifier: buffer.modifier().into(),
        offset: buffer.offset(0),
        stride: buffer.stride_for_plane(0),
    })
}
