use std::fs::{self, File, OpenOptions};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::fs::FileTypeExt;
use std::path::Path;

use gbm::{BufferObject, BufferObjectFlags, Format, Modifier};
use pipewire::spa::sys;
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_buffer_params_v1::{self, ZwpLinuxBufferParamsV1},
    zwp_linux_dmabuf_v1::{self, ZwpLinuxDmabufV1},
};

use crate::Error;
use crate::stream::params::Memory;
use crate::wayland::capture::{Capture, Constraints, DmabufOffer, Events, Outdated};
use crate::wayland::shm::Shm;

const RENDER_NODES: &str = "/dev/dri";

pub(crate) struct Allocator {
    gbm: Option<(gbm::Device<File>, ZwpLinuxDmabufV1)>,
}

pub(crate) struct Slot {
    pub(crate) buffer: WlBuffer,
    pub(crate) outdated: Outdated,
    backing: Backing,
}

enum Backing {
    Shm(Shm, u32),
    Dmabuf(BufferObject<()>, OwnedFd),
}

impl Allocator {
    pub(crate) fn new(capture: &Capture) -> Self {
        let gbm = capture.constraints().dmabuf.as_ref().and_then(|offer| {
            let device = gbm::Device::new(render_node(offer.device)?).ok()?;
            let dmabuf: ZwpLinuxDmabufV1 = capture
                .globals
                .bind(&capture.queue.handle(), 3..=5, ())
                .ok()?;
            Some((device, dmabuf))
        });
        Self { gbm }
    }

    pub(crate) fn modifiers<'a>(&self, constraints: &'a Constraints) -> Option<&'a [u64]> {
        self.gbm.as_ref()?;
        constraints
            .dmabuf
            .as_ref()
            .map(|offer| offer.modifiers.as_slice())
    }

    pub(crate) fn fixate(&self, constraints: &Constraints, wanted: &[u64]) -> Option<u64> {
        let (device, _) = self.gbm.as_ref()?;
        let offer = constraints.dmabuf.as_ref()?;
        let usable: Vec<u64> = wanted
            .iter()
            .copied()
            .filter(|modifier| offer.modifiers.contains(modifier))
            .collect();
        let object = allocate(device, constraints.size, offer, &usable).ok()?;
        Some(object.modifier().into())
    }

    pub(crate) fn slot(
        &self,
        capture: &Capture,
        constraints: &Constraints,
        memory: &Memory,
    ) -> Result<Slot, Error> {
        let (buffer, backing) = match (memory, &self.gbm, &constraints.dmabuf) {
            (Memory::Dmabuf(modifier), Some((device, dmabuf)), Some(offer)) => {
                let object = allocate(device, constraints.size, offer, &[*modifier])?;
                let fd = object.fd_for_plane(0).map_err(|_| Error::Format)?;
                let params = dmabuf.create_params(&capture.queue.handle(), ());
                params.add(
                    fd.as_fd(),
                    0,
                    object.offset(0),
                    object.stride_for_plane(0),
                    (modifier >> 32) as u32,
                    *modifier as u32,
                );
                let buffer = params.create_immed(
                    constraints.size.0 as i32,
                    constraints.size.1 as i32,
                    offer.fourcc,
                    zwp_linux_buffer_params_v1::Flags::empty(),
                    &capture.queue.handle(),
                    (),
                );
                params.destroy();
                (buffer, Backing::Dmabuf(object, fd))
            }
            (Memory::Shm, ..) => {
                let shm = Shm::new(constraints.len())?;
                let buffer = capture.shm_buffer(&shm, constraints);
                (buffer, Backing::Shm(shm, constraints.stride()))
            }
            _ => return Err(Error::Format),
        };
        Ok(Slot {
            buffer,
            outdated: Outdated::Whole,
            backing,
        })
    }
}

impl Slot {
    pub(crate) fn describe(&self, data: &mut sys::spa_data) {
        let (kind, fd, stride, size) = match &self.backing {
            Backing::Shm(shm, stride) => (
                sys::SPA_DATA_MemFd,
                shm.fd().as_raw_fd(),
                *stride,
                shm.bytes().len() as u32,
            ),
            Backing::Dmabuf(object, fd) => (
                sys::SPA_DATA_DmaBuf,
                fd.as_raw_fd(),
                object.stride_for_plane(0),
                object.stride_for_plane(0) * object.height(),
            ),
        };
        data.type_ = kind;
        data.flags = sys::SPA_DATA_FLAG_READABLE;
        data.fd = i64::from(fd);
        data.mapoffset = 0;
        data.maxsize = size;
        data.data = std::ptr::null_mut();
        let chunk = unsafe { &mut *data.chunk };
        chunk.offset = 0;
        chunk.stride = stride as i32;
        chunk.size = size;
    }
}

fn allocate(
    device: &gbm::Device<File>,
    (width, height): (u32, u32),
    offer: &DmabufOffer,
    modifiers: &[u64],
) -> Result<BufferObject<()>, Error> {
    let format = Format::try_from(offer.fourcc).map_err(|_| Error::Format)?;
    Ok(device.create_buffer_object_with_modifiers2(
        width,
        height,
        format,
        modifiers.iter().map(|&modifier| Modifier::from(modifier)),
        BufferObjectFlags::RENDERING,
    )?)
}

fn render_node(device: u64) -> Option<File> {
    fs::read_dir(RENDER_NODES)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| is_render_node(path))
        .find(|path| {
            fs::metadata(path).is_ok_and(|metadata| {
                metadata.file_type().is_char_device()
                    && std::os::unix::fs::MetadataExt::rdev(&metadata) == device
            })
        })
        .and_then(|path| OpenOptions::new().read(true).write(true).open(path).ok())
}

fn is_render_node(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with("renderD"))
}

impl Dispatch<ZwpLinuxDmabufV1, ()> for Events {
    fn event(
        _: &mut Self,
        _: &ZwpLinuxDmabufV1,
        _: zwp_linux_dmabuf_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Events: ignore ZwpLinuxBufferParamsV1);
