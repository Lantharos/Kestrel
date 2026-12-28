mod draw;
mod effects;
mod frame;
mod glass;
mod item;
mod output;
mod pipeline;
mod present;
mod readback;
mod recover;
mod snapshot;
pub(crate) mod texture;

use std::collections::HashMap;
use std::os::fd::OwnedFd;

use ash::vk;

pub(crate) use draw::{Blend, Picture, Spin};
pub(crate) use effects::Effect;
pub(crate) use glass::{
    Frosting, GlassLens, Lenses, MOST_LENSES, Material, Wallpaper, hide_covered_glass,
};
pub(crate) use item::{
    DrawItem, DropFoot, GlassDraw, GlassDrop, GlassPiece, Pass, SeeThroughDraw, ShadowDraw, Shape,
    TitlebarEdge,
};
pub(crate) use output::{Damage, NewTarget, Slot};
pub(crate) use present::Rendered;
pub(crate) use readback::Readback;
pub(crate) use texture::TextureId;

use crate::Error;
use crate::gpu::{Gpu, ScreenMemory, Staging};
use crate::rect::Rect;
use draw::Draw;
use frame::Frame;
use glass::Level;
use output::View;
use pipeline::Pipelines;
use texture::{ClientFormat, DmabufParams, ImportableModifier, PendingCopy, ShmUpload, Textures};

const FRAMES_IN_FLIGHT: usize = 3;
const OUTPUT_FORMAT: vk::Format = vk::Format::B8G8R8A8_UNORM;
const CANVAS: vk::ImageUsageFlags = vk::ImageUsageFlags::from_raw(
    vk::ImageUsageFlags::COLOR_ATTACHMENT.as_raw()
        | vk::ImageUsageFlags::SAMPLED.as_raw()
        | vk::ImageUsageFlags::TRANSFER_SRC.as_raw(),
);

pub(crate) struct Presentation {
    pub(crate) view: u32,
    pub(crate) target: u32,
    pub(crate) acquire: u64,
    pub(crate) release: u64,
    pub(crate) damage: Vec<Rect>,
    pub(crate) fence: OwnedFd,
}

struct Drawn {
    view: u32,
    index: usize,
    damage: Vec<Rect>,
}

#[derive(PartialEq)]
enum Recording {
    Idle,
    Uploads,
    Drawing,
}

pub(crate) struct Renderer {
    gpu: Gpu,
    pipelines: Pipelines,
    grain: Option<TextureId>,
    effects: effects::Programs,
    pub(crate) textures: Textures,
    importable: Vec<ImportableModifier>,
    frames: Vec<Frame>,
    staging: Vec<Staging>,
    uniforms: Vec<Staging>,
    retired_levels: Vec<(u64, Level)>,
    current: usize,
    recording: Recording,
    copies: Vec<PendingCopy>,
    drawn: Vec<Drawn>,
    serial: u64,
    completed: u64,
    views: HashMap<u32, View>,
    next_view: u32,
    next_target: u32,
    new_targets: Vec<NewTarget>,
    retired: Vec<u32>,
    readbacks: readback::Readbacks,
    capture_modifiers: Vec<u64>,
}

impl Renderer {
    pub(crate) fn venus_without_virgl_modifiers(&self) -> bool {
        self.gpu.hardware_venus && self.gpu.virgl_formats.is_none()
    }

    pub(crate) fn new(
        main_device: u64,
        screen_memory: Option<ScreenMemory>,
    ) -> Result<Self, Error> {
        let gpu = Gpu::new(main_device, screen_memory)?;
        let pipelines = Pipelines::new(&gpu, OUTPUT_FORMAT)?;
        let frames = new_frames(&gpu)?;
        Ok(Self {
            importable: texture::importable_modifiers(&gpu),
            capture_modifiers: texture::capture_modifiers(&gpu),
            effects: effects::Programs::new(gpu.device.clone(), pipelines.layout),
            gpu,
            pipelines,
            grain: None,
            textures: Textures::default(),
            frames,
            staging: (0..FRAMES_IN_FLIGHT).map(|_| Staging::uploads()).collect(),
            uniforms: (0..FRAMES_IN_FLIGHT).map(|_| Staging::uniforms()).collect(),
            retired_levels: Vec::new(),
            current: 0,
            recording: Recording::Idle,
            copies: Vec::new(),
            drawn: Vec::new(),
            serial: 0,
            completed: 0,
            views: HashMap::new(),
            next_view: 0,
            next_target: 0,
            new_targets: Vec::new(),
            retired: Vec::new(),
            readbacks: readback::Readbacks::default(),
        })
    }

    pub(crate) fn gpu(&self) -> &Gpu {
        &self.gpu
    }

