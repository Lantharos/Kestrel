use crate::Error;
use crate::rect::Rect;
use crate::render::texture::{ClientFormat, ShmUpload};
use crate::render::{Damage, DrawItem, GlassDraw, Material, Renderer};

impl Renderer {
    pub(super) fn prepare_grain(&mut self) -> Result<(), Error> {
        let noise: &[u8; 64 * 64] = include_bytes!("../shaders/blue-noise.r8");
        let format = ClientFormat::from_fourcc(u32::from_le_bytes(*b"AR24")).unwrap();
        let texture = self.create_shm_texture((64, 64), format)?;
        let mut pixels = Vec::with_capacity(noise.len() * 4);
        for &v in noise {
            pixels.extend_from_slice(&[v, v, v, 255]);
        }
        self.upload(
            texture,
            &ShmUpload {
                pixels: &pixels,
                stride: 64 * 4,
                damage: &[Rect::new(0, 0, 64, 64)],
            },
        )?;
        self.flush_copies();
        self.grain = Some(texture);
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
