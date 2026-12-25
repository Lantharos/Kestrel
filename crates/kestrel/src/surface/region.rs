use crate::rect::Rect;

const MAX_RECTS: usize = 128;

#[derive(Clone, Default, PartialEq)]
pub(crate) struct Region {
    rects: Vec<Rect>,
    rough: bool,
}

impl Region {
    fn simplify(&mut self) {
        if self.rects.len() <= MAX_RECTS {
            return;
        }
        let bounds = self
            .rects
            .iter()
            .fold(Rect::default(), |all, &rect| all.union(rect));
        self.rects.clear();
        self.rough = true;
        if !bounds.is_empty() {
            self.rects.push(bounds);
        }
    }

    pub(crate) fn add(&mut self, rect: Rect) {
        if rect.is_empty() {
            return;
        }
        let mut pieces = vec![rect];
        for existing in &self.rects {
            let mut next = Vec::with_capacity(pieces.len());
            for piece in pieces {
                next.extend(piece.subtract(*existing));
                if next.len() > MAX_RECTS {
                    self.rects.push(rect);
                    self.simplify();
                    return;
                }
            }
            pieces = next;
        }
        self.rects.extend(pieces);
        self.simplify();
    }

    pub(crate) fn subtract(&mut self, rect: Rect) {
        if rect.is_empty() {
            return;
        }
        let mut next = Vec::with_capacity(self.rects.len());
        for existing in &self.rects {
            next.extend(existing.subtract(rect));
            if next.len() > MAX_RECTS {
                self.rects = next;
                self.simplify();
                return;
            }
        }
        self.rects = next;
    }

    pub(crate) fn covers(&self, rect: Rect) -> bool {
        let mut area = 0;
        for cut in &self.rects {
            let piece = cut.intersect(rect);
            if !piece.is_empty() {
                area += i64::from(piece.width()) * i64::from(piece.height());
            }
        }
        !self.rough && area == i64::from(rect.width()) * i64::from(rect.height())
    }

    pub(crate) fn exact(self) -> Option<Self> {
        (!self.rough).then_some(self)
    }

    pub(crate) fn contains(&self, x: f64, y: f64) -> bool {
        self.rects.iter().any(|rect| rect.contains(x, y))
    }

    pub(crate) fn rects(&self) -> &[Rect] {
        &self.rects
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.rects.is_empty()
    }

    pub(crate) fn shrink_down(&self, divisor: i32) -> Self {
        let mut scaled = Self::default();
        for rect in &self.rects {
            scaled.add(Rect {
                x0: (rect.x0 + divisor - 1).div_euclid(divisor),
                y0: (rect.y0 + divisor - 1).div_euclid(divisor),
                x1: rect.x1.div_euclid(divisor),
                y1: rect.y1.div_euclid(divisor),
            });
        }
        scaled
    }

    pub(crate) fn scale_down(&self, divisor: i32) -> Self {
        let mut scaled = Self::default();
        for rect in &self.rects {
            scaled.add(rect.scale_down(divisor));
        }
        scaled
    }
}
