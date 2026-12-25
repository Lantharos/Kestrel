use crate::Error;
use crate::backend::{DisplayMode, DisplayRequest, OutputInfo};
use crate::state::State;
use crate::timer::Timer;
use std::collections::HashMap;
use std::time::{Duration, Instant};

const HOLD: Duration = Duration::from_secs(2);
const WAKE_REFRESH: u32 = 60_000;

pub(crate) struct Relight {
    pub(crate) timer: Timer,
    until: HashMap<u32, Instant>,
}

impl Relight {
    pub(crate) fn new() -> Result<Self, Error> {
        Ok(Self {
            timer: Timer::new()?,
            until: HashMap::new(),
        })
    }

    fn arm(&mut self) {
        self.timer.arm(self.until.values().copied().min());
    }

    pub(super) fn forget(&mut self, key: u32) {
        if self.until.remove(&key).is_some() {
            self.arm();
        }
    }
}

fn wake_mode(info: &OutputInfo, mode: DisplayMode) -> Option<DisplayMode> {
    info.modes
        .iter()
        .copied()
        .filter(|m| m.size == mode.size && m.refresh < mode.refresh && !info.refused.contains(m))
        .min_by_key(|m| m.refresh.abs_diff(WAKE_REFRESH))
}

impl State {
    pub(crate) fn wake_monitors(&mut self, new: Option<u32>) {
        self.relight(false, new);
    }

    pub(crate) fn relight_displays(&mut self) {
        self.relight(true, None);
    }

    fn relight(&mut self, manual: bool, new: Option<u32>) {
        if !self.display_power.on {
            return;
        }
        let mut known = self
            .settings
            .string_list("com.lantharos.luft", "monitors-needing-wake")
            .unwrap_or_default();
        if !manual && known.is_empty() {
            return;
        }
        let count = known.len();
        let until = Instant::now() + HOLD;
        for output in &mut self.outputs {
            let key = output.key();
            if new.is_some_and(|k| k != key) || self.relight.until.contains_key(&key) {
                continue;
            }
            let info = &output.info;
            let id = format!("{}:{}:{}", info.make, info.model, info.serial);
            let remembered = known.contains(&id);
            if !manual && !remembered {
                continue;
            }
            let mode = self
                .display_requests
                .iter()
                .rev()
                .find_map(|request| match request {
                    DisplayRequest::Mode(k, mode) if *k == key => Some(*mode),
                    _ => None,
                })
                .unwrap_or_else(|| output.mode());
            let Some(wake) = wake_mode(info, mode) else {
                continue;
            };
            if manual && !remembered && info.name.starts_with("HDMI") {
                known.push(id);
            }
            self.display_requests
                .push(DisplayRequest::Relight(key, wake));
            self.relight.until.insert(key, until);
            output.damage_all();
            self.damaged = true;
        }
        self.relight.arm();
        if known.len() != count {
            crate::settings::write_setting(
                "/com/lantharos/luft/monitors-needing-wake",
                Some(known.into()),
            );
        }
    }

    pub(crate) fn restore_monitors(&mut self) {
        self.relight.timer.fired();
        self.restore_modes(Some(Instant::now()));
    }

    pub(crate) fn finish_relight(&mut self) {
        self.restore_modes(None);
    }

    fn restore_modes(&mut self, now: Option<Instant>) {
        for output in &mut self.outputs {
            let key = output.key();
            if self
                .relight
                .until
                .get(&key)
                .is_some_and(|end| now.is_none_or(|t| t >= *end))
            {
                self.relight.until.remove(&key);
                self.display_requests
                    .push(DisplayRequest::Mode(key, output.mode()));
                output.damage_all();
                self.damaged = true;
            }
        }
        self.relight.arm();
    }
}
