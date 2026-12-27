mod coding;
mod dmabuf;
mod format;
mod shm;

use std::collections::HashSet;

use ash::vk;
use wayland_server::protocol::wl_output::Transform;

pub(crate) use coding::{Coding, Matrix, Video};
pub(crate) use dmabuf::{DmabufParams, DmabufPlane, import, import_capture_target};
use format::CAPTURE_USAGE;
pub(crate) use format::{
    ClientFormat, ImportableModifier, Plane, capture_modifiers, importable_modifiers,
};
pub(crate) use shm::{PendingCopy, Pixels, Rows, ShmUpload, TONE_SIZE};

use crate::Error;
use crate::gpu::{Gpu, OwnedImage};
use crate::output::oriented;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct TextureId(u32);

impl TextureId {
    pub(crate) fn raw(self) -> u64 {
        self.0.into()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    Shm,
    Dmabuf,
    Snapshot,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layout {
    Fresh,
    Sampled,
    Foreign,
}

pub(crate) struct Texture {
    pub(crate) image: vk::Image,
    pub(crate) view: vk::ImageView,
    pub(crate) chroma: Option<OwnedImage>,
    pub(crate) memory: vk::DeviceMemory,
    pub(crate) size: (u32, u32),
    pub(crate) format: ClientFormat,
    pub(crate) source: Source,
    pub(crate) transform: Transform,
    pub(crate) video: Video,
    pub(crate) layout: Layout,
    pub(crate) last_used: u64,
    pub(super) revision: u64,
}

impl Texture {
    fn of(
        gpu: &Gpu,
        size: (u32, u32),
        format: ClientFormat,
        source: Source,
        mut pictures: impl Iterator<Item = Result<OwnedImage, Error>>,
    ) -> Result<Self, Error> {
        let first = pictures.next().expect("every format has a plane")?;
        let chroma = match pictures.next().transpose() {
            Ok(chroma) => chroma,
            Err(error) => {
                first.destroy(gpu);
                return Err(error);
            }
        };
        Ok(Self {
            image: first.image,
            view: first.view,
            chroma,
            memory: first.memory,
            size,
            format,
            source,
            transform: Transform::Normal,
            video: Video::new(size.1, None, None),
            layout: Layout::Fresh,
            last_used: 0,
            revision: 0,
        })
    }

    pub(crate) fn images(&self) -> impl Iterator<Item = vk::Image> {
        let chroma = self.chroma.as_ref().map(|chroma| chroma.image);
        [self.image].into_iter().chain(chroma)
    }

    pub(crate) fn upright_size(&self) -> (u32, u32) {
        oriented(self.transform, self.size)
    }

    pub(crate) fn destroy(&self, gpu: &Gpu) {
        unsafe {
            gpu.device.destroy_image_view(self.view, None);
            gpu.device.destroy_image(self.image, None);
        }
        gpu.free(self.memory);
        if let Some(chroma) = &self.chroma {
            chroma.destroy(gpu);
        }
    }
}

pub(crate) struct LostTexture {
    pub(crate) id: TextureId,
    pub(crate) size: (u32, u32),
    pub(crate) format: ClientFormat,
    pub(crate) source: Source,
}

#[derive(Default)]
pub(crate) struct Textures {
    slots: Vec<Option<Texture>>,
    revision: u64,
    free: Vec<u32>,
    doomed: Vec<TextureId>,
    pinned: HashSet<TextureId>,
}

impl Textures {
    pub(crate) fn changed(&mut self, id: TextureId) {
        self.revision += 1;
        self.get_mut(id).revision = self.revision;
    }

    pub(crate) fn is_plain(&self, id: TextureId) -> bool {
        let texture = self.get(id);
        texture.transform == Transform::Normal && !texture.format.video
    }

    pub(crate) fn code(&mut self, id: TextureId, video: Video) {
        if self.get(id).format.video && self.get(id).video != video {
            self.get_mut(id).video = video;
            self.changed(id);
        }
    }

    pub(crate) fn orient(&mut self, id: TextureId, transform: Transform) {
        if self.get(id).transform != transform {
            self.get_mut(id).transform = transform;
            self.changed(id);
        }
    }

    fn insert(&mut self, mut texture: Texture) -> TextureId {
        self.revision += 1;
        texture.revision = self.revision;
        match self.free.pop() {
            Some(index) => {
                self.slots[index as usize] = Some(texture);
                TextureId(index)
            }
            None => {
                self.slots.push(Some(texture));
                TextureId(self.slots.len() as u32 - 1)
            }
        }
    }

    fn place(&mut self, id: TextureId, texture: Texture) {
        self.slots[id.0 as usize] = Some(texture);
    }

    pub(crate) fn get(&self, id: TextureId) -> &Texture {
        self.slots[id.0 as usize]
            .as_ref()
            .expect("texture ids stay valid until removed")
    }

    pub(crate) fn get_mut(&mut self, id: TextureId) -> &mut Texture {
        self.slots[id.0 as usize]
            .as_mut()
            .expect("texture ids stay valid until removed")
    }

    pub(crate) fn filled(&self, id: TextureId) -> bool {
        let texture = self.get(id);
        texture.source != Source::Shm || texture.layout != Layout::Fresh
    }

    pub(crate) fn remove(&mut self, id: TextureId) {
        self.doomed.push(id);
    }

    pub(crate) fn pin(&mut self, id: TextureId) {
        self.pinned.insert(id);
    }

    pub(crate) fn unpin(&mut self, id: TextureId) {
        self.pinned.remove(&id);
    }

    pub(crate) fn collect(&mut self, gpu: &Gpu, completed: u64, shown: impl Fn(TextureId) -> bool) {
        self.doomed.retain(|&id| {
            if self.pinned.contains(&id) {
                return true;
            }
            let slot = &mut self.slots[id.0 as usize];
            let texture = slot.as_ref().expect("doomed textures are still stored");
            if texture.last_used > completed || shown(id) {
                return true;
            }
            texture.destroy(gpu);
            *slot = None;
            self.free.push(id.0);
            false
        });
    }

    pub(crate) fn lose(&mut self, gpu: &Gpu) -> Vec<LostTexture> {
        let doomed: HashSet<TextureId> = self.doomed.drain(..).collect();
        self.pinned.clear();
        let mut lost = Vec::new();
        for (index, slot) in self.slots.iter_mut().enumerate() {
            let Some(texture) = slot.take() else {
                continue;
            };
            texture.destroy(gpu);
            let id = TextureId(index as u32);
            if doomed.contains(&id) {
                self.free.push(id.0);
                continue;
            }
            lost.push(LostTexture {
                id,
                size: texture.size,
                format: texture.format,
                source: texture.source,
            });
        }
        lost
    }

    pub(crate) fn forget(&mut self, id: TextureId) {
        self.free.push(id.0);
    }

    pub(crate) fn destroy(&mut self, gpu: &Gpu) {
        for texture in self.slots.iter().flatten() {
            texture.destroy(gpu);
        }
        self.slots.clear();
    }
}
