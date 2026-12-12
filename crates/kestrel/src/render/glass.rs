use crate::rect::Rect;
use crate::render::DrawItem;
use crate::render::blur::{LUCA_REACH, Material};

fn areas(items: &[DrawItem], full: Rect) -> impl Iterator<Item = (Material, Rect)> + '_ {
    items
        .iter()
        .filter_map(|item| item.glass.as_ref())
        .flat_map(move |glass| {
            glass.pieces.iter().map(move |piece| match glass.material {
                Material::Luca => (Material::Luca, piece.rect.grow(LUCA_REACH).intersect(full)),
                Material::Maris => (Material::Maris, piece.rect),
            })
        })
}

pub(super) fn spread_damage(
    items: &[DrawItem],
    damage: &mut Vec<Rect>,
    wallpaper_changed: bool,
    full: Rect,
) {
    for (material, area) in areas(items, full) {
        let touched = match material {
            Material::Luca => damage.iter().any(|rect| !rect.intersect(area).is_empty()),
            Material::Maris => wallpaper_changed,
        };
        if touched {
            damage.push(area);
        }
    }
}

pub(super) fn spread_region(items: &[DrawItem], region: Rect, full: Rect) -> Rect {
    areas(items, full)
        .filter(|(material, area)| {
            *material == Material::Luca && !area.intersect(region).is_empty()
        })
        .fold(region, |region, (_, area)| region.union(area))
}
