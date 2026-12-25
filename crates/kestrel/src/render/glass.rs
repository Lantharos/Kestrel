use crate::Error;
use crate::rect::Rect;
use crate::render::draw::cut;
use crate::render::{Damage, DrawItem, GlassDraw, Material, Renderer};

impl Renderer {
    pub(super) fn prepare_grain(&mut self) -> Result<(), Error> {
        let noise: &[u8; 64 * 64] = include_bytes!("../shaders/blue-noise.r8");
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
    rect: Rect,
    seen: Rect,
    covered: bool,
}

impl Pane {
    fn redrawn(&self) -> Rect {
        if self.covered { self.seen } else { self.rect }
    }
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

pub(super) fn panes(items: &[DrawItem], full: Rect) -> Vec<Pane> {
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
        for rect in rects {
            let visible = rect.intersect(full);
            if visible.is_empty() {
                continue;
            }
            let seen = rect.grow(reach).intersect(full);
            panes.push(Pane {
                rect: visible,
                seen,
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

pub(super) fn spread_damage(panes: &[Pane], damage: &mut Vec<Rect>) {
    for pane in panes {
        if damage
            .iter()
            .any(|rect| !rect.intersect(pane.seen).is_empty())
        {
            damage.push(pane.rect);
        }
    }
}

pub(super) fn spread_regions(panes: &[Pane], mut damage: Damage) -> Damage {
    if panes.is_empty() {
        return damage;
    }
    loop {
        let mut changed = false;
        let regions = damage
            .regions()
            .iter()
            .map(|&rect| {
                let grown = panes
                    .iter()
                    .filter(|pane| !pane.seen.intersect(rect).is_empty())
                    .fold(rect, |area, pane| area.union(pane.redrawn()));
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
