use crate::rect::Rect;

#[derive(Clone, Default, PartialEq)]
pub(crate) struct Region {
    rects: Vec<Rect>,
}

impl Region {
    pub(crate) fn add(&mut self, rect: Rect) {
        if rect.is_empty() {
            return;
        }
        let mut pieces = vec![rect];
        for existing in &self.rects {
            pieces = pieces
                .into_iter()
                .flat_map(|piece| piece.subtract(*existing))
                .collect();
        }
        self.rects.extend(pieces);
    }

    pub(crate) fn subtract(&mut self, rect: Rect) {
        self.rects = self
            .rects
            .iter()
            .flat_map(|existing| existing.subtract(rect))
            .collect();
    }

    pub(crate) fn covers(&self, rect: Rect) -> bool {
        let mut area = 0;
        for cut in &self.rects {
            let piece = cut.intersect(rect);
            if !piece.is_empty() {
                area += i64::from(piece.width()) * i64::from(piece.height());
            }
        }
        area == i64::from(rect.width()) * i64::from(rect.height())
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

    pub(crate) fn scale_down(&self, divisor: i32) -> Self {
        let mut scaled = Self::default();
        for rect in &self.rects {
            scaled.add(rect.scale_down(divisor));
        }
        scaled
    }
}
