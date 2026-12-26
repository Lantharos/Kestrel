use std::time::{Duration, Instant};

use wayland_protocols_wlr::output_management::v1::server::zwlr_output_configuration_v1::ZwlrOutputConfigurationV1;

use crate::Error;
use crate::backend::DisplayMode;
use crate::output::{Placement, Saved};
use crate::state::State;
use crate::timer::Timer;

const PATIENCE: Duration = Duration::from_secs(5);

pub(crate) struct Trials {
    pub(crate) timer: Timer,
    current: Option<Trial>,
}

struct Trial {
    configuration: ZwlrOutputConfigurationV1,
    before: Vec<Saved>,
    waiting: Vec<(u32, DisplayMode)>,
}

impl Trials {
    pub(crate) fn new() -> Result<Self, Error> {
        Ok(Self {
            timer: Timer::new()?,
            current: None,
        })
    }

    pub(super) fn before(&self) -> Option<&Vec<Saved>> {
        self.current.as_ref().map(|trial| &trial.before)
    }

    fn take(&mut self) -> Option<Trial> {
        self.timer.arm(None);
        self.current.take()
    }
}

impl State {
    pub(super) fn try_layout(
        &mut self,
        configuration: &ZwlrOutputConfigurationV1,
        placements: Vec<(u32, Placement)>,
    ) {
        let before = match self.trials.take() {
            Some(replaced) => {
                replaced.configuration.cancelled();
                replaced.before
            }
            None => self.layouts.saved.clone(),
        };
        let mut waiting = Vec::new();
        for (key, placement) in &placements {
            if !placement.enabled {
                continue;
            }
            let shown = self.outputs.iter_mut().map(|output| &mut output.info);
            for info in shown.chain(&mut self.disabled_outputs) {
                if info.key == *key {
                    info.refused.clear();
                }
            }
            if self
                .output(*key)
                .is_none_or(|output| output.mode() != placement.mode)
            {
                waiting.push((*key, placement.mode));
            }
        }
        self.trials.current = Some(Trial {
            configuration: configuration.clone(),
            before,
            waiting,
        });
        self.trials.timer.arm(Some(Instant::now() + PATIENCE));
        self.arrange_layout(placements);
        self.finish_trial();
    }

    pub(crate) fn mode_settled(&mut self, output: u32, mode: DisplayMode, accepted: bool) {
        let Some(trial) = &mut self.trials.current else {
            return;
        };
        let Some(index) = trial
            .waiting
            .iter()
            .position(|waiting| *waiting == (output, mode))
        else {
            return;
        };
        if accepted {
            trial.waiting.swap_remove(index);
            self.finish_trial();
        } else {
            self.abandon_trial();
        }
    }

    pub(crate) fn abandon_trial(&mut self) {
        if let Some(trial) = self.trials.take() {
            trial.configuration.failed();
            self.layouts.saved = trial.before;
            self.layouts.save();
            self.layout_changed();
        }
    }

    pub(super) fn cancel_trial(&mut self) -> bool {
        let trial = self.trials.take();
        if let Some(trial) = &trial {
            trial.configuration.cancelled();
        }
        trial.is_some()
    }

    fn finish_trial(&mut self) {
        let tried = self
            .trials
            .current
            .as_ref()
            .is_some_and(|trial| trial.waiting.is_empty());
        if tried && let Some(trial) = self.trials.take() {
            trial.configuration.succeeded();
            self.layouts.save();
        }
    }
}
