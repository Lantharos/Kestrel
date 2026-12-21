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
    waiting: Vec<u32>,
    timeout: Option<Timer>,
}

impl Handoff {
    pub(crate) fn start(state: &State) -> Result<Self, Error> {
        let greeter =
            env::var_os("GREETD_SOCK").is_some() && env::var_os("KESTREL_LOGIN_LAYOUT").is_some();
        let mut handoff = Self {
            greeter,
            ..Self::default()
        };
        if !greeter
            && !state.recovery.restarted
            && !crate::confinement::kiosk()
            && env::var_os("KESTREL_WAIT_FOR_WALLPAPER").is_some()
        {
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

    pub(crate) fn hold(&mut self, output: &mut Output, lock: &Lock, scene: &Scene) -> bool {
        let key = output.key();
        if self.greeter {
            return !lock.shown().any(|surface| surface.output == Some(key));
        }
        let Some(index) = self.waiting.iter().position(|waiting| *waiting == key) else {
            return false;
        };
        let rect = output.rect();
        if !lock.locked
            && !scene.elements[..scene.wallpaper]
                .iter()
                .any(|element| element.rect.intersect(rect) == rect)
        {
            return true;
        }
        output.damage_all();
        self.waiting.swap_remove(index);
        if self.waiting.is_empty() {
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
        self.timeout = None;
    }
}
