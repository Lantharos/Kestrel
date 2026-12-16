use crate::rect::Rect;
use crate::render::{DrawItem, GlassDraw, Material};

impl GlassDraw {
    pub(crate) fn slab(&self) -> Rect {
        self.pieces
            .iter()
            .fold(Rect::default(), |all, piece| all.union(piece.rect))
    }

    fn areas(&self, full: Rect) -> Vec<Rect> {
        let reach = self.material.reach(self.frost);
        if self.wallpaper {
            return Vec::new();
        }
        match self.material {
            Material::Rina => vec![self.slab().grow(reach).intersect(full)],
            Material::Luca | Material::Maris => self
                .pieces
                .iter()
                .map(|piece| piece.rect.grow(reach).intersect(full))
                .collect(),
        }
    }
}

fn areas(items: &[DrawItem], full: Rect) -> impl Iterator<Item = Rect> + '_ {
    items
        .iter()
        .filter_map(|item| item.glass.as_ref())
        .flat_map(move |glass| glass.areas(full))
}

pub(super) fn spread_damage(items: &[DrawItem], damage: &mut Vec<Rect>, full: Rect) {
    for area in areas(items, full) {
        if damage.iter().any(|rect| !rect.intersect(area).is_empty()) {
            damage.push(area);
        }
    }
}

pub(super) fn spread_region(items: &[DrawItem], region: Rect, full: Rect) -> Rect {
    areas(items, full)
        .filter(|area| !area.intersect(region).is_empty())
        .fold(region, |region, area| region.union(area))
}
