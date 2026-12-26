use std::ffi::c_void;
use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex};

use rustix::fs::{FileType, SealFlags, fcntl_get_seals, fstat};
use rustix::mm::{MapFlags, MremapFlags, ProtFlags};
use wayland_server::Resource;
use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_buffer::WlBuffer;

use crate::Error;
use crate::gpu::unless_lost;
use crate::rect::Rect;
use crate::render::texture::{ClientFormat, DmabufParams, Layout, Pixels, Rows, ShmUpload};
use crate::render::{Renderer, TextureId};
use crate::state::State;
use crate::surface::queue::Unshown;
use crate::surface::{Attached, Content, Surface, SyncPoint};

enum Backing {
    Mapped(*mut c_void),
    Unsealed,
}

struct Mapping {
    backing: Backing,
    len: usize,
}

unsafe impl Send for Mapping {}

pub(crate) struct ShmPool {
    mapping: Mutex<Mapping>,
    fd: OwnedFd,
}

fn verify_backing_size(fd: &OwnedFd, len: usize) -> Result<(), Error> {
    let stat = fstat(fd)?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return Err("shared memory pool must be a regular file".into());
    }
    if stat.st_size < 0 || (stat.st_size as u64) < len as u64 {
        return Err("shared memory pool is smaller than requested".into());
    }
    Ok(())
}

