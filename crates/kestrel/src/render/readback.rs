use std::collections::HashMap;

use ash::vk;

use crate::Error;
use crate::gpu::{Gpu, HostBuffer};
use crate::rect::Rect;
use crate::render::draw::{Draw, SAMPLED};
use crate::render::texture::{DmabufParams, Texture, TextureId, import_capture_target};
use crate::render::{DrawItem, Renderer};

pub(crate) struct Readback {
    pub(crate) id: u32,
    pub(crate) row_length: u32,
    pub(crate) region: Option<[u32; 4]>,
    pub(crate) watched: Option<Rect>,
}

#[derive(Clone, Copy)]
pub(crate) enum Target {
    Memory(vk::Buffer, u32, Option<[u32; 4]>),
    Image(vk::Image, Option<[u32; 4]>),
}

#[derive(Default)]
pub(crate) struct Readbacks {
    kept: HashMap<u32, Kept>,
    retired: Vec<Kept>,
    next: u32,
}

struct Kept {
    into: Into,
    last_used: u64,
    canvas: Option<(TextureId, (u32, u32))>,
}

enum Into {
    Memory(Option<HostBuffer>),
    Image(Texture),
}

impl Kept {
    fn destroy(&mut self, gpu: &Gpu) {
        match &mut self.into {
            Into::Memory(Some(buffer)) => buffer.destroy(gpu),
            Into::Memory(None) => {}
            Into::Image(texture) => texture.destroy(gpu),
        }
    }

    fn target(&self, readback: &Readback) -> Option<Target> {
        match &self.into {
            Into::Memory(buffer) => buffer
                .as_ref()
                .map(|buffer| Target::Memory(buffer.buffer, readback.row_length, readback.region)),
            Into::Image(texture) => Some(Target::Image(texture.image, readback.region)),
        }
    }
}

impl Readbacks {
    pub(super) fn destroy(&mut self, gpu: &Gpu) {
        for mut kept in self
            .kept
            .drain()
            .map(|(_, kept)| kept)
            .chain(self.retired.drain(..))
        {
            kept.destroy(gpu);
        }
    }

    pub(super) fn targets<'a>(
        &mut self,
        readbacks: impl IntoIterator<Item = &'a Readback>,
        serial: u64,
    ) -> Vec<Target> {
        readbacks
            .into_iter()
            .filter_map(|readback| {
                let kept = self.kept.get_mut(&readback.id)?;
                kept.last_used = serial;
                kept.target(readback)
            })
            .collect()
    }

    fn insert(&mut self, into: Into) -> u32 {
        self.next += 1;
        self.kept.insert(
            self.next,
            Kept {
                into,
                last_used: 0,
                canvas: None,
            },
        );
        self.next
    }
}

impl Renderer {
    pub(crate) fn create_readback(&mut self, len: u64) -> Result<u32, Error> {
        let buffer = HostBuffer::readback(&self.gpu, len)?;
        Ok(self.readbacks.insert(Into::Memory(Some(buffer))))
    }

    pub(crate) fn import_readback(&mut self, params: &DmabufParams) -> Result<u32, Error> {
        let texture = import_capture_target(&self.gpu, params)?;
        Ok(self.readbacks.insert(Into::Image(texture)))
    }

    pub(crate) fn capture_modifiers(&self) -> &[u64] {
        &self.capture_modifiers
    }

    pub(crate) fn has_readback(&self, id: u32) -> bool {
        self.readbacks
            .kept
            .get(&id)
            .is_some_and(|kept| !matches!(kept.into, Into::Memory(None)))
    }

    pub(crate) fn lend_readback(&mut self, id: u32) -> Option<HostBuffer> {
        let Into::Memory(buffer) = &mut self.readbacks.kept.get_mut(&id)?.into else {
            return None;
        };
        let buffer = buffer.take()?;
        buffer.refresh(&self.gpu);
        Some(buffer)
    }

    pub(crate) fn return_readback(&mut self, id: u32, mut buffer: HostBuffer) {
        match self.readbacks.kept.get_mut(&id) {
            Some(kept) => kept.into = Into::Memory(Some(buffer)),
            None => buffer.destroy(&self.gpu),
        }
    }

    pub(crate) fn read(&mut self, id: u32, len: u64) -> Option<&[u8]> {
        let Into::Memory(Some(buffer)) = &self.readbacks.kept.get(&id)?.into else {
            return None;
        };
        buffer.refresh(&self.gpu);
        buffer.bytes().get(..len as usize)
    }

    pub(crate) fn drop_readback(&mut self, id: u32) {
        if let Some(mut kept) = self.readbacks.kept.remove(&id) {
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
            kept.destroy(gpu);
            false
        });
    }

    pub(crate) fn capture(
        &mut self,
        items: &[DrawItem],
        size: (u32, u32),
        readback: &Readback,
    ) -> Result<(), Error> {
        self.flush_copies();
        let targets = self
            .readbacks
            .targets(std::slice::from_ref(readback), self.serial);
        if let Some(Into::Image(texture)) =
            self.readbacks.kept.get(&readback.id).map(|kept| &kept.into)
        {
            let (image, view) = (texture.image, texture.view);
            Draw::new(self, size, None).snapshot_into(items, image, view, size);
            return Ok(());
        }
        let texture = self.canvas(readback.id, size)?;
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
            .kept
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
        if let Some(kept) = self.readbacks.kept.get_mut(&id) {
            kept.canvas = Some((canvas, size));
        }
        Ok(canvas)
    }
}
