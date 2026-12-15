mod blur;
mod draw;
mod frame;
mod glass;
mod output;
mod pipeline;
mod readback;
pub(crate) mod texture;

use std::collections::HashMap;
use std::os::fd::OwnedFd;

use ash::vk;
use wayland_server::protocol::wl_output::Transform;

pub(crate) use blur::Material;
pub(crate) use output::NewTarget;
pub(crate) use texture::TextureId;

use crate::Error;
use crate::gpu::{Gpu, Staging};
use crate::output::map_rect;
use crate::rect::{Area, Rect};
use blur::{BlurImages, Level};
use draw::{Draw, TargetDraw, Turn};
use frame::Frame;
use output::{OutputFormat, View};
use pipeline::Pipelines;
use texture::{
    ClientFormat, DmabufParams, ImportableModifier, LostTexture, PendingCopy, ShmUpload, Textures,
};

const FRAMES_IN_FLIGHT: usize = 3;
const OUTPUT_FORMAT: vk::Format = vk::Format::B8G8R8A8_UNORM;
const CANVAS: vk::ImageUsageFlags = vk::ImageUsageFlags::from_raw(
    vk::ImageUsageFlags::COLOR_ATTACHMENT.as_raw()
        | vk::ImageUsageFlags::SAMPLED.as_raw()
        | vk::ImageUsageFlags::TRANSFER_SRC.as_raw(),
);

pub(crate) use readback::Readback;

pub(crate) struct Pass<'a> {
    pub(crate) items: &'a [DrawItem],
    pub(crate) damage: &'a [Rect],
    pub(crate) clear: [f32; 4],
    pub(crate) wallpaper_changed: bool,
    pub(crate) readbacks: &'a [Readback],
}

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
    pub(crate) fn plain(texture: TextureId, destination: Area, source: [f32; 4]) -> Self {
        Self {
            texture,
            destination,
            source,
            opacity: 1.0,
            background: false,
            glass: None,
            shape: None,
            shadow: None,
        }
    }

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

pub(crate) struct Renderer {
    gpu: Gpu,
    pipelines: Pipelines,
    pub(crate) textures: Textures,
    importable: Vec<ImportableModifier>,
    frames: Vec<Frame>,
    staging: Vec<Staging>,
    current: usize,
    begun: bool,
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
}

