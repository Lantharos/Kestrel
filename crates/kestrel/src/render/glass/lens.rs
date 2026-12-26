use ash::vk;

use crate::Error;
use crate::rect::{Area, Rect};
use crate::render::{DrawItem, Material, Renderer};

pub(crate) const MOST_LENSES: usize = 16;

pub(crate) const LENS_BYTES: u64 = (MOST_LENSES * size_of::<LensEntry>()) as u64;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GlassLens {
    pub(crate) area: Area,
    pub(crate) radius: f32,
    pub(crate) round: bool,
    pub(crate) clip: Rect,
    pub(crate) strength: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Lenses {
    pub(crate) buffer: vk::Buffer,
    pub(crate) offset: u64,
    pub(crate) count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct LensEntry {
    middle: [f32; 2],
    half: [f32; 2],
    clip: [f32; 4],
    radius: f32,
    round: f32,
    strength: f32,
    padding: f32,
}

impl LensEntry {
    fn of(lens: &GlassLens) -> Self {
        let Area {
            x,
            y,
            width,
            height,
        } = lens.area;
        let clip = lens.clip;
        Self {
            middle: [x + width * 0.5, y + height * 0.5],
            half: [width * 0.5, height * 0.5],
            clip: [
                (clip.x0 as f32).max(x - 0.5),
                (clip.y0 as f32).max(y - 0.5),
                (clip.x1 as f32).min(x + width + 0.5),
                (clip.y1 as f32).min(y + height + 0.5),
            ],
            radius: lens.radius,
            round: lens.round.into(),
            strength: lens.strength,
            padding: 0.0,
        }
    }
}

impl Renderer {
    pub(crate) fn stage_lenses(&mut self, items: &mut [DrawItem]) -> Result<(), Error> {
        self.stage_effects(items)?;
        let mut empty = None;
        for glass in items.iter_mut().filter_map(|item| item.glass.as_mut()) {
            if glass.material != Material::Rina {
                continue;
            }
            if glass.lenses.is_empty() {
                if empty.is_none() {
                    empty = Some(self.stage(&[])?);
                }
                glass.staged = empty;
            } else {
                glass.staged = Some(self.stage(&glass.lenses)?);
            }
        }
        Ok(())
    }

    fn stage(&mut self, lenses: &[GlassLens]) -> Result<Lenses, Error> {
        let slice = self.uniforms[self.current].allocate(&self.gpu, LENS_BYTES)?;
        let count = lenses.len().min(MOST_LENSES);
        let (slots, _) = slice.bytes.as_chunks_mut::<{ size_of::<LensEntry>() }>();
        for (slot, lens) in slots.iter_mut().zip(&lenses[..count]) {
            *slot = bytemuck::cast(LensEntry::of(lens));
        }
        Ok(Lenses {
            buffer: slice.buffer,
            offset: slice.offset,
            count: count as u32,
        })
    }
}