impl ShmPool {
    pub(crate) fn new(fd: &OwnedFd, len: usize) -> Result<Self, Error> {
        verify_backing_size(fd, len)?;
        let sealed = fcntl_get_seals(fd).is_ok_and(|seals| seals.contains(SealFlags::SHRINK));
        let backing = if sealed {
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
            Backing::Mapped(pointer)
        } else {
            Backing::Unsealed
        };
        Ok(Self {
            mapping: Mutex::new(Mapping { backing, len }),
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
        if len < mapping.len {
            return Err("shared memory pools cannot shrink".into());
        }
        if len == mapping.len {
            return Ok(());
        }
        verify_backing_size(&self.fd, len)?;
        let current_len = mapping.len;
        if let Backing::Mapped(pointer) = &mut mapping.backing {
            *pointer =
                unsafe { rustix::mm::mremap(*pointer, current_len, len, MremapFlags::MAYMOVE)? };
        }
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

    pub(crate) fn read_range<R>(
        &self,
        offset: usize,
        len: usize,
        read: impl FnOnce(&[u8]) -> R,
    ) -> Option<R> {
        let mapping = self
            .mapping
            .lock()
            .expect("the pool lock is never poisoned");
        if offset.checked_add(len)? > mapping.len {
            return None;
        }
        match mapping.backing {
            Backing::Mapped(pointer) => Some(read(unsafe { mapped(pointer, offset, len) })),
            Backing::Unsealed => {
                drop(mapping);
                let mut bytes = vec![0; len];
                self.read_exact(offset, &mut bytes).then(|| read(&bytes))
            }
        }
    }

    fn read_exact(&self, offset: usize, into: &mut [u8]) -> bool {
        let mut done = 0;
        while done < into.len() {
            match rustix::io::pread(&self.fd, &mut into[done..], (offset + done) as u64) {
                Ok(0) => return false,
                Ok(read) => done += read,
                Err(rustix::io::Errno::INTR) => {}
                Err(_) => return false,
            }
        }
        true
    }
}

unsafe fn mapped<'a>(pointer: *mut c_void, offset: usize, len: usize) -> &'a [u8] {
    unsafe { std::slice::from_raw_parts(pointer.cast::<u8>().add(offset), len) }
}

impl Drop for ShmPool {
    fn drop(&mut self) {
        let mapping = self
            .mapping
            .get_mut()
            .expect("the pool lock is never poisoned");
        if let Backing::Mapped(pointer) = mapping.backing {
            let _ = unsafe { rustix::mm::munmap(pointer, mapping.len) };
        }
    }
}

pub(crate) struct ShmBuffer {
    pub(crate) pool: Arc<ShmPool>,
    pub(crate) offset: usize,
    pub(crate) size: (u32, u32),
    pub(crate) stride: u32,
    pub(crate) format: ClientFormat,
}

impl Pixels for ShmBuffer {
    fn copy(&self, rows: &Rows, into: &mut [u8]) -> bool {
        let mapping = self
            .pool
            .mapping
            .lock()
            .expect("the pool lock is never poisoned");
        if self.offset + rows.end() > mapping.len {
            return false;
        }
        match mapping.backing {
            Backing::Mapped(pointer) => {
                unsafe { mapped(pointer, self.offset, rows.end()) }.copy(rows, into)
            }
            Backing::Unsealed => rows
                .fill(into)
                .all(|(from, into)| self.pool.read_exact(self.offset + from, into)),
        }
    }
}

pub(crate) struct DmabufBuffer {
    pub(crate) params: DmabufParams,
    pub(crate) texture: TextureId,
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
    Dmabuf(Arc<DmabufBuffer>),
}

impl BufferData {
    pub(crate) fn size(&self) -> (u32, u32) {
        match self {
            BufferData::Shm(shm) => shm.size,
            BufferData::Dmabuf(dmabuf) => dmabuf.params.size,
        }
    }
}

impl Surface {
    pub(super) fn queue_upload(&mut self, damage: Vec<Rect>) {
        self.stalled = false;
        if self.upload.is_empty() {
            self.upload = damage;
        } else if !damage.is_empty() {
            let merged: crate::render::Damage = self.upload.drain(..).chain(damage).collect();
            self.upload.extend_from_slice(merged.regions());
        }
    }

    pub(crate) fn upload_pending(&self) -> bool {
        !self.stalled && !self.upload.is_empty() && matches!(self.attached, Some(Attached::Shm(_)))
    }

    fn upload_shm(&mut self, renderer: &mut Renderer) -> Result<(), Error> {
        let (Some(Attached::Shm(buffer)), Some(content)) = (&self.attached, self.content) else {
            return Ok(());
        };
        let Some(BufferData::Shm(shm)) = buffer.data::<BufferData>() else {
            return Ok(());
        };
        let (width, height) = content.buffer_size;
        let bounds = Rect::new(0, 0, width as i32, height as i32);
        if renderer.textures.get(content.texture).layout == Layout::Fresh {
            self.upload = vec![bounds];
        }
        let uploaded = renderer.upload(
            content.texture,
            &ShmUpload {
                pixels: shm,
                stride: shm.stride,
                damage: &self.upload,
            },
        );
        match unless_lost(uploaded)? {
            Ok(true) => self.upload.clear(),
            Ok(false) => self.stalled = true,
            Err(error) => {
                eprintln!("kestrel: a window can't be updated: {error}");
                self.stalled = true;
            }
        }
        Ok(())
    }
}

impl State {
    pub(crate) fn needs_initial_upload(&self) -> bool {
        self.surfaces.values().any(|surface| {
            surface.upload_pending()
                && surface.content.is_some_and(|content| {
                    self.renderer.textures.get(content.texture).layout == Layout::Fresh
                })
        })
    }

    pub(crate) fn upload_surfaces(&mut self) -> Result<(), Error> {
        for surface in self
            .surfaces
            .values_mut()
            .filter(|surface| surface.upload_pending())
        {
            surface.upload_shm(&mut self.renderer)?;
        }
        Ok(())
    }

    pub(crate) fn apply_buffer(
        &mut self,
        id: &ObjectId,
        buffer: Option<WlBuffer>,
        release: Option<SyncPoint>,
        damage: Vec<Rect>,
    ) {
        let content = match &buffer {
            Some(buffer) => match self.content_for(id, buffer) {
                Some(content) => Some(content),
                None => {
                    self.give_back(vec![Unshown {
                        buffer: buffer.clone(),
                        release,
                        blocker: None,
                    }]);
                    return;
                }
            },
            None => None,
        };
        let previous = self.surfaces.get_mut(id).and_then(|surface| {
            let attached = surface.attached.take();
            let last_used = surface
                .content
                .map(|content| self.renderer.textures.get(content.texture).last_used);
            attached.map(|attached| (attached, last_used.unwrap_or(0)))
        });
        let previous = previous.filter(|(attached, _)| !attached.is_reattached(buffer.as_ref()));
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
                        surface.stalled = false;
                        surface.upload = vec![Rect::new(
                            0,
                            0,
                            content.buffer_size.0 as i32,
                            content.buffer_size.1 as i32,
                        )];
                    } else {
                        surface.queue_upload(damage);
                    }
                    surface.attached = Some(Attached::Shm(buffer));
                }
                _ => surface.attached = Some(Attached::Dmabuf { buffer, release }),
            },
            _ => surface.upload.clear(),
        }
        if let Some((attached, last_used)) = previous {
            self.release(attached, last_used);
        }
        if let Some(texture) = replaced.filter(|_| fresh) {
            self.retire_texture(texture);
        }
    }

    pub(crate) fn imported(&self, dmabuf: &Arc<DmabufBuffer>) -> Option<TextureId> {
        self.dmabufs
            .get(&dmabuf.texture)
            .is_some_and(|known| Arc::ptr_eq(known, dmabuf))
            .then_some(dmabuf.texture)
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
                        let created = self
                            .renderer
                            .create_shm_texture(shm.size, shm.format)
                            .inspect_err(|error| eprintln!("kestrel: shm texture: {error}"))
                            .ok()?;
                        if let Some(old) = surface.shm_texture.replace(created) {
                            self.renderer.textures.remove(old);
                        }
                        created
                    }
                };
                self.renderer.textures.get_mut(texture).format = shm.format;
                Some(Content {
                    texture,
                    buffer_size: shm.size,
                    opaque: shm.format.opaque,
                    bottom_up: false,
                })
            }
            BufferData::Dmabuf(dmabuf) => {
                let texture = self.imported(dmabuf)?;
                Some(Content {
                    texture,
                    buffer_size: dmabuf.params.size,
                    opaque: self.renderer.textures.get(texture).format.opaque,
                    bottom_up: dmabuf.params.bottom_up,
                })
            }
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
        self.renderer.collect(|texture| self.scene.shows(texture));
    }
}
