use std::time::{Duration, Instant};

use crate::Error;
use crate::backend::Backend;
use crate::output::Output;
use crate::state::State;
use crate::timer::{Timer, monotonic};

const MARGIN: Duration = Duration::from_millis(1);
const LEAST_COST: Duration = Duration::from_millis(2);
const SLACK: Duration = Duration::from_micros(500);
const ON_TIME: u32 = 512;
const SAMPLES: u32 = 128;
const CONTINUOUS: u32 = 4;

struct Turn {
    refresh: Duration,
    commit: Duration,
    waited: bool,
}

struct Aim {
    refresh: Duration,
    waited: bool,
    passed: bool,
}

#[derive(Default)]
pub(crate) struct Pace {
    turn: Option<Turn>,
    aim: Option<Aim>,
    slack: Duration,
    on_time: u32,
    pub(crate) held: bool,
    pub(crate) direct: bool,
}

impl Pace {
    fn rest(&mut self) {
        self.turn = None;
        self.held = false;
    }

    pub(super) fn committed(&mut self) {
        if let Some(turn) = self.turn.take() {
            self.aim = Some(Aim {
                refresh: turn.refresh,
                waited: turn.waited,
                passed: false,
            });
        }
    }

    fn waits_until(&self) -> Option<Duration> {
        let aim = self.aim.as_ref().filter(|aim| !aim.passed)?;
        Some(aim.refresh + MARGIN)
    }

    fn overdue(&mut self, now: Duration) -> Option<Duration> {
        self.waits_until().filter(|&until| now >= until)?;
        let aim = self.aim.as_mut()?;
        aim.passed = true;
        Some(aim.refresh)
    }

    pub(crate) fn refreshed(&mut self, time: Duration, interval: Duration) {
        let Some(aim) = self.aim.take().filter(|aim| aim.waited) else {
            return;
        };
        let late = time.saturating_sub(aim.refresh);
        if late < interval / 2 {
            self.on_time += 1;
            if self.on_time == ON_TIME {
                self.slack = self.slack.saturating_sub(SLACK / 5);
                self.on_time = 0;
            }
        } else if late < interval * 2 {
            self.slack = (self.slack + SLACK).min(interval / 2);
            self.on_time = 0;
        }
    }
}

impl Output {
    fn turn(&self, now: Duration, blanking: Duration) -> Option<Turn> {
        let interval = self.refresh_interval();
        if now.saturating_sub(self.refreshed) > interval * CONTINUOUS {
            return None;
        }
        let refresh = self.next_refresh(now);
        Some(Turn {
            refresh,
            commit: refresh.saturating_sub(blanking + MARGIN + self.pace.slack),
            waited: false,
        })
    }

    fn hold(
        &mut self,
        now: Duration,
        blanking: Option<Duration>,
        cost: Duration,
    ) -> Option<Duration> {
        let missed = |turn: &Turn| now >= turn.refresh;
        if self.pace.turn.as_ref().is_none_or(missed) {
            self.pace.turn = blanking.and_then(|blanking| self.turn(now, blanking));
        }
        let start = self.pace.turn.as_ref()?.commit.saturating_sub(cost);
        if now >= start {
            return None;
        }
        self.pace.turn.as_mut()?.waited = true;
        Some(start)
    }
}

#[derive(Default)]
struct Costs {
    before: Duration,
    now: Duration,
    samples: u32,
}

impl Costs {
    fn add(&mut self, took: Duration) {
        self.now = self.now.max(took);
        self.samples += 1;
        if self.samples == SAMPLES {
            self.before = std::mem::take(&mut self.now);
            self.samples = 0;
        }
    }

    fn most(&self) -> Duration {
        self.before.max(self.now).max(LEAST_COST)
    }
}

pub(crate) struct Pacing {
    pub(crate) timer: Timer,
    wake: Option<Duration>,
    pub(crate) began: Duration,
    costs: Costs,
}

impl Pacing {
    pub(crate) fn new() -> Result<Self, Error> {
        Ok(Self {
            timer: Timer::new()?,
            wake: None,
            began: Duration::ZERO,
            costs: Costs::default(),
        })
    }

    fn wake_at(&mut self, start: Option<Duration>) {
        if self.wake == start {
            return;
        }
        self.wake = start;
        let left = start.map(|start| start.saturating_sub(monotonic()));
        self.timer.arm(left.map(|left| Instant::now() + left));
    }

    pub(super) fn due(&mut self) {
        self.timer.fired();
        self.wake = None;
    }

    pub(crate) fn drawing(&mut self) {
        self.began = monotonic();
    }

    pub(crate) fn finished(&mut self, began: Duration) {
        self.costs.add(monotonic().saturating_sub(began));
    }
}

impl State {
    pub(super) fn holds_back(&mut self, backend: &Backend) -> bool {
        let now = monotonic();
        let most = self.pacing.costs.most();
        let mut due = false;
        let mut held = false;
        let mut wake: Option<Duration> = None;
        let mut missed = Vec::new();
        for output in &mut self.outputs {
            let key = output.key();
            let changed = self.damaged || output.recolored || !output.damage.is_empty();
            if !backend.ready(key) {
                output.pace.rest();
                missed.extend(output.pace.overdue(now).map(|refresh| (key, refresh)));
                wake = wake.into_iter().chain(output.pace.waits_until()).min();
                continue;
            }
            if !changed && !backend.updates_pending(key) {
                output.pace.rest();
                continue;
            }
            let cost = if changed { most } else { Duration::ZERO };
            let start = if changed && output.pace.direct {
                None
            } else {
                output.hold(now, backend.blanking(key), cost)
            };
            output.pace.held = start.is_some();
            held |= start.is_some();
            due |= start.is_none();
            wake = wake.into_iter().chain(start).min();
        }
        self.pacing.wake_at(wake);
        for (output, refresh) in missed {
            self.send_frame_callbacks(output, refresh);
        }
        held && !due
    }
}
