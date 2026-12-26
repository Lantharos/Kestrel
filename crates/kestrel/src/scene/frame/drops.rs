use kestrel_protocols::glass::server::kestrel_glass_v1::DropSide;

use crate::rect::Rect;
use crate::render::{GlassDrop, GlassPiece};
use crate::scene::Element;
use crate::surface::DropSpec;

impl DropSpec {
    pub(super) fn placed(self, element: &Element, pane: Rect) -> Option<Rect> {
        let (x, y) = element.origin();
        let start = self.center - self.width / 2;
        let rect = match self.side {
            DropSide::Top => Rect::new(
                x.checked_add(start)?,
                pane.y0.checked_sub(self.depth)?,
                self.width,
                self.depth,
            ),
            DropSide::Right => Rect::new(pane.x1, y.checked_add(start)?, self.depth, self.width),
            DropSide::Bottom => Rect::new(x.checked_add(start)?, pane.y1, self.width, self.depth),
            DropSide::Left => Rect::new(
                pane.x0.checked_sub(self.depth)?,
                y.checked_add(start)?,
                self.depth,
                self.width,
            ),
            _ => return None,
        }
        .intersect(element.rect);
        (!rect.is_empty()).then_some(rect)
    }
}

impl GlassDrop {
    pub(crate) fn join(mut self, pieces: &mut Vec<GlassPiece>) -> Option<Self> {
        let [pane] = pieces.as_slice() else {
            return None;
        };
        let pane = pane.rect;
        let rect = &mut self.rect;
        let side = self.side;
        match side {
            DropSide::Top | DropSide::Bottom => {
                rect.x0 = rect.x0.max(pane.x0);
                rect.x1 = rect.x1.min(pane.x1);
                if side == DropSide::Top {
                    rect.y1 = pane.y0;
                } else {
                    rect.y0 = pane.y1;
                }
            }
            DropSide::Left | DropSide::Right => {
                rect.y0 = rect.y0.max(pane.y0);
                rect.y1 = rect.y1.min(pane.y1);
                if side == DropSide::Left {
                    rect.x1 = pane.x0;
                } else {
                    rect.x0 = pane.x1;
                }
            }
            _ => return None,
        }
        if rect.is_empty() {
            return None;
        }
        pieces.push(GlassPiece {
            rect: *rect,
            radius: 0.0,
            round: false,
            shade: None,
        });
        Some(self)
    }
}