impl Renderer {
    pub(crate) fn new(main_device: u64) -> Result<Self, Error> {
        let gpu = Gpu::new(main_device)?;
        let pipelines = Pipelines::new(&gpu, OUTPUT_FORMAT)?;
        let frames = new_frames(&gpu)?;
        Ok(Self {
            importable: texture::importable_modifiers(&gpu),
            gpu,
            pipelines,
            textures: Textures::default(),
            frames,
            staging: (0..FRAMES_IN_FLIGHT).map(|_| Staging::default()).collect(),
            current: 0,
            begun: false,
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

    pub(crate) fn serial(&self) -> u64 {
        self.serial
    }

    pub(crate) fn collect(&mut self) {
        let completed = self.completed();
        self.textures.collect(&self.gpu, completed);
        self.collect_readbacks(completed);
    }

    pub(crate) fn create_view(
        &mut self,
        fourcc: u32,
        formats: &[(u32, u64)],
        size: (u32, u32),
    ) -> Result<u32, Error> {
        let format = OutputFormat::choose(&self.gpu, fourcc, formats)?;
        let id = self.next_view;
        self.next_view += 1;
        self.views.insert(id, View::new(format, size));
        Ok(id)
    }

    pub(crate) fn reshape_view(
        &mut self,
        id: u32,
        size: (u32, u32),
        transform: Transform,
    ) -> Result<(), Error> {
        let view = &self.views[&id];
        if view.size == size && view.transform == transform {
            return Ok(());
        }
        self.gpu.wait_idle()?;
        let view = self.views.get_mut(&id).expect("outputs keep their view");
        view.clear(&self.gpu, &mut self.retired);
        view.size = size;
        view.transform = transform;
        Ok(())
    }

    pub(crate) fn destroy_view(&mut self, id: u32) -> Result<(), Error> {
        self.gpu.wait_idle()?;
        if let Some(mut view) = self.views.remove(&id) {
            view.clear(&self.gpu, &mut self.retired);
        }
        Ok(())
    }

    pub(crate) fn release(&self, target: u32, point: u64) -> Result<(), Error> {
        let Some(target) = self
            .views
            .values()
            .flat_map(|view| &view.targets)
            .find(|candidate| candidate.id == target)
        else {
            return Ok(());
        };
        target.release(&self.gpu, point)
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
        if self.begun {
            return Ok(());
        }
        self.frames[self.current].begin(&self.gpu)?;
        self.staging[self.current].reset();
        self.serial += 1;
        self.begun = true;
        Ok(())
    }

    pub(crate) fn begun(&self) -> bool {
        self.begun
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
        self.flush_copies();
        Draw::new(self, size, None).snapshot(items, texture);
        Ok(texture)
    }

    fn flush_copies(&mut self) {
        let copies = std::mem::take(&mut self.copies);
        if !copies.is_empty() {
            Draw::new(self, (1, 1), None).record_copies(&copies);
        }
    }

    pub(crate) fn render(&mut self, id: u32, pass: &Pass) -> Result<bool, Error> {
        self.flush_copies();
        let readbacks = self.readbacks.targets(pass.readbacks, self.serial);
        let mut view = self.views.remove(&id).expect("outputs keep their view");
        let result = self.render_view(id, &mut view, pass, readbacks);
        self.views.insert(id, view);
        result
    }

    fn render_view(
        &mut self,
        id: u32,
        view: &mut View,
        pass: &Pass,
        readbacks: Vec<(vk::Buffer, u32)>,
    ) -> Result<bool, Error> {
        let Pass {
            items,
            damage,
            clear,
            wallpaper_changed,
            ..
        } = *pass;
        let logical = view.logical();
        let full = Rect::new(0, 0, logical.0 as i32, logical.1 as i32);
        if view.blur.is_none() && items.iter().any(|item| item.glass.is_some()) {
            view.blur = Some(BlurImages::new(&self.gpu, logical, view.format.vk)?);
        }
        if wallpaper_changed && let Some(blur) = &mut view.blur {
            blur.wallpaper_ready = false;
        }
        let mut damage: Vec<Rect> = if view.resized {
            vec![full]
        } else {
            damage
                .iter()
                .map(|rect| rect.intersect(full))
                .filter(|rect| !rect.is_empty())
                .collect()
        };
        if damage.is_empty() {
            return Ok(false);
        }
        glass::spread_damage(items, &mut damage, wallpaper_changed, full);
        let changed = damage
            .iter()
            .fold(Rect::default(), |all, rect| all.union(*rect));
        let frame_number = view.history.record(changed);
        let index =
            view.free_target(&self.gpu, &mut self.next_target, id, &mut self.new_targets)?;
        let missed = glass::spread_region(
            items,
            view.history.since(view.targets[index].rendered, full),
            full,
        );
        let target = &view.targets[index];
        let output = TargetDraw {
            image: target.image,
            view: target.view,
            fresh: target.rendered.is_none(),
            readbacks,
        };
        if view.transform == Transform::Normal {
            Draw::new(self, logical, view.blur.as_mut()).record(items, output, missed, clear);
        } else {
            let fresh = view.canvas.is_none();
            if fresh {
                view.canvas = Some(Level::new(&self.gpu, logical, view.format.vk, CANVAS)?);
            }
            let canvas = view.canvas.as_ref().expect("the canvas was just made");
            let region = if fresh {
                full
            } else {
                glass::spread_region(items, changed, full)
            };
            let turn = Turn {
                transform: view.transform,
                region: map_rect(view.transform, missed, (logical.0 as i32, logical.1 as i32)),
                size: view.size,
            };
            let mut draw = Draw::new(self, logical, view.blur.as_mut());
            draw.record_canvas(items, canvas, fresh, region, clear);
            draw.turn(canvas, output, turn);
            damage = damage
                .iter()
                .map(|rect| map_rect(view.transform, *rect, (logical.0 as i32, logical.1 as i32)))
                .collect();
        }
        view.targets[index].rendered = Some(frame_number);
        view.resized = false;
        self.drawn.push(Drawn {
            view: id,
            index,
            damage,
        });
        Ok(true)
    }

    pub(crate) fn submit(&mut self) -> Result<(OwnedFd, Vec<Presentation>), Error> {
        self.flush_copies();
        let rendered = self.frames[self.current].submit(&self.gpu, self.serial)?;
        self.current = (self.current + 1) % FRAMES_IN_FLIGHT;
        self.begun = false;
        let mut presentations = Vec::with_capacity(self.drawn.len());
        for drawn in std::mem::take(&mut self.drawn) {
            let Some(view) = self.views.get_mut(&drawn.view) else {
                continue;
            };
            let target = &mut view.targets[drawn.index];
            let acquire = target.point + 1;
            let release = target.point + 2;
            target.point = release;
            self.gpu
                .render_node
                .signal_after(target.timeline, acquire, rendered.try_clone()?)?;
            presentations.push(Presentation {
                view: drawn.view,
                target: target.id,
                acquire,
                release,
                damage: drawn.damage,
                fence: rendered.try_clone()?,
            });
        }
        Ok((rendered, presentations))
    }

    pub(crate) fn recover(&mut self) -> Result<Vec<LostTexture>, Error> {
        let gpu = self.gpu.recreate()?;
        let pipelines = Pipelines::new(&gpu, OUTPUT_FORMAT)?;
        let frames = new_frames(&gpu)?;
        let old = std::mem::replace(&mut self.gpu, gpu);
        destroy_frames(&mut self.frames, &mut self.staging, &old);
        self.readbacks.destroy(&old);
        for view in self.views.values_mut() {
            view.clear(&old, &mut self.retired);
        }
        let lost = self.textures.lose(&old);
        std::mem::replace(&mut self.pipelines, pipelines).destroy(&old);
        old.destroy();
        self.frames = frames;
        self.staging = (0..FRAMES_IN_FLIGHT).map(|_| Staging::default()).collect();
        self.importable = texture::importable_modifiers(&self.gpu);
        self.current = 0;
        self.begun = false;
        self.copies.clear();
        self.drawn.clear();
        self.new_targets.clear();
        self.completed = self.serial;
        Ok(lost)
    }

    pub(crate) fn restore_shm(&mut self, lost: &LostTexture) -> Result<(), Error> {
        self.textures.restore_shm(&self.gpu, lost)
    }

    pub(crate) fn restore_dmabuf(
        &mut self,
        id: TextureId,
        params: &DmabufParams,
    ) -> Result<(), Error> {
        self.textures.restore_dmabuf(&self.gpu, id, params)
    }
}

fn destroy_frames(frames: &mut [Frame], staging: &mut [Staging], gpu: &Gpu) {
    for frame in frames {
        frame.destroy(gpu);
    }
    for staging in staging {
        staging.destroy(gpu);
    }
}

fn new_frames(gpu: &Gpu) -> Result<Vec<Frame>, Error> {
    (0..FRAMES_IN_FLIGHT).map(|_| Frame::new(gpu)).collect()
}

impl Drop for Renderer {
    fn drop(&mut self) {
        let _ = self.gpu.wait_idle();
        destroy_frames(&mut self.frames, &mut self.staging, &self.gpu);
        self.readbacks.destroy(&self.gpu);
        for view in self.views.values_mut() {
            view.clear(&self.gpu, &mut self.retired);
        }
        self.textures.destroy(&self.gpu);
        self.pipelines.destroy(&self.gpu);
        self.gpu.destroy();
    }
}
