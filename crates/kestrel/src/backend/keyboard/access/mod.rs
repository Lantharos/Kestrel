mod enabling;
mod mouse;
mod sticky;

use std::os::fd::BorrowedFd;
use std::time::{Duration, Instant};

use xkbcommon::xkb::keysyms::{
    KEY_Alt_L, KEY_Alt_R, KEY_Caps_Lock, KEY_Control_L, KEY_Control_R, KEY_Hyper_L, KEY_Hyper_R,
    KEY_Meta_L, KEY_Meta_R, KEY_Shift_L, KEY_Shift_Lock, KEY_Shift_R, KEY_Super_L, KEY_Super_R,
};

use crate::Error;
use crate::backend::{Event, KeysFeature};
use crate::settings::KeyboardAccess;
use crate::timer::Timer;
use enabling::Enabling;
use mouse::MouseKeys;
use sticky::Sticky;

pub(crate) use sticky::Pressed as StickyPress;

pub(super) enum Filter {
    Pass,
    Swallow,
}

struct Pending {
    key: u32,
    due: Instant,
}

pub(crate) struct KeyAccess {
    followed: KeyboardAccess,
    flags: KeyboardAccess,
    timer: Timer,
    slow: Vec<Pending>,
    bounce: Option<(u32, Instant)>,
    swallowed: Vec<u32>,
    enabling: Enabling,
    pub(crate) sticky: Sticky,
    mouse: MouseKeys,
}

const MODIFIERS: [u32; 14] = [
    KEY_Shift_L,
    KEY_Shift_R,
    KEY_Control_L,
    KEY_Control_R,
    KEY_Alt_L,
    KEY_Alt_R,
    KEY_Meta_L,
    KEY_Meta_R,
    KEY_Super_L,
    KEY_Super_R,
    KEY_Hyper_L,
    KEY_Hyper_R,
    KEY_Caps_Lock,
    KEY_Shift_Lock,
];

pub(super) fn is_modifier(sym: u32) -> bool {
    MODIFIERS.contains(&sym)
}

fn is_shift(sym: u32) -> bool {
    sym == KEY_Shift_L || sym == KEY_Shift_R
}

pub(super) fn monotonic_ms() -> u32 {
    let now = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    (now.tv_sec as u64 * 1000 + now.tv_nsec as u64 / 1_000_000) as u32
}

impl KeyAccess {
    pub(super) fn new() -> Result<Self, Error> {
        Ok(Self {
            followed: KeyboardAccess::default(),
            flags: KeyboardAccess::default(),
            timer: Timer::new()?,
            slow: Vec::new(),
            bounce: None,
            swallowed: Vec::new(),
            enabling: Enabling::default(),
            sticky: Sticky::default(),
            mouse: MouseKeys::default(),
        })
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.timer.fd()
    }

    pub(super) fn flags(&self) -> &KeyboardAccess {
        &self.flags
    }

    pub(super) fn follow(&mut self, settings: KeyboardAccess, events: &mut Vec<Event>) -> bool {
        if settings == self.followed {
            return false;
        }
        self.followed = settings;
        let before = std::mem::replace(&mut self.flags, settings);
        if !settings.slow {
            self.slow.clear();
        }
        if !settings.bounce {
            self.bounce = None;
        }
        if !settings.by_keyboard {
            self.enabling = Enabling::default();
        }
        if before.mouse && !settings.mouse {
            self.mouse.release_all(monotonic_ms(), events);
        }
        self.rearm();
        before.sticky != settings.sticky
    }

    pub(super) fn press(
        &mut self,
        time: u32,
        key: u32,
        sym: u32,
        numlock: bool,
        events: &mut Vec<Event>,
    ) -> Filter {
        let now = Instant::now();
        if self.flags.by_keyboard {
            self.enabling.press(is_shift(sym), time, now);
        }
        let filter = self.filter_press(time, key, sym, numlock, now, events);
        if matches!(filter, Filter::Swallow) {
            self.swallowed.push(key);
        }
        self.rearm();
        filter
    }

    fn filter_press(
        &mut self,
        time: u32,
        key: u32,
        sym: u32,
        numlock: bool,
        now: Instant,
        events: &mut Vec<Event>,
    ) -> Filter {
        if self.flags.mouse && !numlock && mouse::handles(sym) {
            self.mouse.press(sym, time, now, &self.flags, events);
            return Filter::Swallow;
        }
        if self.flags.bounce
            && self.flags.bounce_delay > 0
            && self
                .bounce
                .is_some_and(|(bounced, until)| bounced == key && now < until)
        {
            if self.flags.bounce_beep_reject {
                events.push(Event::Bell);
            }
            return Filter::Swallow;
        }
        if self.flags.slow && self.flags.slow_delay > 0 {
            self.slow.push(Pending {
                key,
                due: now + Duration::from_millis(u64::from(self.flags.slow_delay)),
            });
            if self.flags.slow_beep_press {
                events.push(Event::Bell);
            }
            return Filter::Swallow;
        }
        Filter::Pass
    }

    pub(super) fn release(&mut self, key: u32, sym: u32, events: &mut Vec<Event>) -> Filter {
        let now = Instant::now();
        if self.flags.by_keyboard && self.enabling.release(is_shift(sym)) {
            self.toggle(KeysFeature::Sticky, events);
        }
        if self.flags.mouse && mouse::handles(sym) && self.swallowed.contains(&key) {
            self.mouse.stop();
        }
        if self.flags.bounce && self.flags.bounce_delay > 0 {
            self.bounce = Some((
                key,
                now + Duration::from_millis(u64::from(self.flags.bounce_delay)),
            ));
        }
        let filter = if let Some(index) = self.swallowed.iter().position(|&held| held == key) {
            self.swallowed.swap_remove(index);
            if let Some(index) = self.slow.iter().position(|pending| pending.key == key) {
                self.slow.remove(index);
                if self.flags.slow_beep_reject {
                    events.push(Event::Bell);
                }
            }
            Filter::Swallow
        } else {
            Filter::Pass
        };
        self.rearm();
        filter
    }

    pub(super) fn toggle(&mut self, feature: KeysFeature, events: &mut Vec<Event>) {
        if self.flags.change_beep {
            events.push(Event::Bell);
        }
        let enabled = match feature {
            KeysFeature::Sticky => {
                self.flags.sticky = !self.flags.sticky;
                self.flags.sticky
            }
            KeysFeature::Slow => {
                self.flags.slow = !self.flags.slow;
                if !self.flags.slow {
                    self.slow.clear();
                }
                self.flags.slow
            }
        };
        events.push(Event::KeysToggled { feature, enabled });
    }

    pub(super) fn due(&mut self, events: &mut Vec<Event>) -> Vec<u32> {
        self.timer.fired();
        let now = Instant::now();
        if self.enabling.held(now) {
            self.toggle(KeysFeature::Slow, events);
        }
        if self.mouse.next_move.is_some_and(|at| at <= now) {
            self.mouse.step(monotonic_ms(), now, &self.flags, events);
        }
        let accepted: Vec<u32> = self
            .slow
            .extract_if(.., |pending| pending.due <= now)
            .map(|pending| pending.key)
            .collect();
        for key in &accepted {
            self.swallowed.retain(|held| held != key);
            if self.flags.slow_beep_accept {
                events.push(Event::Bell);
            }
        }
        self.rearm();
        accepted
    }

    fn rearm(&mut self) {
        let deadline = self
            .slow
            .iter()
            .map(|pending| pending.due)
            .chain(self.enabling.hold_until)
            .chain(self.mouse.next_move)
            .min();
        self.timer.arm(deadline);
    }
}
