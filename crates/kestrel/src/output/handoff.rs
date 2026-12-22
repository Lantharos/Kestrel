use std::env;
use std::time::{Duration, Instant};

use super::Output;
use crate::Error;
use crate::lock::Lock;
use crate::poller::WALLPAPER;
use crate::scene::Scene;
use crate::state::State;
use crate::timer::Timer;

#[derive(Default)]
pub(crate) struct Handoff {
    pub(crate) greeter: bool,
    wait_for_wallpaper: bool,
    waiting: Vec<u32>,
    timeout: Option<Timer>,
}

impl Handoff {
    pub(crate) fn start(state: &State) -> Result<Self, Error> {
        let greeter =
            env::var_os("GREETD_SOCK").is_some() && env::var_os("KESTREL_LOGIN_LAYOUT").is_some();
        let wait_for_wallpaper = !greeter
            && !state.recovery.restarted
            && !crate::confinement::kiosk()
            && env::var_os("KESTREL_WAIT_FOR_WALLPAPER").is_some();
        let mut handoff = Self {
            greeter,
            wait_for_wallpaper,
            ..Self::default()
        };
        if greeter || wait_for_wallpaper {
            let mut timer = Timer::new()?;
            state.poller.watch(timer.fd(), WALLPAPER)?;
            timer.arm(Some(Instant::now() + Duration::from_secs(5)));
            handoff.timeout = Some(timer);
            handoff
                .waiting
                .extend(state.outputs.iter().map(Output::key));
        }
        Ok(handoff)
    }

    pub(crate) fn add_output(&mut self, key: u32) {
        if (self.greeter || self.wait_for_wallpaper)
            && self.timeout.is_some()
            && !self.waiting.contains(&key)
        {
            self.waiting.push(key);
        }
    }

    pub(crate) fn remove_output(&mut self, key: u32) {
        self.waiting.retain(|&waiting| waiting != key);
    }

    pub(crate) fn hold(&mut self, output: &mut Output, lock: &Lock, scene: &Scene) -> bool {
        let key = output.key();
        let Some(index) = self.waiting.iter().position(|waiting| *waiting == key) else {
            return false;
        };
        if self.greeter {
            if !lock.shown().any(|surface| surface.output == Some(key)) {
                return true;
            }
            self.waiting.swap_remove(index);
            if self.waiting.is_empty() {
                self.timeout = None;
            }
            return false;
        }
        let rect = output.rect();
        if !lock.locked
            && !scene.elements[..scene.wallpaper].iter().any(|element| {
                if element.motion.opacity <= 0.0 {
                    return false;
                }
                let covered = element.rect.intersect(rect);
                rect.width() - covered.width() <= 1 && rect.height() - covered.height() <= 1
            })
        {
            return true;
        }
        output.damage_all();
        self.waiting.swap_remove(index);
        if self.waiting.is_empty() {
            self.wait_for_wallpaper = false;
            self.timeout = None;
        }
        false
    }

    pub(crate) fn expire(&mut self, outputs: &mut [Output]) {
        for output in outputs {
            if self.waiting.contains(&output.key()) {
                output.damage_all();
            }
        }
        self.waiting.clear();
        self.wait_for_wallpaper = false;
        self.timeout = None;
    }
}
