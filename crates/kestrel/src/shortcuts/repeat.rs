use std::os::fd::BorrowedFd;
use std::time::Duration;

use kestrel_protocols::shortcuts::server::kestrel_shortcut_v1::KestrelShortcutV1;
use wayland_server::Resource;

use crate::Error;
use crate::state::State;
use crate::timer::Timer;

pub(crate) struct Repeat {
    timer: Timer,
    held: Option<(u32, Option<KestrelShortcutV1>)>,
}

impl Repeat {
    pub(crate) fn new() -> Result<Self, Error> {
        Ok(Self {
            timer: Timer::new()?,
            held: None,
        })
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.timer.fd()
    }

    pub(crate) fn start(
        &mut self,
        key: u32,
        resource: Option<KestrelShortcutV1>,
        repeat: (i32, i32),
    ) {
        if repeat.0 > 0 {
            self.held = Some((key, resource));
            self.update(repeat);
        }
    }

    pub(crate) fn update(&mut self, (rate, delay): (i32, i32)) {
        if self.held.is_none() {
            return;
        }
        if rate <= 0 {
            self.stop();
            return;
        }
        let interval = Duration::from_secs(1) / rate as u32;
        let delay = Duration::from_millis(delay.max(1) as u64);
        self.timer.arm_repeating(delay, interval);
    }

    pub(crate) fn stop(&mut self) {
        if self.held.take().is_some() {
            self.timer.arm(None);
        }
    }

    pub(crate) fn release(&mut self, key: u32) {
        if self.held.as_ref().is_some_and(|(held, _)| *held == key) {
            self.stop();
        }
    }

    pub(crate) fn forget(&mut self, resource: &KestrelShortcutV1) {
        if self
            .held
            .as_ref()
            .is_some_and(|(_, held)| held.as_ref() == Some(resource))
        {
            self.stop();
        }
    }
}

impl State {
    pub(crate) fn repeat_shortcut(&mut self) {
        self.shortcuts.repeat.timer.drain();
        let Some((key, resource)) = &self.shortcuts.repeat.held else {
            return;
        };
        let Some(resource) = resource.clone() else {
            if !self.lock.locked
                && let Some(symbols) = &self.shortcuts.symbols
                && self.key_grab(
                    symbols.symbols(*key, self.seat.modifiers[3])[0],
                    symbols.modifiers(self.seat.modifiers),
                )
            {
                return;
            }
            self.shortcuts.repeat.stop();
            return;
        };
        if !resource.is_alive() {
            self.shortcuts.repeat.stop();
            return;
        }
        let time = self.now();
        self.send_pressed(&resource, time);
    }
}
