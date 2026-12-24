use super::{DrawItem, Renderer, pipeline};
use crate::Error;
use ash::vk;
use naga::{
    back::spv,
    front::glsl,
    valid::{Capabilities, ValidationFlags, Validator},
};
use std::{
    collections::HashMap,
    os::unix::net::UnixDatagram,
    sync::{Arc, mpsc},
    thread,
};

fn compile(source: &str) -> Result<Vec<u32>, String> {
    let module = glsl::Frontend::default()
        .parse(&glsl::Options::from(naga::ShaderStage::Fragment), source)
        .map_err(|e| e.emit_to_string(source))?;
    let info = Validator::new(ValidationFlags::all(), Capabilities::empty())
        .validate(&module)
        .map_err(|e| format!("{e:?}"))?;
    spv::write_vec(&module, &info, &Default::default(), None).map_err(|e| e.to_string())
}

#[derive(Clone)]
pub(crate) struct Effect {
    pub(crate) clips: Vec<crate::rect::Rect>,
    pub(crate) program: u64,
    pub(crate) watch: bool,
    pub(crate) frame: Option<(usize, [f32; 4])>,
    source: Option<[f32; 4]>,
    pub(crate) progress: Option<(usize, f32)>,
    pub(crate) pictures: Vec<super::TextureId>,
    pub(crate) captured: bool,
    pub(crate) bar_mask: Option<(usize, super::GlassPiece)>,
    pub(crate) passes: Vec<(u32, Effect)>,
    pub(crate) backdrop: Option<i32>,
    pub(super) pipeline: vk::Pipeline,
    pub(super) buffer: vk::DescriptorBufferInfo,
    pub(crate) data: Arc<[f32]>,
}

type Job = (u64, String, UnixDatagram);
type ResultMessage = (u64, Result<vk::Pipeline, String>);
pub(super) struct Programs {
    jobs: Option<mpsc::Sender<Job>>,
    worker: Option<thread::JoinHandle<()>>,
    results: mpsc::Receiver<ResultMessage>,
    loaded: HashMap<u64, Option<vk::Pipeline>>,
    retired: Vec<(u64, vk::Pipeline)>,
}
impl Programs {
    pub(super) fn new(device: ash::Device, layout: vk::PipelineLayout) -> Self {
        let (jobs, rx) = mpsc::channel::<Job>();
        let (tx, results) = mpsc::channel();
        let worker = thread::spawn(move || {
            for (id, source, peer) in rx {
                let result = compile(&source).and_then(|code| {
                    pipeline::effect(&device, layout, &code).map_err(|e| e.to_string())
                });
                let _ = tx.send((id, result));
                let _ = peer.send(br#"{"compiled":true}"#);
            }
        });
        Self {
            jobs: Some(jobs),
            worker: Some(worker),
            results,
            loaded: HashMap::new(),
            retired: Vec::new(),
        }
    }
    pub(super) fn collect(&mut self, device: &ash::Device, completed: u64) {
        self.retired.retain(|&(serial, pipeline)| {
            if serial > completed {
                return true;
            }
            unsafe {
                device.destroy_pipeline(pipeline, None);
            }
            false
        });
    }
    pub(super) fn destroy(&mut self, device: &ash::Device) {
        self.jobs.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        self.collect(device, u64::MAX);
        for p in self
            .loaded
            .values()
            .flatten()
            .copied()
            .chain(self.results.try_iter().filter_map(|(_, r)| r.ok()))
        {
            unsafe {
                device.destroy_pipeline(p, None);
            }
        }
    }
}
impl Renderer {
    pub(crate) fn compile_effect(&mut self, id: u64, source: String, peer: UnixDatagram) {
        self.effects.loaded.insert(id, None);
        if let Some(sender) = &self.effects.jobs {
            let _ = sender.send((id, source, peer));
        }
    }
    pub(crate) fn effect_results(&mut self) -> Vec<(u64, Option<String>)> {
        let mut messages = Vec::new();
        for (id, result) in self.effects.results.try_iter() {
            if let Some(slot) = self.effects.loaded.get_mut(&id) {
                messages.push((id, result.as_ref().err().cloned()));
                *slot = result.ok();
            } else if let Ok(pipeline) = result {
                unsafe {
                    self.gpu.device.destroy_pipeline(pipeline, None);
                }
            }
        }
        messages
    }
    pub(crate) fn remove_effect(&mut self, id: u64) {
        if let Some(Some(pipeline)) = self.effects.loaded.remove(&id) {
            self.effects.retired.push((self.serial, pipeline));
        }
    }
    pub(crate) fn effect(&self, id: u64, data: &Arc<[f32]>) -> Option<Effect> {
        let pipeline = (*self.effects.loaded.get(&id)?)?;
        Some(Effect {
            passes: Vec::new(),
            clips: Vec::new(),
            program: id,
            watch: true,
            progress: None,
            frame: None,
            source: None,
            pictures: Vec::new(),
            captured: true,
            bar_mask: None,
            backdrop: None,
            pipeline,
            data: data.clone(),
            buffer: Default::default(),
        })
    }
    pub(super) fn stage_effects(&mut self, items: &mut [DrawItem]) -> Result<(), Error> {
        for item in items {
            let Some(effect) = &mut item.effect else {
                continue;
            };
            if item.bar {
                effect.source = Some(item.source);
            }
            for (_, pass) in &mut effect.passes {
                pass.source = effect.source;
                self.stage_effect(pass)?;
            }
            self.stage_effect(effect)?;
        }
        Ok(())
    }
    fn stage_effect(&mut self, effect: &mut Effect) -> Result<(), Error> {
        let bytes = bytemuck::cast_slice::<f32, u8>(&effect.data);
        let size = bytes.len() as u64;
        let slice = self.uniforms[self.current].allocate(&self.gpu, size)?;
        slice.bytes[..bytes.len()].copy_from_slice(bytes);
        if let Some((index, piece)) = effect.bar_mask {
            let area = crate::rect::Area::of(piece.rect).array();
            let mask = &mut slice.bytes[index * 4..];
            mask[..16].copy_from_slice(bytemuck::bytes_of(&area));
            mask[16..20].copy_from_slice(&piece.radius.to_ne_bytes());
        }
        if let Some((index, frame)) = effect.frame {
            slice.bytes[index * 4..][..16].copy_from_slice(bytemuck::bytes_of(&frame));
            if let Some(source) = effect.source
                && let Some(region) = slice.bytes.get_mut(index * 4 + 16..index * 4 + 32)
            {
                region.copy_from_slice(bytemuck::bytes_of(&source));
            }
        }
        if let Some((index, value)) = effect.progress {
            slice.bytes[index * 4..][..4].copy_from_slice(&value.to_ne_bytes());
        }
        effect.buffer = vk::DescriptorBufferInfo::default()
            .buffer(slice.buffer)
            .offset(slice.offset)
            .range(size);
        Ok(())
    }
}
