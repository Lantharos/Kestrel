use std::collections::VecDeque;

use crate::rect::Rect;

const KEPT_FRAMES: usize = 8;

#[derive(Default)]
pub(crate) struct DamageHistory {
    frame: u64,
    recent: VecDeque<Rect>,
}

impl DamageHistory {
    pub(crate) fn record(&mut self, damage: Rect) -> u64 {
        self.frame += 1;
        self.recent.push_front(damage);
        self.recent.truncate(KEPT_FRAMES);
        self.frame
    }

    pub(crate) fn since(&self, rendered: Option<u64>, full: Rect) -> Rect {
        let Some(rendered) = rendered else {
            return full;
        };
        let missed = (self.frame - rendered) as usize;
        if missed > self.recent.len() {
            return full;
        }
        self.recent
            .iter()
            .take(missed)
            .fold(Rect::default(), |damage, region| damage.union(*region))
            .intersect(full)
    }
}
