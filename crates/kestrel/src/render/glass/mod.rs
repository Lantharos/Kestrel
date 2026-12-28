mod backdrop;
mod blur;
mod frosted;
mod lens;

pub(crate) use blur::Material;
pub(super) use blur::{BlurImages, Blurring, Level, MAX_LEVELS};
pub(crate) use frosted::{Frosting, Wallpaper};
pub(crate) use lens::{GlassLens, Lenses, MOST_LENSES};
pub(super) use lens::{LENS_BYTES, Strip};

use crate::Error;
use crate::rect::Rect;
use crate::render::draw::cut;
use crate::render::texture::Textures;
use crate::render::{Damage, DrawItem, GlassDraw, Renderer};
use backdrop::Backdrop;

impl Renderer {
    pub(super) fn prepare_grain(&mut self) -> Result<(), Error> {
        let noise: &[u8; 64 * 64] = include_bytes!("../../shaders/blue-noise.r8");
        let mut pixels = Vec::with_capacity(noise.len() * 4);
        for &v in noise {
            pixels.extend_from_slice(&[v, v, v, 255]);
        }
        self.grain = Some(self.create_picture((64, 64), &pixels)?);
        self.flush_copies();
        Ok(())
    }
}

pub(super) struct Pane {
    pub(super) item: usize,
    pub(super) rect: Rect,
    reach: i32,
    seen: Rect,
    covered: bool,
    partly: bool,
    pub(super) backdrop: Option<Backdrop>,
}

impl Pane {
    fn redrawn(&self) -> Rect {
        if self.covered { self.seen } else { self.rect }
    }

    fn touched(&self, damage: &[Rect]) -> bool {
        damage
            .iter()
            .any(|rect| !rect.intersect(self.seen).is_empty())
    }

    fn blurred(&self, retained: &[Backdrop]) -> bool {
        self.backdrop
            .as_ref()
            .is_some_and(|backdrop| retained.contains(backdrop))
    }

    fn overwritten(&self, area: Rect) -> bool {
        self.backdrop
            .as_ref()
            .is_some_and(|backdrop| backdrop.overlaps(blurred_area(area, 0)))
    }

    pub(super) fn within(panes: &[&Self], region: Rect) -> Rect {
        panes.iter().fold(Rect::default(), |all, pane| {
            all.union(pane.rect.intersect(region))
        })
    }
}

pub(super) fn stale<'p>(
    panes: &'p [Pane],
    item: usize,
    region: Rect,
    retained: &[Backdrop],
) -> Vec<&'p Pane> {
    let (mut fine, mut stale): (Vec<&Pane>, Vec<&Pane>) = panes
        .iter()
        .filter(|pane| pane.item == item && !pane.rect.intersect(region).is_empty())
        .partition(|pane| pane.blurred(retained));
    while !stale.is_empty() {
        let written = Pane::within(&stale, region).grow(stale[0].reach);
        let (lost, rest): (Vec<_>, Vec<_>) =
            fine.into_iter().partition(|pane| pane.overwritten(written));
        if lost.is_empty() {
            break;
        }
        stale.extend(lost);
        fine = rest;
    }
    stale
}

impl GlassDraw {
    pub(crate) fn slab(&self) -> Rect {
        self.pieces
            .iter()
            .fold(Rect::default(), |all, piece| all.union(piece.rect))
    }

    pub(super) fn reads(&self) -> impl Iterator<Item = Rect> {
        let reach = self.material.reach(self.frost);
        self.rects().into_iter().map(move |rect| rect.grow(reach))
    }

    fn rects(&self) -> Vec<Rect> {
        if self.wallpaper {
            return Vec::new();
        }
        match self.material {
            Material::Rina => vec![self.slab()],
            Material::Luca | Material::Maris => {
                self.pieces.iter().map(|piece| piece.rect).collect()
            }
        }
    }
}

pub(crate) fn hide_covered_glass(items: &mut [DrawItem], full: Rect) {
    for index in 0..items.len() {
        let (item, above) = items[index..].split_first_mut().expect("in bounds");
        let Some(mut open) = item.glass.as_ref().map(GlassDraw::rects) else {
            continue;
        };
        if open.is_empty() {
            continue;
        }
        for rect in &mut open {
            *rect = rect.intersect(full);
        }
        for &solid in above.iter().flat_map(|item| &item.solid) {
            cut(&mut open, solid);
        }
        if open.iter().all(|rect| rect.is_empty()) {
            item.glass = None;
        }
    }
}

