use super::Draw;
use crate::rect::Rect;
use crate::render::DrawItem;

const MOST_PARTS: usize = 64;

pub(in crate::render) fn cut(open: &mut Vec<Rect>, solid: Rect) {
    if open.len() < MOST_PARTS && open.iter().any(|part| !part.intersect(solid).is_empty()) {
        *open = open.iter().flat_map(|part| part.subtract(solid)).collect();
    }
}

impl Draw<'_> {
    pub(super) fn visible<'i>(
        &self,
        items: &'i [DrawItem],
        region: Rect,
    ) -> Vec<(usize, &'i DrawItem)> {
        let mut open = vec![region];
        let mut visible = Vec::new();
        for (index, item) in items.iter().enumerate().rev() {
            if open.is_empty() {
                break;
            }
            let bounds = item.bounds();
            if self.left_out(item)
                || open.iter().all(|part| part.intersect(bounds).is_empty())
                || !self.filled(item)
            {
                continue;
            }
            visible.push((index, item));
            for &solid in &item.solid {
                cut(&mut open, solid);
            }
            if item
                .effect
                .as_ref()
                .is_some_and(|effect| effect.backdrop.is_some())
            {
                open = vec![region];
            } else if let Some(glass) = &item.glass {
                open.extend(
                    glass
                        .reads()
                        .map(|rect| rect.intersect(region))
                        .filter(|rect| !rect.is_empty()),
                );
            }
        }
        visible.reverse();
        visible
    }

    fn left_out(&self, item: &DrawItem) -> bool {
        self.capturing && !item.bar && item.effect.as_ref().is_some_and(|effect| !effect.captured)
    }

    pub(super) fn filled(&self, item: &DrawItem) -> bool {
        item.textures().all(|id| self.renderer.textures.filled(id))
    }
}
