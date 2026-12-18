use std::time::{Duration, Instant};

use wayland_server::Resource;

use crate::Error;
use crate::output::Output;
use crate::state::State;
use crate::timer::Timer;
use crate::wayland::text::Pointing;

const DWELL: Duration = Duration::from_millis(180);
const TARGET: f64 = 2.0;
const REARM: f64 = 16.0;

#[derive(Clone, Copy)]
struct Corner {
    output: u32,
    x: f64,
    y: f64,
    side: f64,
}

impl Corner {
    fn contains(self, (x, y): (f64, f64)) -> bool {
        if !(self.y..self.y + TARGET).contains(&y) {
            return false;
        }
        if self.side > 0.0 {
            (self.x..self.x + TARGET).contains(&x)
        } else {
            (self.x - TARGET..=self.x).contains(&x)
        }
    }

    fn exposed(self, outputs: &[Output]) -> bool {
        let inside = self.x + self.side * 0.5;
        let outside = self.x - self.side * 0.5;
        !outputs.iter().any(|other| {
            let rect = other.rect();
            rect.contains(inside, self.y - 0.5) || rect.contains(outside, self.y + 0.5)
        })
    }
}

pub(crate) struct Corners {
    pub(crate) timer: Timer,
    enabled: bool,
    targets: Vec<Corner>,
    pending: Option<Corner>,
    latched: Option<Corner>,
}

impl Corners {
    pub(crate) fn new(enabled: bool) -> Result<Self, Error> {
        Ok(Self {
            timer: Timer::new()?,
            enabled,
            targets: Vec::new(),
            pending: None,
            latched: None,
        })
    }

    pub(crate) fn set_enabled(&mut self, outputs: &[Output], enabled: bool) {
        if self.enabled != enabled {
            self.enabled = enabled;
            self.arrange(outputs);
        }
    }

    pub(crate) fn arrange(&mut self, outputs: &[Output]) {
        self.cancel();
        self.latched = None;
        self.targets.clear();
        if !self.enabled || crate::confinement::kiosk() {
            return;
        }
        for output in outputs {
            let rect = output.rect();
            for (x, side) in [(rect.x0, 1.0), (rect.x1, -1.0)] {
                let corner = Corner {
                    output: output.key(),
                    x: f64::from(x),
                    y: f64::from(rect.y0),
                    side,
                };
                if corner.exposed(outputs) {
                    self.targets.push(corner);
                }
            }
        }
    }

    pub(crate) fn cancel(&mut self) {
        if self.pending.take().is_some() {
            self.timer.arm(None);
        }
    }
}

impl State {
    fn overview_target(&self, key: u32) -> Option<&Output> {
        let output = self.output(key)?;
        (!self.lock.locked
            && self.text.pointing == Pointing::Pointer
            && self.seat.buttons == 0
            && !self.dragging()
            && !self.pointer_constrained()
            && !self.shortcuts_inhibited()
            && self.windows.grab.is_none()
            && self.windows.keyboard_grab.is_none()
            && self.windows.exclusive_focus().is_none()
            && !self.windows.stack.iter().any(|window| {
                window.fullscreen
                    && window.visible()
                    && self.window_rects(window).0 == output.rect()
            }))
        .then_some(output)
    }

    pub(crate) fn check_corner(&mut self) {
        let point = self.seat.position;
        let corners = &mut self.corners;
        if let Some(held) = corners.latched {
            if (point.0 - held.x).abs() < REARM && (point.1 - held.y).abs() < REARM {
                return;
            }
            corners.latched = None;
        }
        if let Some(pending) = corners.pending {
            if pending.contains(point) {
                return;
            }
            corners.cancel();
        }
        let Some(&hit) = corners.targets.iter().find(|corner| corner.contains(point)) else {
            return;
        };
        if self.overview_target(hit.output).is_some() {
            self.corners.pending = Some(hit);
            self.corners.timer.arm(Some(Instant::now() + DWELL));
        } else {
            self.corners.latched = Some(hit);
        }
    }

    pub(crate) fn corner_due(&mut self) {
        self.corners.timer.fired();
        let Some(hit) = self.corners.pending.take() else {
            return;
        };
        if !hit.contains(self.seat.position) {
            return;
        }
        self.corners.latched = Some(hit);
        let Some(output) = self.overview_target(hit.output) else {
            return;
        };
        let name = output.info.name.clone();
        self.cancel_click();
        for mode in &self.text.input_modes {
            if mode.version() >= 7 {
                mode.hot_corner(name.clone());
            }
        }
    }
}
