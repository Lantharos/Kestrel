use wayland_server::protocol::wl_output::Transform;

use super::release::Releases;
use crate::gpu::Gpu;
use crate::output::oriented;
use crate::render::blur::{BlurImages, Level};
use crate::render::output::{DamageHistory, OutputFormat, Target};
use crate::render::texture::TextureId;

pub(crate) struct View {
    pub(super) releases: Option<Releases>,
    pub(crate) format: OutputFormat,
    pub(crate) targets: Vec<Target>,
    pub(crate) history: DamageHistory,
    pub(crate) size: (u32, u32),
    pub(crate) resized: bool,
    pub(crate) blur: Option<BlurImages>,
    pub(crate) flat: bool,
    pub(crate) transform: Transform,
    pub(crate) capture: Option<(Level, u64)>,
    pub(crate) composition: Option<Level>,
    pub(crate) canvas: Option<Level>,
    pub(crate) canvas_stale: bool,
    pub(crate) tone: Option<TextureId>,
    pub(crate) recolor: bool,
    pub(crate) last_recolor: u64,
}

impl View {
    pub(crate) fn new(format: OutputFormat, size: (u32, u32)) -> Self {
        Self {
            releases: None,
            format,
            targets: Vec::new(),
            history: DamageHistory::default(),
            size,
            resized: true,
            blur: None,
            flat: false,
            transform: Transform::Normal,
            capture: None,
            composition: None,
            canvas: None,
            canvas_stale: false,
            tone: None,
            recolor: false,
            last_recolor: 0,
        }
    }

    pub(crate) fn logical(&self) -> (u32, u32) {
        oriented(self.transform, self.size)
    }

    pub(crate) fn clear(&mut self, gpu: &Gpu, retired: &mut Vec<u32>) {
        self.releases = None;
        for mut target in self.targets.drain(..) {
            retired.push(target.id);
            target.destroy(gpu);
        }
        if let Some(blur) = self.blur.take() {
            blur.destroy(gpu);
        }
        if let Some((canvas, _)) = self.capture.take() {
            canvas.destroy(gpu);
        }
        if let Some(composition) = self.composition.take() {
            composition.destroy(gpu);
        }
        if let Some(canvas) = self.canvas.take() {
            canvas.destroy(gpu);
        }
        self.history = DamageHistory::default();
        self.last_recolor = 0;
        self.resized = true;
    }
}
