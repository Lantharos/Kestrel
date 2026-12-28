use std::env;
use std::time::{Duration, Instant};

use super::Output;
use crate::Error;
use crate::lock::Lock;
use crate::poller::WALLPAPER;
use crate::scene::Scene;
use crate::state::State;
use crate::timer::{Timer, monotonic};

const TICK: Duration = Duration::from_millis(16);
const PATIENCE: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(crate) struct Handoff {
    pub(crate) greeter: bool,
    waiting: Vec<u32>,
    revealed: bool,
    pace: Option<Pace>,
}

struct Pace {
    timer: Timer,
    until: Instant,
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
            ..Self::default()
        };
        if wait_for_wallpaper {
            let mut timer = Timer::new()?;
            state.poller.watch(timer.fd(), WALLPAPER)?;
            let now = Instant::now();
            timer.arm(Some(now + TICK));
            handoff.pace = Some(Pace {
                timer,
                until: now + PATIENCE,
            });
            handoff
                .waiting
                .extend(state.outputs.iter().map(Output::key));
        }
        Ok(handoff)
    }

    pub(crate) fn add_output(&mut self, key: u32) {
        if self.pace.is_some() && !self.waiting.contains(&key) {
            self.waiting.push(key);
        }
    }

    pub(crate) fn remove_output(&mut self, key: u32) {
        self.waiting.retain(|&waiting| waiting != key);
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
            && (!self.revealed
                || !scene.elements[..scene.wallpaper].iter().any(|element| {
                    if element.motion.opacity <= 0.0 {
                        return false;
                    }
                    let covered = element.rect.intersect(rect);
                    rect.width() - covered.width() <= 1 && rect.height() - covered.height() <= 1
                }))
        {
            return true;
        }
        output.damage_all();
        self.waiting.swap_remove(index);
        if self.waiting.is_empty() {
            self.pace = None;
        }
        false
    }

    /// Which outputs still wait for the shell, or none once it has taken too long.
    fn tick(&mut self) -> Vec<u32> {
        let now = Instant::now();
        match &mut self.pace {
            Some(pace) if now < pace.until => {
                pace.timer.arm(Some(now + TICK));
                self.waiting.clone()
            }
            _ => {
                self.waiting.clear();
                self.pace = None;
                Vec::new()
            }
        }
    }
}

impl State {
    /// Lets the session draw behind the login screen's last picture.
    pub(crate) fn tick_handoff(&mut self) {
        let waiting = self.handoff.tick();
        if waiting.is_empty() {
            self.uncover();
        }
        let time = monotonic();
        for output in waiting {
            self.send_frame_callbacks(output, time);
        }
    }

    pub(crate) fn finish_handoff(&mut self) {
        if !std::mem::replace(&mut self.handoff.revealed, true) {
            self.uncover();
        }
    }

    fn uncover(&mut self) {
        for output in &mut self.outputs {
            output.damage_all();
        }
        self.damaged = true;
    }
}
