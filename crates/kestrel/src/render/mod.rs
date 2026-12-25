mod backdrop;
mod blur;
mod draw;
mod effects;
mod frame;
pub(crate) use effects::Effect;
mod frosted;
mod glass;
mod lens;
mod output;
mod pipeline;
mod present;
mod readback;
pub(crate) mod texture;

use std::collections::HashMap;
use std::os::fd::OwnedFd;

use ash::vk;
use wayland_server::protocol::wl_output::Transform;

pub(crate) use blur::Material;
pub(crate) use frosted::{Frosting, Wallpaper};
pub(crate) use glass::hide_covered_glass;
pub(crate) use lens::{GlassLens, Lenses};
pub(crate) use output::{Damage, NewTarget, Slot};
pub(crate) use present::Rendered;
pub(crate) use texture::TextureId;

use crate::Error;
use crate::gpu::{Gpu, Staging, unless_lost};
use crate::rect::{Area, Rect};
use blur::Level;
use draw::Draw;
pub(crate) use draw::{Picture, Spin};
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

pub(crate) const MOST_LENSES: usize = 16;

pub(crate) struct Pass<'a> {
    pub(crate) items: &'a [DrawItem],
    pub(crate) wallpaper: Wallpaper<'a>,
    pub(crate) damage: &'a [Rect],
    pub(crate) clear: [f32; 4],
    pub(crate) readbacks: &'a [Readback],
    pub(crate) spin: Option<Spin>,
}

