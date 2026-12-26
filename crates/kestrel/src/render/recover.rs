use crate::Error;
use crate::gpu::{Gpu, Staging};
use crate::render::frame::Frame;
use crate::render::pipeline::Pipelines;
use crate::render::texture::{self, DmabufParams, LostTexture, TextureId};
use crate::render::{FRAMES_IN_FLIGHT, OUTPUT_FORMAT, Recording, Renderer, effects, new_frames};

impl Renderer {
    pub(crate) fn recover(&mut self) -> Result<Vec<LostTexture>, Error> {
        let gpu = self.gpu.recreate()?;
        let pipelines = Pipelines::new(&gpu, OUTPUT_FORMAT)?;
        let frames = new_frames(&gpu)?;
        let old = std::mem::replace(&mut self.gpu, gpu);
        old.wait_idle()?;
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
