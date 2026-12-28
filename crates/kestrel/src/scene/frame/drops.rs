use kestrel_protocols::glass::server::kestrel_glass_v1::DropSide;

use crate::rect::Rect;
use crate::render::{DropFoot, GlassDrop, GlassPiece};
use crate::scene::Element;
use crate::surface::DropSpec;

/// How much of a drop is drawn over the edge it hangs on, so that edge doesn't
/// show through it.
const OVERLAP: i32 = 2;
/// An edge that runs further than a drop can reach.
const ENDLESS: f32 = 1000.0;

impl DropSpec {
    /// Where the edge the drop hangs on lies, for a drop out of `pane`.
    fn end(self, pane: Rect) -> i32 {
        match self.side {
            DropSide::Top => pane.y0 - self.depth,
            DropSide::Right => pane.x1 + self.depth,
            DropSide::Bottom => pane.y1 + self.depth,
            _ => pane.x0 - self.depth,
        }
    }

    pub(in crate::scene) fn foot(
        self,
        origin: (i32, i32),
        pane: Rect,
        beneath: &[Element],
    ) -> Option<GlassPiece> {
        let end = self.end(pane);
        beneath
            .iter()
            .rev()
            .filter_map(|element| element.glass.as_ref())
            .flat_map(|glass| &glass.pieces)
            .find(|piece| {
                let rect = piece.rect;
                let (edge, within) = match self.side {
                    DropSide::Top => (rect.y1, self.along(origin, rect)),
                    DropSide::Right => (rect.x0, self.along(origin, rect)),
                    DropSide::Bottom => (rect.y0, self.along(origin, rect)),
                    _ => (rect.x1, self.along(origin, rect)),
                };
                piece.shade.is_none() && (edge - end).abs() <= 1 && within.0 > 0 && within.1 > 0
            })
            .copied()
    }

    /// How far `rect` runs to either side of the drop's middle.
    fn along(self, origin: (i32, i32), rect: Rect) -> (i32, i32) {
        match self.side {
            DropSide::Top | DropSide::Bottom => {
                let center = origin.0 + self.center;
                (center - rect.x0, rect.x1 - center)
            }
            _ => {
                let center = origin.1 + self.center;
                (center - rect.y0, rect.y1 - center)
            }
        }
    }

    pub(super) fn placed(
        self,
        element: &Element,
        pane: Rect,
        foot: Option<GlassPiece>,
    ) -> Option<(Rect, DropFoot)> {
        let (x, y) = element.origin();
        let start = self.center - self.width / 2;
        let end = self.end(pane);
        let vertical = matches!(self.side, DropSide::Top | DropSide::Bottom);
        let foot = match foot {
            Some(piece) => {
                let (before, after) = self.along((x, y), piece.rect);
                let thickness = if vertical {
                    piece.rect.height()
                } else {
                    piece.rect.width()
                };
                DropFoot {
                    before: before as f32,
                    after: after as f32,
                    thickness: thickness as f32,
                    radius: piece.radius,
                    round: piece.round,
                    past: 0.0,
                }
            }
            None => DropFoot {
                before: ENDLESS,
                after: ENDLESS,
                thickness: ENDLESS,
                radius: 0.0,
                round: false,
                past: 0.0,
            },
        };
        let past = if self.tip.is_some() {
            0
        } else if foot.before.min(foot.after) < self.width as f32 * 0.5 + foot.radius {
            OVERLAP + foot.radius.ceil() as i32
        } else {
            OVERLAP
        };
        let (cross, along) = (
            if vertical { x + start } else { y + start },
            match self.side {
                DropSide::Top => (end - past, pane.y0),
                DropSide::Right => (pane.x1, end + past),
                DropSide::Bottom => (pane.y1, end + past),
                _ => (end - past, pane.x0),
            },
        );
        let length = along.1 - along.0;
        let rect = if vertical {
            Rect::new(cross, along.0, self.width, length)
        } else {
            Rect::new(along.0, cross, length, self.width)
        }
        .intersect(element.rect);
        let past = match self.side {
            DropSide::Top => end - rect.y0,
            DropSide::Right => rect.x1 - end,
            DropSide::Bottom => rect.y1 - end,
            _ => end - rect.x0,
        };
        (!rect.is_empty()).then_some((
            rect,
            DropFoot {
                past: past.max(0) as f32,
                ..foot
            },
        ))
    }
}

impl DropFoot {
    pub(super) fn scaled(self, scale: f32) -> Self {
        Self {
            before: self.before * scale,
            after: self.after * scale,
            thickness: self.thickness * scale,
            radius: self.radius * scale,
            past: self.past * scale,
            ..self
        }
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
