use std::time::{Duration, Instant};

const SHIFT_PRESSES: u32 = 5;
const SHIFT_WINDOW_MS: u32 = 15_000;
const SHIFT_HOLD: Duration = Duration::from_secs(8);

#[derive(Default)]
pub(super) struct Enabling {
    shifts: u32,
    last_shift: u32,
    pub(super) hold_until: Option<Instant>,
}

impl Enabling {
    pub(super) fn press(&mut self, shift: bool, time: u32, now: Instant) {
        if !shift {
            self.shifts = 0;
            self.hold_until = None;
            return;
        }
        self.hold_until.get_or_insert(now + SHIFT_HOLD);
        if time > self.last_shift.saturating_add(SHIFT_WINDOW_MS) {
            self.shifts = 1;
        } else {
            self.shifts += 1;
        }
        self.last_shift = time;
    }

    pub(super) fn release(&mut self, shift: bool) -> bool {
        if !shift {
            return false;
        }
        self.hold_until = None;
        if self.shifts < SHIFT_PRESSES {
            return false;
        }
        self.shifts = 0;
        true
    }

    pub(super) fn held(&mut self, now: Instant) -> bool {
        if self.hold_until.is_some_and(|until| until <= now) {
            self.hold_until = None;
            return true;
        }
        false
    }
}
