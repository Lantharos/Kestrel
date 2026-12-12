use crate::rect::Rect;

#[derive(Clone, Default)]
pub(crate) struct Region {
    operations: Vec<(bool, Rect)>,
}

impl Region {
    pub(crate) fn add(&mut self, rect: Rect) {
        self.operations.push((true, rect));
    }

    pub(crate) fn subtract(&mut self, rect: Rect) {
        self.operations.push((false, rect));
    }

    pub(crate) fn contains(&self, x: f64, y: f64) -> bool {
        self.operations
            .iter()
            .rev()
            .find(|(_, rect)| rect.contains(x, y))
            .is_some_and(|&(added, _)| added)
    }
}
