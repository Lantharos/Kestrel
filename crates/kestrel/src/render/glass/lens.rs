use ash::vk;

use crate::Error;
use crate::rect::{Area, Rect};
use crate::render::{DrawItem, Material, Renderer};

pub(crate) const MOST_LENSES: usize = 64;

pub(crate) const LENS_BYTES: u64 = (MOST_LENSES * size_of::<LensEntry>()) as u64;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GlassLens {
    pub(crate) area: Area,
    pub(crate) radius: f32,
    pub(crate) round: bool,
    pub(crate) clip: Rect,
    pub(crate) strength: f32,
}

#[derive(Clone, Debug)]
pub(crate) struct Lenses {
    pub(crate) buffer: vk::Buffer,
    pub(crate) offset: u64,
    bands: Vec<Band>,
}

/// Rows of the output and the staged lenses that show in them.
#[derive(Clone, Copy, Debug)]
struct Band {
    top: i32,
    bottom: i32,
    first: u32,
    count: u32,
}

/// Part of a pane, with the staged lenses its pixels have to look at.
pub(crate) struct Strip {
    pub(crate) rect: Rect,
    pub(crate) first: u32,
    pub(crate) count: u32,
}

impl Lenses {
    pub(crate) fn strips(&self, rect: Rect) -> Vec<Strip> {
        let mut strips = Vec::with_capacity(self.bands.len() * 2 + 1);
        let mut row = rect.y0;
        let mut until = |bottom: i32, first: u32, count: u32| {
            let bottom = bottom.min(rect.y1);
            if row < bottom {
                strips.push(Strip {
                    rect: Rect {
                        y0: row,
                        y1: bottom,
                        ..rect
                    },
                    first,
                    count,
                });
                row = bottom;
            }
        };
        for band in &self.bands {
            until(band.top, 0, 0);
            until(band.bottom, band.first, band.count);
        }
        until(rect.y1, 0, 0);
        strips
    }
}

/// Puts lenses that share rows next to each other, in the order they were given.
fn banded(lenses: &[GlassLens]) -> (Vec<LensEntry>, Vec<Band>) {
    let mut rows: Vec<(i32, i32, usize)> = lenses
        .iter()
        .enumerate()
        .map(|(index, lens)| {
            let shown = lens.area.bounds().grow(1).intersect(lens.clip);
            (shown.y0, shown.y1, index)
        })
        .collect();
    rows.sort_unstable();
    let mut entries = Vec::with_capacity(rows.len());
    let mut bands = Vec::new();
    let mut rest = rows.as_mut_slice();
    while let Some(&mut (top, mut bottom, _)) = rest.first_mut() {
        let mut count = 1;
        while let Some(&(next, end, _)) = rest.get(count)
            && next < bottom
        {
            bottom = bottom.max(end);
            count += 1;
        }
        let (together, below) = rest.split_at_mut(count);
        together.sort_unstable_by_key(|&(_, _, index)| index);
        bands.push(Band {
            top,
            bottom,
            first: entries.len() as u32,
            count: count as u32,
        });
        entries.extend(
            together
                .iter()
                .map(|&(_, _, index)| LensEntry::of(&lenses[index])),
        );
        rest = below;
    }
    (entries, bands)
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
                glass.staged.clone_from(&empty);
            } else {
                glass.staged = Some(self.stage(&glass.lenses)?);
            }
        }
        Ok(())
    }

    fn stage(&mut self, lenses: &[GlassLens]) -> Result<Lenses, Error> {
        let slice = self.uniforms[self.current].allocate(&self.gpu, LENS_BYTES)?;
        let (entries, bands) = banded(&lenses[..lenses.len().min(MOST_LENSES)]);
        let staged = bytemuck::cast_slice(&entries);
        slice.bytes[..staged.len()].copy_from_slice(staged);
        Ok(Lenses {
            buffer: slice.buffer,
            offset: slice.offset,
            bands,
        })
    }
}
