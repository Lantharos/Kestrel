use std::collections::VecDeque;

use crate::rect::Rect;

const KEPT_FRAMES: usize = 8;
const MERGE_COST: i64 = 32 * 32;

#[derive(Clone, Default)]
pub(crate) struct Damage {
    regions: [Rect; Self::CAPACITY],
    len: usize,
}

fn pixels(rect: Rect) -> i64 {
    i64::from(rect.width()) * i64::from(rect.height())
}

fn extra(a: Rect, b: Rect) -> i64 {
    pixels(a.union(b)) - pixels(a) - pixels(b)
}

impl FromIterator<Rect> for Damage {
    fn from_iter<I: IntoIterator<Item = Rect>>(rects: I) -> Self {
        let mut damage = Self::default();
        for rect in rects {
            damage.add(rect);
        }
        damage
    }
}

impl Damage {
    pub(crate) const CAPACITY: usize = 8;

    pub(crate) fn touches(&self, area: Option<Rect>) -> bool {
        area.is_none_or(|area| {
            self.regions()
                .iter()
                .any(|region| !region.intersect(area).is_empty())
        })
    }

    pub(crate) fn whole(full: Rect) -> Self {
        let mut damage = Self::default();
        damage.add(full);
        damage
    }

    pub(crate) fn regions(&self) -> &[Rect] {
        &self.regions[..self.len]
    }

    pub(crate) fn map(&mut self, map: impl Fn(Rect) -> Rect) {
        for rect in &mut self.regions[..self.len] {
            *rect = map(*rect);
        }
    }

    fn remove(&mut self, index: usize) -> Rect {
        self.len -= 1;
        let removed = self.regions[index];
        self.regions[index] = self.regions[self.len];
        removed
    }

    pub(crate) fn add(&mut self, mut rect: Rect) {
        if rect.is_empty() {
            return;
        }
        loop {
            if let Some(index) = self.regions().iter().position(|&other| {
                !other.intersect(rect).is_empty() || extra(other, rect) <= MERGE_COST
            }) {
                let merged = self.regions[index].union(rect);
                if merged == self.regions[index] {
                    return;
                }
                self.remove(index);
                rect = merged;
            } else if self.len < Self::CAPACITY {
                self.regions[self.len] = rect;
                self.len += 1;
                return;
            } else {
                let mut best = (i64::MAX, 0, 0);
                for (i, &a) in self.regions().iter().enumerate() {
                    best = best.min((extra(a, rect), i, self.len));
                    for (j, &b) in self.regions().iter().enumerate().skip(i + 1) {
                        best = best.min((extra(a, b), i, j));
                    }
                }
                let (_, i, j) = best;
                if j < self.len {
                    std::mem::swap(&mut self.regions[j], &mut rect);
                }
                rect = self.remove(i).union(rect);
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct DamageHistory {
    frame: u64,
    recent: VecDeque<Damage>,
}

impl DamageHistory {
    pub(crate) fn record(&mut self, damage: Damage) -> u64 {
        self.frame += 1;
        if self.recent.len() == KEPT_FRAMES {
            self.recent.pop_back();
        }
        self.recent.push_front(damage);
        self.frame
    }

    pub(crate) fn since(&self, rendered: Option<u64>, full: Rect) -> Damage {
        let Some(rendered) = rendered else {
            return Damage::whole(full);
        };
        let missed = (self.frame - rendered) as usize;
        if missed > self.recent.len() {
            return Damage::whole(full);
        }
        self.recent
            .iter()
            .take(missed)
            .flat_map(Damage::regions)
            .copied()
            .collect()
    }
}