pub(super) fn panes(
    textures: &Textures,
    items: &[DrawItem],
    full: Rect,
    clear: [f32; 4],
) -> Vec<Pane> {
    let mut panes = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let Some(glass) = &item.glass else {
            continue;
        };
        if glass.wallpaper {
            continue;
        }
        let reach = glass.material.reach(glass.frost);
        let rects = glass.rects();
        if rects.is_empty() {
            continue;
        }
        let above: Vec<Rect> = items[index + 1..]
            .iter()
            .map(DrawItem::bounds)
            .chain([item.destination.bounds()])
            .chain(rects.iter().copied())
            .collect();
        let frosted = glass.material != Material::Rina || glass.frost > 0.0;
        let partly = glass.material != Material::Rina
            || glass.material.veils(glass.frost)
                && glass
                    .pieces
                    .iter()
                    .filter(|piece| piece.shade.is_none())
                    .count()
                    == 1;
        for rect in rects {
            let visible = rect.intersect(full);
            if visible.is_empty() {
                continue;
            }
            let seen = rect.grow(reach).intersect(full);
            let backdrop = frosted.then(|| {
                Backdrop::behind(
                    textures,
                    &items[..index],
                    item.shadow,
                    (glass.material, glass.frost),
                    (visible, seen),
                    clear,
                )
            });
            panes.push(Pane {
                item: index,
                rect: visible,
                reach,
                seen,
                partly,
                backdrop: backdrop.flatten(),
                covered: above
                    .iter()
                    .any(|&other| sticks_out(other.intersect(seen), rect)),
            });
        }
    }
    panes
}

fn sticks_out(part: Rect, pane: Rect) -> bool {
    !part.is_empty() && part.intersect(pane) != part
}

pub(super) fn kept(panes: &[Pane], blur: Option<&BlurImages>) -> Vec<bool> {
    let retained = blur.map_or(&[][..], |blur| &blur.retained);
    panes
        .iter()
        .map(|pane| pane.partly && pane.blurred(retained))
        .collect()
}

pub(super) fn spread_damage(panes: &[Pane], kept: &[bool], damage: &mut Vec<Rect>) {
    for (pane, kept) in panes.iter().zip(kept) {
        if !kept && pane.touched(damage) {
            damage.push(pane.rect);
        }
    }
}

pub(super) fn spread_regions(panes: &[Pane], mut kept: Vec<bool>, mut damage: Damage) -> Damage {
    if panes.is_empty() {
        return damage;
    }
    loop {
        let mut changed = lose_overwritten(panes, &mut kept, damage.regions());
        let regions = damage
            .regions()
            .iter()
            .map(|&rect| {
                let grown = panes
                    .iter()
                    .zip(&kept)
                    .filter(|(pane, kept)| !**kept && pane.touched(&[rect]))
                    .fold(rect, |area, (pane, _)| area.union(pane.redrawn()));
                changed |= grown != rect;
                grown
            })
            .collect();
        if !changed {
            return damage;
        }
        damage = regions;
    }
}

fn lose_overwritten(panes: &[Pane], kept: &mut [bool], damage: &[Rect]) -> bool {
    let mut written: Vec<(usize, Rect)> = Vec::new();
    for (pane, _) in panes
        .iter()
        .zip(&*kept)
        .filter(|(pane, kept)| !**kept && pane.touched(damage))
    {
        match written.last_mut() {
            Some((item, area)) if *item == pane.item => *area = area.union(pane.seen),
            _ => written.push((pane.item, pane.seen)),
        }
    }
    let mut lost = false;
    for (pane, kept) in panes.iter().zip(kept) {
        if *kept && written.iter().any(|&(_, area)| pane.overwritten(area)) {
            *kept = false;
            lost = true;
        }
    }
    lost
}

pub(super) fn blurred_area(area: Rect, level: usize) -> Rect {
    area.scale_down(1 << (level + 1)).grow(2)
}
