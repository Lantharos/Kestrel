use std::os::fd::{AsFd, OwnedFd};
use std::sync::{Arc, Mutex};

use rustix::fs::{MemfdFlags, SealFlags};
use wayland_protocols::xdg::toplevel_icon::v1::server::{
    xdg_toplevel_icon_manager_v1::{self, XdgToplevelIconManagerV1},
    xdg_toplevel_icon_v1::{self, XdgToplevelIconV1},
};
use wayland_server::backend::ObjectId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use kestrel_protocols::toplevel_control::server::kestrel_toplevel_control_v1::KestrelToplevelControlV1;

use crate::Error;
use crate::state::State;
use crate::surface::{BufferData, ShmBuffer};
use crate::wayland::strings::{LONGEST_NAME, shortened};

const PREFERRED_SIZE: i32 = 48;
const LARGEST_SIZE: u32 = 512;
const ARGB8888: u32 = u32::from_le_bytes(*b"AR24");
const XRGB8888: u32 = u32::from_le_bytes(*b"XR24");

#[derive(Clone)]
struct Image {
    pixels: Arc<OwnedFd>,
    size: u32,
    scale: i32,
}

#[derive(Clone, Default)]
pub(crate) struct Icon {
    name: Option<String>,
    images: Vec<Image>,
}

impl Icon {
    pub(crate) fn send(&self, control: &KestrelToplevelControlV1) {
        if control.version() < 2 {
            return;
        }
        for image in &self.images {
            control.icon_buffer(image.pixels.as_fd(), image.size, image.scale);
        }
        control.icon(self.name.clone());
    }
}

#[derive(Default)]
pub(crate) struct Draft {
    icon: Icon,
    assigned: bool,
}

type Shared = Mutex<Draft>;

impl GlobalDispatch<XdgToplevelIconManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<XdgToplevelIconManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let manager = data_init.init(resource, ());
        manager.icon_size(PREFERRED_SIZE);
        manager.done();
    }
}

impl Dispatch<XdgToplevelIconManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &XdgToplevelIconManagerV1,
        request: xdg_toplevel_icon_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            xdg_toplevel_icon_manager_v1::Request::CreateIcon { id } => {
                data_init.init(id, Shared::default());
            }
            xdg_toplevel_icon_manager_v1::Request::SetIcon { toplevel, icon } => {
                let icon = icon.map_or_else(Icon::default, |icon| {
                    let mut draft = lock(&icon);
                    draft.assigned = true;
                    draft.icon.clone()
                });
                if let Some(surface) = toplevel.data::<ObjectId>() {
                    state.set_window_icon(surface, icon);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<XdgToplevelIconV1, Shared> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        resource: &XdgToplevelIconV1,
        request: xdg_toplevel_icon_v1::Request,
        draft: &Shared,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let mut draft = draft.lock().expect("the icon lock is never poisoned");
        if draft.assigned && !matches!(request, xdg_toplevel_icon_v1::Request::Destroy) {
            resource.post_error(
                xdg_toplevel_icon_v1::Error::Immutable,
                "the icon was already set on a window",
            );
            return;
        }
        match request {
            xdg_toplevel_icon_v1::Request::SetName { icon_name } => {
                draft.icon.name = Some(shortened(icon_name, LONGEST_NAME));
            }
            xdg_toplevel_icon_v1::Request::AddBuffer { buffer, scale } => {
                let Some(BufferData::Shm(shm)) = buffer.data::<BufferData>().filter(
                    |data| matches!(data, BufferData::Shm(shm) if shm.size.0 == shm.size.1),
                ) else {
                    resource.post_error(
                        xdg_toplevel_icon_v1::Error::InvalidBuffer,
                        "icon buffers are square shared memory",
                    );
                    return;
                };
                let Some(image) = copy_image(shm, scale) else {
                    return;
                };
                draft
                    .icon
                    .images
                    .retain(|known| (known.size, known.scale) != (image.size, image.scale));
                if draft.icon.images.len() < 8 {
                    draft.icon.images.push(image);
                }
            }
            _ => {}
        }
    }
}

impl State {
    fn set_window_icon(&mut self, surface: &ObjectId, icon: Icon) {
        if let Some(window) = self.windows.window_mut(surface) {
            window.listing.controls.send_icon(&icon);
            window.listing.icon = icon;
        }
    }
}

fn lock(icon: &XdgToplevelIconV1) -> std::sync::MutexGuard<'_, Draft> {
    icon.data::<Shared>()
        .expect("icons are created with a draft")
        .lock()
        .expect("the icon lock is never poisoned")
}

fn copy_image(shm: &ShmBuffer, scale: i32) -> Option<Image> {
    let size = shm.size.0;
    let opaque = shm.format.fourcc == XRGB8888;
    if !(1..=LARGEST_SIZE).contains(&size)
        || !(opaque || shm.format.fourcc == ARGB8888)
        || !(1..=8).contains(&scale)
    {
        return None;
    }
    let row = size as usize * 4;
    let byte_len = (size as usize).checked_mul(shm.stride as usize)?;
    let mut pixels = shm.pool.read_range(shm.offset, byte_len, |bytes| {
        let mut packed = Vec::with_capacity(row * size as usize);
        for y in 0..size as usize {
            let start = y * shm.stride as usize;
            packed.extend_from_slice(bytes.get(start..start + row)?);
        }
        Some(packed)
    })??;
    if opaque {
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel[3] = u8::MAX;
        }
    }
    Some(Image {
        pixels: Arc::new(sealed(&pixels).ok()?),
        size,
        scale,
    })
}

fn sealed(bytes: &[u8]) -> Result<OwnedFd, Error> {
    let fd = rustix::fs::memfd_create(
        "kestrel-icon",
        MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
    )?;
    let mut written = 0;
    while written < bytes.len() {
        written += rustix::io::write(&fd, &bytes[written..])?;
    }
    rustix::fs::fcntl_add_seals(
        &fd,
        SealFlags::SHRINK | SealFlags::GROW | SealFlags::WRITE | SealFlags::SEAL,
    )?;
    Ok(fd)
}
