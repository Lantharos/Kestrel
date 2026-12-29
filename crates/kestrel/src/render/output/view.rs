use wayland_server::protocol::wl_output::Transform;

use super::release::Releases;
use crate::Error;
use crate::gpu::Gpu;
use crate::output::oriented;
use crate::render::Renderer;
use crate::render::glass::{BlurImages, Level};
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

    fn take_canvases(&mut self) -> Vec<Level> {
        self.canvas
            .take()
            .into_iter()
            .chain(self.capture.take().map(|(canvas, _)| canvas))
            .chain(
                self.blur
                    .take()
                    .into_iter()
                    .flat_map(BlurImages::into_levels),
            )
            .collect()
    }

    pub(crate) fn clear(&mut self, gpu: &Gpu, retired: &mut Vec<u32>) {
        self.releases = None;
        for mut target in self.targets.drain(..) {
            retired.push(target.id);
            target.destroy(gpu);
        }
        for level in self.take_canvases().iter().chain(&self.composition.take()) {
            level.destroy(gpu);
        }
        self.forget_frames();
    }

    fn forget_frames(&mut self) {
        for target in &mut self.targets {
            target.rendered = None;
        }
        self.history = DamageHistory::default();
        self.last_recolor = 0;
        self.resized = true;
    }
}

impl Renderer {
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
        let resized = view.size != size;
        if resized {
            self.gpu.wait_idle()?;
        }
        let view = self.views.get_mut(&id).expect("outputs keep their view");
        if resized {
            view.clear(&self.gpu, &mut self.retired);
        } else {
            let canvases = view.take_canvases();
            self.retired_levels
                .extend(canvases.into_iter().map(|canvas| (self.serial, canvas)));
            view.forget_frames();
        }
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
}
