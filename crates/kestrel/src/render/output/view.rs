use wayland_server::protocol::wl_output::Transform;

use crate::Error;
use crate::gpu::Gpu;
use crate::output::oriented;
use crate::render::blur::{BlurImages, Level};
use crate::render::output::{DamageHistory, NewTarget, OutputFormat, Target};
use crate::render::texture::TextureId;

const MAX_TARGETS: usize = 4;

pub(crate) struct View {
    pub(crate) format: OutputFormat,
    pub(crate) targets: Vec<Target>,
    pub(crate) history: DamageHistory,
    pub(crate) size: (u32, u32),
    pub(crate) resized: bool,
    pub(crate) blur: Option<BlurImages>,
    pub(crate) transform: Transform,
    pub(crate) capture: Option<(Level, u64)>,
    pub(crate) composition: Option<Level>,
    pub(crate) canvas: Option<Level>,
    pub(crate) canvas_stale: bool,
    pub(crate) tone: Option<TextureId>,
    pub(crate) recolor: bool,
}

impl View {
    pub(crate) fn new(format: OutputFormat, size: (u32, u32)) -> Self {
        Self {
            format,
            targets: Vec::new(),
            history: DamageHistory::default(),
            size,
            resized: true,
            blur: None,
            transform: Transform::Normal,
            capture: None,
            composition: None,
            canvas: None,
            canvas_stale: false,
            tone: None,
            recolor: false,
        }
    }

    pub(crate) fn logical(&self) -> (u32, u32) {
        oriented(self.transform, self.size)
    }

    pub(crate) fn free_target(
        &mut self,
        gpu: &Gpu,
        next_id: &mut u32,
        view: u32,
        created: &mut Vec<NewTarget>,
    ) -> Result<usize, Error> {
        let mut newest_free = None;
        for (index, target) in self.targets.iter().enumerate() {
            if target.is_free(gpu)?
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
            let (target, shared) = Target::new(gpu, *next_id, view, self.size, &self.format)?;
            *next_id += 1;
            self.targets.push(target);
            created.push(shared);
            return Ok(self.targets.len() - 1);
        }
        let oldest = (0..self.targets.len())
            .min_by_key(|&index| self.targets[index].point)
            .expect("the pool is full");
        self.targets[oldest].wait_until_free(gpu)?;
        Ok(oldest)
    }

    pub(crate) fn clear(&mut self, gpu: &Gpu, retired: &mut Vec<u32>) {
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
        self.resized = true;
    }
}
