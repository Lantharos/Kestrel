use std::ffi::c_void;
use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex};

use rustix::mm::{MapFlags, MremapFlags, ProtFlags};
use wayland_server::Resource;
use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_buffer::WlBuffer;

use crate::Error;
use crate::rect::Rect;
use crate::render::TextureId;
use crate::render::texture::{ClientFormat, DmabufParams};
use crate::state::State;
use crate::surface::{Attached, Content, SyncPoint};

struct Mapping {
    pointer: *mut c_void,
    len: usize,
}

unsafe impl Send for Mapping {}

pub(crate) struct ShmPool {
    mapping: Mutex<Mapping>,
    fd: OwnedFd,
}

impl ShmPool {
    pub(crate) fn new(fd: &OwnedFd, len: usize) -> Result<Self, Error> {
        let pointer = unsafe {
            rustix::mm::mmap(
                std::ptr::null_mut(),
                len,
                ProtFlags::READ,
                MapFlags::SHARED,
                fd,
                0,
            )?
        };
        Ok(Self {
            mapping: Mutex::new(Mapping { pointer, len }),
            fd: fd.try_clone()?,
        })
    }

    pub(crate) fn len(&self) -> usize {
        self.mapping
            .lock()
            .expect("the pool lock is never poisoned")
            .len
    }

    pub(crate) fn resize(&self, len: usize) -> Result<(), Error> {
        let mut mapping = self
            .mapping
            .lock()
            .expect("the pool lock is never poisoned");
        if len <= mapping.len {
            return Ok(());
        }
        mapping.pointer =
            unsafe { rustix::mm::mremap(mapping.pointer, mapping.len, len, MremapFlags::MAYMOVE)? };
        mapping.len = len;
        Ok(())
    }

    pub(crate) fn write(&self, mut offset: u64, mut bytes: &[u8]) -> rustix::io::Result<()> {
        while !bytes.is_empty() {
            let written = rustix::io::pwrite(&self.fd, bytes, offset)?;
            bytes = &bytes[written..];
            offset += written as u64;
        }
        Ok(())
    }

    pub(crate) fn with_bytes<R>(&self, read: impl FnOnce(&[u8]) -> R) -> R {
        let mapping = self
            .mapping
            .lock()
            .expect("the pool lock is never poisoned");
        read(unsafe { std::slice::from_raw_parts(mapping.pointer.cast(), mapping.len) })
    }
}

impl Drop for ShmPool {
    fn drop(&mut self) {
        let mapping = self
            .mapping
            .get_mut()
            .expect("the pool lock is never poisoned");
        let _ = unsafe { rustix::mm::munmap(mapping.pointer, mapping.len) };
    }
}

pub(crate) struct ShmBuffer {
    pub(crate) pool: Arc<ShmPool>,
    pub(crate) offset: usize,
    pub(crate) size: (u32, u32),
    pub(crate) stride: u32,
    pub(crate) format: ClientFormat,
}

pub(crate) struct DmabufBuffer {
    pub(crate) params: DmabufParams,
}

impl Attached {
    fn is_reattached(&self, buffer: Option<&WlBuffer>) -> bool {
        match self {
            Attached::Shm(previous)
            | Attached::Dmabuf {
                buffer: previous,
                release: None,
            } => buffer == Some(previous),
            Attached::Dmabuf { .. } => false,
        }
    }
}

pub(crate) enum BufferData {
    Shm(ShmBuffer),
    Dmabuf(DmabufBuffer),
}