    pub(crate) fn importable_modifiers(&self) -> &[ImportableModifier] {
        &self.importable
    }

    pub(crate) fn completed(&mut self) -> u64 {
        for frame in &self.frames {
            if frame.serial > self.completed && frame.is_done(&self.gpu) {
                self.completed = frame.serial;
            }
        }
        self.completed
    }

    pub(crate) fn finish(&mut self, serial: u64) {
        let submitted = self
            .frames
            .iter()
            .find(|frame| frame.serial == serial && serial > self.completed);
        if submitted.is_some_and(|frame| frame.wait(&self.gpu).is_ok()) {
            self.completed = serial;
        }
    }

    pub(crate) fn serial(&self) -> u64 {
        self.serial
    }

    pub(crate) fn collect(&mut self, shown: impl Fn(TextureId) -> bool) {
        let completed = self.completed();
        self.textures.collect(&self.gpu, completed, shown);
        self.collect_readbacks(completed);
        let gpu = &self.gpu;
        self.effects.collect(&self.gpu.device, completed);
        self.retired_levels.retain(|(serial, level)| {
            let done = *serial <= completed;
            if done {
                level.destroy(gpu);
            }
            !done
        });
    }

    fn retire_all(&mut self, gpu: &Gpu) {
        for (_, level) in std::mem::take(&mut self.retired_levels) {
            level.destroy(gpu);
        }
    }

    pub(crate) fn take_new_targets(&mut self) -> Vec<NewTarget> {
        std::mem::take(&mut self.new_targets)
    }

    pub(crate) fn take_retired(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.retired)
    }

    pub(crate) fn create_shm_texture(
        &mut self,
        size: (u32, u32),
        format: ClientFormat,
    ) -> Result<TextureId, Error> {
        self.textures.create_shm(&self.gpu, size, format)
    }

    pub(crate) fn create_picture(
        &mut self,
        size: (u32, u32),
        pixels: &[u8],
    ) -> Result<TextureId, Error> {
        let format = ClientFormat::from_fourcc(u32::from_le_bytes(*b"AR24"))
            .expect("ARGB8888 is a client format");
        let texture = self.create_shm_texture(size, format)?;
        self.begin()?;
        let uploaded = self.upload(
            texture,
            &ShmUpload {
                pixels: &pixels,
                stride: size.0 * 4,
                damage: &[Rect::new(0, 0, size.0 as i32, size.1 as i32)],
            },
        );
        if let Err(error) = uploaded {
            self.textures.remove(texture);
            return Err(error);
        }
        Ok(texture)
    }

    pub(crate) fn import_dmabuf(&mut self, params: &DmabufParams) -> Result<TextureId, Error> {
        self.textures.import_dmabuf(&self.gpu, params)
    }

    pub(crate) fn begin(&mut self) -> Result<(), Error> {
        if self.recording != Recording::Idle {
            self.recording = Recording::Drawing;
            return Ok(());
        }
        self.frames[self.current].begin(&self.gpu)?;
        self.staging[self.current].reset(&self.gpu);
        self.uniforms[self.current].reset(&self.gpu);
        self.serial += 1;
        self.recording = Recording::Drawing;
        Ok(())
    }

    pub(crate) fn drawing(&self) -> bool {
        self.recording == Recording::Drawing
    }

    pub(crate) fn staged(&self) -> bool {
        self.recording == Recording::Uploads
    }

    pub(crate) fn has_room(&self) -> bool {
        let next = &self.frames[self.current];
        self.recording != Recording::Idle
            || next.serial <= self.completed
            || next.is_done(&self.gpu)
    }

    pub(crate) fn stage_for_next_frame(&mut self) {
        self.flush_copies();
        self.recording = Recording::Uploads;
    }

    pub(crate) fn upload(
        &mut self,
        texture: TextureId,
        upload: &ShmUpload<'_>,
    ) -> Result<bool, Error> {
        let Some(copy) =
            self.textures
                .stage(&self.gpu, &mut self.staging[self.current], texture, upload)?
        else {
            return Ok(false);
        };
        if !copy.regions.is_empty() {
            self.textures.changed(texture);
            self.textures.get_mut(texture).last_used = self.serial;
            self.copies.push(copy);
        }
        Ok(true)
    }

    fn flush_copies(&mut self) {
        let copies = std::mem::take(&mut self.copies);
        if !copies.is_empty() {
            Draw::new(self, (1, 1), None).record_copies(&copies);
        }
    }
}

fn new_frames(gpu: &Gpu) -> Result<Vec<Frame>, Error> {
    (0..FRAMES_IN_FLIGHT).map(|_| Frame::new(gpu)).collect()
}
