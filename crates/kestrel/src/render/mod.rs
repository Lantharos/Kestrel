mod blur;
mod draw;
mod frame;
mod glass;
mod output;
mod pipeline;
pub(crate) mod texture;

use std::os::fd::OwnedFd;

pub(crate) use blur::Material;
pub(crate) use output::NewTarget;
pub(crate) use texture::TextureId;

use crate::Error;
use crate::gpu::{Gpu, Staging};
use crate::rect::{Area, Rect};
use blur::BlurImages;
use draw::Draw;
use frame::Frame;
use output::{DamageHistory, OutputFormat, Target};
use pipeline::Pipelines;
use texture::{ClientFormat, DmabufParams, ImportableModifier, PendingCopy, ShmUpload, Textures};

const FRAMES_IN_FLIGHT: usize = 2;
const MAX_TARGETS: usize = 4;

pub(crate) struct DrawItem {
    pub(crate) texture: TextureId,
    pub(crate) destination: Area,
    pub(crate) source: [f32; 4],
    pub(crate) opacity: f32,
    pub(crate) background: bool,
    pub(crate) glass: Option<GlassDraw>,
    pub(crate) shape: Option<Shape>,
    pub(crate) shadow: Option<ShadowDraw>,
}

impl DrawItem {
    pub(crate) fn bounds(&self) -> Rect {
        let content = self.destination.bounds();
        match &self.shadow {
            Some(shadow) => content.union(shadow.bounds()),
            None => content,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Shape {
    pub(crate) area: Area,
    pub(crate) radius: f32,
    pub(crate) outline: f32,
    pub(crate) round: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct ShadowDraw {
    pub(crate) frame: Area,
    pub(crate) radius: f32,
    pub(crate) blur: f32,
    pub(crate) offset: f32,
    pub(crate) alpha: f32,
}

impl ShadowDraw {
    pub(crate) fn caster(self) -> Area {
        self.frame.translate(0.0, self.offset)
    }

    pub(crate) fn extent(self) -> Area {
        self.caster().grow(self.blur * 1.5)
    }

    pub(crate) fn bounds(self) -> Rect {
        self.extent().bounds()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GlassPiece {
    pub(crate) rect: Rect,
    pub(crate) radius: f32,
    pub(crate) round: bool,
}

pub(crate) struct GlassDraw {
    pub(crate) material: Material,
    pub(crate) pieces: Vec<GlassPiece>,
    pub(crate) shade: [f32; 4],
}

pub(crate) struct Presentation {
    pub(crate) target: u32,
    pub(crate) acquire: u64,
    pub(crate) release: u64,
    pub(crate) damage: Vec<Rect>,
}

pub(crate) struct Renderer {
    gpu: Gpu,
    pipelines: Pipelines,
    pub(crate) textures: Textures,
    importable: Vec<ImportableModifier>,
    frames: Vec<Frame>,
    staging: Vec<Staging>,
    current: usize,
    copies: Vec<PendingCopy>,
    serial: u64,
    completed: u64,
    format: OutputFormat,
    targets: Vec<Target>,
    next_target: u32,
    new_targets: Vec<NewTarget>,
    retired: Vec<u32>,
    history: DamageHistory,
    size: (u32, u32),
    resized: bool,
    blur: Option<BlurImages>,
}

impl Renderer {
    pub(crate) fn new(
        main_device: u64,
        formats: &[(u32, u64)],
        size: (u32, u32),
    ) -> Result<Self, Error> {
        let gpu = Gpu::new(main_device)?;
        let format = OutputFormat::choose(&gpu, formats)?;
        let pipelines = Pipelines::new(&gpu, format.vk)?;
        let frames = (0..FRAMES_IN_FLIGHT)
            .map(|_| Frame::new(&gpu))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            importable: texture::importable_modifiers(&gpu),
            gpu,
            pipelines,
            textures: Textures::default(),
            frames,
            staging: (0..FRAMES_IN_FLIGHT).map(|_| Staging::default()).collect(),
            current: 0,
            copies: Vec::new(),
            serial: 0,
            completed: 0,
            format,
            targets: Vec::new(),
            next_target: 0,
            new_targets: Vec::new(),
            retired: Vec::new(),
            history: DamageHistory::default(),
            size,
            resized: true,
            blur: None,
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

    pub(crate) fn serial(&self) -> u64 {
        self.serial
    }

    pub(crate) fn collect(&mut self) {
        let completed = self.completed();
        self.textures.collect(&self.gpu, completed);
    }

    pub(crate) fn resize(&mut self, size: (u32, u32)) -> Result<(), Error> {
        if self.size == size {
            return Ok(());
        }
        unsafe { self.gpu.device.device_wait_idle()? };
        for mut target in self.targets.drain(..) {
            self.retired.push(target.id);
            target.destroy(&self.gpu);
        }
        if let Some(blur) = self.blur.take() {
            blur.destroy(&self.gpu);
        }
        self.size = size;
        self.resized = true;
        Ok(())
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

    pub(crate) fn import_dmabuf(&mut self, params: &DmabufParams) -> Result<TextureId, Error> {
        self.textures.import_dmabuf(&self.gpu, params)
    }

    pub(crate) fn begin(&mut self) -> Result<(), Error> {
        self.frames[self.current].begin(&self.gpu)?;
        self.staging[self.current].reset();
        Ok(())
    }

    pub(crate) fn upload(
        &mut self,
        texture: TextureId,
        upload: &ShmUpload<'_>,
    ) -> Result<(), Error> {
        let copy =
            self.textures
                .stage(&self.gpu, &mut self.staging[self.current], texture, upload)?;
        if !copy.regions.is_empty() {
            self.copies.push(copy);
        }
        Ok(())
    }

    pub(crate) fn snapshot(
        &mut self,
        items: &[DrawItem],
        size: (u32, u32),
    ) -> Result<TextureId, Error> {
        let texture = self.textures.create_snapshot(&self.gpu, size)?;
        Draw::new(self).snapshot(items, texture);
        Ok(texture)
    }

    pub(crate) fn render(
        &mut self,
        items: &[DrawItem],
        damage: &[Rect],
        clear: [f32; 4],
        wallpaper_changed: bool,
    ) -> Result<(Option<Presentation>, OwnedFd), Error> {
        let full = Rect::new(0, 0, self.size.0 as i32, self.size.1 as i32);
        self.prepare_blur(items, wallpaper_changed)?;
        let mut damage: Vec<Rect> = if self.resized {
            vec![full]
        } else {
            damage
                .iter()
                .map(|rect| rect.intersect(full))
                .filter(|rect| !rect.is_empty())
                .collect()
        };
        if !damage.is_empty() {
            glass::spread_damage(items, &mut damage, wallpaper_changed, full);
        }
        self.serial += 1;
        let copies = std::mem::take(&mut self.copies);
        let presentation = if damage.is_empty() {
            Draw::new(self).record_copies(&copies);
            None
        } else {
            let frame_number = self.history.record(
                damage
                    .iter()
                    .fold(Rect::default(), |all, rect| all.union(*rect)),
            );
            let index = self.free_target()?;
            let region = glass::spread_region(
                items,
                self.history.since(self.targets[index].rendered, full),
                full,
            );
            Draw::new(self).record(&copies, items, index, region, clear);
            let target = &mut self.targets[index];
            target.rendered = Some(frame_number);
            Some(index)
        };
        let frame = &mut self.frames[self.current];
        let rendered = frame.submit(&self.gpu, self.serial)?;
        self.current = (self.current + 1) % FRAMES_IN_FLIGHT;
        let Some(index) = presentation else {
            return Ok((None, rendered));
        };
        let target = &mut self.targets[index];
        let acquire = target.point + 1;
        let release = target.point + 2;
        target.point = release;
        self.gpu
            .render_node
            .signal_after(target.timeline, acquire, rendered.try_clone()?)?;
        self.resized = false;
        Ok((
            Some(Presentation {
                target: target.id,
                acquire,
                release,
                damage,
            }),
            rendered,
        ))
    }

    fn prepare_blur(&mut self, items: &[DrawItem], wallpaper_changed: bool) -> Result<(), Error> {
        if self.blur.is_none() && items.iter().any(|item| item.glass.is_some()) {
            self.blur = Some(BlurImages::new(&self.gpu, self.size, self.format.vk)?);
        }
        if wallpaper_changed && let Some(blur) = &mut self.blur {
            blur.wallpaper_ready = false;
        }
        Ok(())
    }

    fn free_target(&mut self) -> Result<usize, Error> {
        let mut newest_free = None;
        for (index, target) in self.targets.iter().enumerate() {
            if target.is_free(&self.gpu)?
                && newest_free
                    .is_none_or(|best: usize| target.rendered > self.targets[best].rendered)
            {
                newest_free = Some(index);
            }
        }
        if let Some(index) = newest_free {
            return Ok(index);
        }
        if self.targets.len() < MAX_TARGETS {
            let (target, shared) =
                Target::new(&self.gpu, self.next_target, self.size, &self.format)?;
            self.next_target += 1;
            self.targets.push(target);
            self.new_targets.push(shared);
            return Ok(self.targets.len() - 1);
        }
        let oldest = (0..self.targets.len())
            .min_by_key(|&index| self.targets[index].point)
            .expect("the pool is full");
        self.targets[oldest].wait_until_free(&self.gpu)?;
        Ok(oldest)
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        let gpu = &self.gpu;
        unsafe {
            let _ = gpu.device.device_wait_idle();
            for frame in &mut self.frames {
                frame.destroy(gpu);
            }
            for staging in &mut self.staging {
                staging.destroy(gpu);
            }
            for target in &mut self.targets {
                target.destroy(gpu);
            }
            if let Some(blur) = &self.blur {
                blur.destroy(gpu);
            }
            self.textures.destroy(gpu);
            self.pipelines.destroy(gpu);
            gpu.device.destroy_device(None);
            gpu.instance.destroy_instance(None);
        }
    }
}