impl State {
    pub(crate) fn apply_buffer(
        &mut self,
        id: &ObjectId,
        buffer: Option<WlBuffer>,
        release: Option<SyncPoint>,
        damage: Vec<Rect>,
    ) {
        let previous = self.surfaces.get_mut(id).and_then(|surface| {
            let attached = surface.attached.take();
            let last_used = surface
                .content
                .map(|content| self.renderer.textures.get(content.texture).last_used);
            attached.map(|attached| (attached, last_used.unwrap_or(0)))
        });
        let previous = previous.filter(|(attached, _)| !attached.is_reattached(buffer.as_ref()));
        let content = match &buffer {
            Some(buffer) => self.content_for(id, buffer),
            None => None,
        };
        let Some(surface) = self.surfaces.get_mut(id) else {
            return;
        };
        let replaced = surface.content.map(|content| content.texture);
        let fresh = replaced != content.map(|content| content.texture);
        surface.content = content;
        match (buffer, content) {
            (Some(buffer), Some(content)) => match buffer.data::<BufferData>() {
                Some(BufferData::Shm(_)) => {
                    if fresh {
                        surface.upload = vec![Rect::new(
                            0,
                            0,
                            content.buffer_size.0 as i32,
                            content.buffer_size.1 as i32,
                        )];
                    } else {
                        surface.upload.extend(damage);
                    }
                    surface.attached = Some(Attached::Shm(buffer));
                }
                _ => surface.attached = Some(Attached::Dmabuf { buffer, release }),
            },
            (Some(buffer), None) => buffer.release(),
            (None, _) => surface.upload.clear(),
        }
        if let Some((attached, last_used)) = previous {
            self.release(attached, last_used);
        }
        if let Some(texture) = replaced.filter(|_| fresh) {
            self.retire_texture(texture);
        }
    }

    pub(crate) fn retire_texture(&mut self, texture: TextureId) {
        let shown = self.surfaces.values().any(|surface| {
            surface
                .content
                .is_some_and(|content| content.texture == texture)
        });
        if !shown && self.orphaned_textures.remove(&texture) {
            self.renderer.textures.remove(texture);
            self.forgotten_buffers.push(texture.raw());
        }
    }

    fn content_for(&mut self, id: &ObjectId, buffer: &WlBuffer) -> Option<Content> {
        match buffer.data::<BufferData>()? {
            BufferData::Shm(shm) => {
                let surface = self.surfaces.get_mut(id)?;
                let reusable = surface.shm_texture.filter(|&texture| {
                    let texture = self.renderer.textures.get(texture);
                    texture.size == shm.size && texture.format.vk == shm.format.vk
                });
                let texture = match reusable {
                    Some(texture) => texture,
                    None => {
                        if let Some(old) = surface.shm_texture.take() {
                            self.renderer.textures.remove(old);
                        }
                        let created = self
                            .renderer
                            .create_shm_texture(shm.size, shm.format)
                            .inspect_err(|error| eprintln!("kestrel: shm texture: {error}"))
                            .ok()?;
                        surface.shm_texture = Some(created);
                        created
                    }
                };
                self.renderer.textures.get_mut(texture).format = shm.format;
                Some(Content {
                    texture,
                    buffer_size: shm.size,
                })
            }
            BufferData::Dmabuf(dmabuf) => Some(Content {
                texture: *self.dmabuf_textures.get(&buffer.id())?,
                buffer_size: dmabuf.params.size,
            }),
        }
    }

    pub(crate) fn release(&mut self, attached: Attached, last_used: u64) {
        if let Some(key) = self.on_screen(&attached) {
            self.held.push((key, attached, last_used));
            return;
        }
        let completed = self.renderer.completed();
        match attached {
            Attached::Shm(buffer) => buffer.release(),
            Attached::Dmabuf {
                release: Some(release),
                ..
            } => {
                let fence = self
                    .frame_fences
                    .iter()
                    .find(|(serial, _)| *serial == last_used && last_used > completed)
                    .and_then(|(_, fence)| fence.try_clone().ok());
                let signalled = match fence {
                    Some(fence) => release.timeline.signal_after(release.point, fence),
                    None => release.timeline.signal(release.point),
                };
                if let Err(error) = signalled {
                    eprintln!("kestrel: release point: {error}");
                }
            }
            Attached::Dmabuf { buffer, .. } if last_used <= completed => buffer.release(),
            Attached::Dmabuf { buffer, .. } => self.releases.push((last_used, buffer)),
        }
    }

    pub(crate) fn release_finished(&mut self) {
        let completed = self.renderer.completed();
        self.releases.retain(|(serial, buffer)| {
            if *serial > completed {
                return true;
            }
            buffer.release();
            false
        });
        self.renderer.collect();
    }
}
