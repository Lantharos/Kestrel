mod growth;
mod shake;

use std::time::Instant;

use xkbcommon::xkb::keysyms::KEY_Control_L;

use crate::Error;
use crate::scene::{Element, Motion};
use crate::seat::Cursor;
use crate::settings::Access as Settings;
use crate::state::State;
use crate::timer::Timer;
use growth::Growth;
use shake::Shake;

pub(crate) struct Access {
    pub(crate) settings: Settings,
    growth: Growth,
    shake: Shake,
    timer: Timer,
    tap: bool,
}

impl Access {
    pub(crate) fn new(settings: Settings) -> Result<Self, Error> {
        Ok(Self {
            settings,
            growth: Growth::default(),
            shake: Shake::default(),
            timer: Timer::new()?,
            tap: false,
        })
    }

    pub(crate) fn fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.timer.fd()
    }
}

impl State {
    pub(crate) fn pointer_growth(&self) -> f64 {
        self.access.growth.value()
    }

    pub(crate) fn pointer_grown(&self) -> bool {
        self.access.growth.value() != 1.0
    }

    pub(crate) fn access_settings_changed(&mut self) {
        let settings = self.settings.access();
        self.access.settings = settings;
        if !settings.shake_pointer {
            self.access.shake.reset();
        }
        if !settings.shake_pointer && !settings.locate_pointer {
            self.access.growth.reset();
            self.access.timer.arm(None);
            self.cursor_moved = true;
        }
    }

    pub(crate) fn access_pointer_moved(&mut self, time: u32, from: (f64, f64)) {
        if !self.access.settings.shake_pointer {
            return;
        }
        let shown = !matches!(self.seat.cursor, Cursor::Hidden);
        if self.seat.buttons > 0 || self.pointer_constrained() || !shown {
            self.access.shake.reset();
            return;
        }
        let (x, y) = self.seat.position;
        if self
            .access
            .shake
            .feed(u64::from(time) * 1000, x - from.0, y - from.1)
        {
            self.grow_pointer();
        }
    }

    pub(crate) fn access_key(&mut self, key: u32, pressed: bool) {
        if !self.access.settings.locate_pointer {
            return;
        }
        let control = self.shortcuts.symbols.as_ref().is_some_and(|symbols| {
            symbols.symbols(key, self.seat.modifiers[3])[0].raw() == KEY_Control_L
        });
        if pressed {
            self.access.tap = control && self.seat.pressed.is_empty();
        } else if std::mem::take(&mut self.access.tap) && control {
            self.grow_pointer();
        }
    }

    pub(crate) fn access_button(&mut self) {
        self.access.tap = false;
    }

    pub(crate) fn access_timer_fired(&mut self) {
        self.access.timer.fired();
        self.access
            .growth
            .release(Instant::now(), !self.access.settings.animations);
        self.cursor_moved = true;
    }

    pub(crate) fn access_animating(&self) -> bool {
        self.access.growth.animating()
    }

    pub(crate) fn step_access(&mut self) {
        if self.access_animating() {
            self.access.growth.step(Instant::now());
            self.cursor_moved = true;
            self.damaged = true;
        }
    }

    pub(crate) fn grow_with_pointer(&self, elements: &mut [Element]) {
        let growth = self.pointer_growth() as f32;
        if growth == 1.0 {
            return;
        }
        let origin = (
            self.seat.position.0.floor() as f32,
            self.seat.position.1.floor() as f32,
        );
        for element in elements {
            element.motion = Motion {
                scale: (growth, growth),
                origin,
                ..Motion::default()
            };
        }
    }

    fn grow_pointer(&mut self) {
        let size = self.cursor_theme.size();
        self.access
            .growth
            .enlarge(size, Instant::now(), !self.access.settings.animations);
        self.access.timer.arm(self.access.growth.deadline());
        self.cursor_moved = true;
        self.damaged = true;
    }
}