pub(crate) struct DrawItem {
    pub(crate) edge: Option<TitlebarEdge>,
    pub(crate) effect: Option<Effect>,
    pub(crate) window: Option<String>,
    pub(crate) spin: [f32; 2],
    pub(crate) pixelated: bool,
    pub(crate) bar: bool,
    pub(crate) texture: TextureId,
    pub(crate) destination: Area,
    pub(crate) source: [f32; 4],
    pub(crate) opacity: f32,
    pub(crate) dim: f32,
    pub(crate) glass: Option<GlassDraw>,
    pub(crate) shape: Option<Shape>,
    pub(crate) shadow: Option<ShadowDraw>,
    pub(crate) see_through: Option<SeeThroughDraw>,
    pub(crate) solid: Vec<Rect>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct SeeThroughDraw {
    pub(crate) opacity: f32,
    pub(crate) keep_text: bool,
    pub(crate) sample: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TitlebarEdge {
    pub(crate) texture: TextureId,
    pub(crate) uv: [f32; 3],
    pub(crate) row: i32,
}

impl DrawItem {
    pub(crate) fn textures(&self) -> impl Iterator<Item = TextureId> {
        let effects = self.effect.iter().flat_map(|effect| {
            std::iter::once(effect).chain(effect.passes.iter().map(|(_, pass)| pass))
        });
        std::iter::once(self.texture)
            .chain(self.edge.map(|edge| edge.texture))
            .chain(effects.flat_map(|effect| effect.pictures.iter().copied()))
    }

    pub(crate) fn plain(texture: TextureId, destination: Area, source: [f32; 4]) -> Self {
        Self {
            texture,
            destination,
            spin: pipeline::UPRIGHT,
            pixelated: false,
            bar: false,
            edge: None,
            effect: None,
            window: None,
            source,
            opacity: 1.0,
            dim: 0.0,
            glass: None,
            shape: None,
            shadow: None,
            see_through: None,
            solid: Vec::new(),
        }
    }

    fn solid_within(&self, region: Rect) -> bool {
        let shown = self.destination.rotated_bounds(self.spin).intersect(region);
        self.effect.is_none()
            && self
                .solid
                .iter()
                .any(|solid| solid.intersect(shown) == shown)
    }

    pub(crate) fn bounds(&self) -> Rect {
        let content = self.destination.rotated_bounds(self.spin);
        if self.bar
            && let Some(reach) = self.effect.as_ref().and_then(|e| e.backdrop)
        {
            return content.grow(reach);
        }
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
    pub(crate) profile: f32,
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
    pub(crate) shade: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GlassDrop {
    pub(crate) rect: Rect,
    pub(crate) side: kestrel_protocols::glass::server::kestrel_glass_v1::DropSide,
    pub(crate) tip: Option<f32>,
    pub(crate) progress: f32,
}

pub(crate) struct GlassDraw {
    pub(crate) drop: Option<GlassDrop>,
    pub(crate) fade: Option<kestrel_protocols::glass::server::kestrel_glass_v1::DropSide>,
    pub(crate) material: Material,
    pub(crate) wallpaper: bool,
    pub(crate) wallpaper_shift: f32,
    pub(crate) pieces: Vec<GlassPiece>,
    pub(crate) lenses: Vec<GlassLens>,
    pub(crate) staged: Option<Lenses>,
    pub(crate) shade: [f32; 3],
    pub(crate) tint: [f32; 3],
    pub(crate) blend: [f32; 2],
    pub(crate) opacity: f32,
    pub(crate) scale: f32,
    pub(crate) frost: f32,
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

    pub(crate) fn new(main_device: u64) -> Result<Self, Error> {
        let gpu = Gpu::new(main_device)?;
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

    pub(crate) fn invalidate_view(&mut self, id: u32) {
        if let Some(view) = self.views.get_mut(&id) {
            view.resized = true;
        }
    }

    pub(crate) fn destroy_view(&mut self, id: u32) -> Result<(), Error> {
        self.gpu.wait_idle()?;
        if let Some(mut view) = self.views.remove(&id) {
            view.clear(&self.gpu, &mut self.retired);
            if let Some(tone) = view.tone {
                self.textures.remove(tone);
            }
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

    pub(crate) fn redraw_snapshot(
        &mut self,
        items: &[DrawItem],
        size: (u32, u32),
        texture: &mut TextureId,
    ) -> Result<(), Error> {
        if self.textures.get(*texture).size != size {
            let redrawn = self.snapshot(items, size)?;
            self.textures.remove(std::mem::replace(texture, redrawn));
        } else {
            self.flush_copies();
            Draw::new(self, size, None).snapshot(items, *texture);
        }
        Ok(())
    }

    pub(crate) fn freeze(
        &mut self,
        id: u32,
        items: &[DrawItem],
        wallpaper: &Wallpaper,
        clear: [f32; 4],
    ) -> Result<Option<TextureId>, Error> {
        let mut view = self.views.remove(&id).expect("outputs keep their view");
        let frozen = self.freeze_view(&mut view, items, wallpaper, clear);
        self.views.insert(id, view);
        frozen
    }

    fn freeze_view(
        &mut self,
        view: &mut View,
        items: &[DrawItem],
        wallpaper: &Wallpaper,
        clear: [f32; 4],
    ) -> Result<Option<TextureId>, Error> {
        if view.targets.is_empty() {
            return Ok(None);
        }
        let logical = view.logical();
        let Ok(texture) = unless_lost(self.textures.create_snapshot(&self.gpu, logical))? else {
            return Ok(None);
        };
        self.flush_copies();
        let glass = self.ready_glass(view, items, wallpaper, clear)?;
        let full = Rect::new(0, 0, logical.0 as i32, logical.1 as i32);
        let panes = glass::panes(&self.textures, items, full, clear);
        let mut draw = Draw::new(self, logical, view.blur.as_mut().filter(|_| glass));
        draw.panes = &panes;
        draw.freeze(items, texture, clear);
        Ok(Some(texture))
    }

    pub(crate) fn settle_view(&mut self, id: u32) -> Result<(), Error> {
        let view = self.views.get_mut(&id).expect("outputs keep their view");
        if view.transform != Transform::Normal || view.canvas.is_none() {
            return Ok(());
        }
        if let Some(canvas) = view.canvas.take() {
            self.retired_levels.push((self.serial, canvas));
        }
        view.resized = true;
        Ok(())
    }

    fn flush_copies(&mut self) {
        let copies = std::mem::take(&mut self.copies);
        if !copies.is_empty() {
            Draw::new(self, (1, 1), None).record_copies(&copies);
        }
    }

    pub(crate) fn recover(&mut self) -> Result<Vec<LostTexture>, Error> {
        let gpu = self.gpu.recreate()?;
        let pipelines = Pipelines::new(&gpu, OUTPUT_FORMAT)?;
        let frames = new_frames(&gpu)?;
        let old = std::mem::replace(&mut self.gpu, gpu);
        destroy_frames(&mut self.frames, &mut self.staging, &old);
        destroy_staging(&mut self.uniforms, &old);
        self.effects.destroy(&old.device);
        self.retire_all(&old);
        self.readbacks.destroy(&old);
        for view in self.views.values_mut() {
            view.clear(&old, &mut self.retired);
            view.tone = None;
        }
        if let Some(grain) = self.grain.take() {
            self.textures.remove(grain);
        }
        let lost = self.textures.lose(&old);
        let new_layout = pipelines.layout;
        std::mem::replace(&mut self.pipelines, pipelines).destroy(&old);
        old.destroy();
        self.effects = effects::Programs::new(self.gpu.device.clone(), new_layout);
        self.frames = frames;
        self.staging = (0..FRAMES_IN_FLIGHT).map(|_| Staging::uploads()).collect();
        self.uniforms = (0..FRAMES_IN_FLIGHT).map(|_| Staging::uniforms()).collect();
        self.importable = texture::importable_modifiers(&self.gpu);
        self.capture_modifiers = texture::capture_modifiers(&self.gpu);
        self.current = 0;
        self.recording = Recording::Idle;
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
    destroy_staging(staging, gpu);
}

fn destroy_staging(staging: &mut [Staging], gpu: &Gpu) {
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
        destroy_staging(&mut self.uniforms, &self.gpu);
        let retired = std::mem::take(&mut self.retired_levels);
        for (_, level) in retired {
            level.destroy(&self.gpu);
        }
        self.readbacks.destroy(&self.gpu);
        for view in self.views.values_mut() {
            view.clear(&self.gpu, &mut self.retired);
        }
        self.textures.destroy(&self.gpu);
        self.effects.destroy(&self.gpu.device);
        self.pipelines.destroy(&self.gpu);
        self.gpu.destroy();
    }
}
