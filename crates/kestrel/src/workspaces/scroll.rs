use std::time::{Duration, Instant};

use crate::seat::AxisEvent;
use crate::shortcuts::SUPER;
use crate::state::State;

const SMOOTH_RESET: Duration = Duration::from_millis(180);
const SMOOTH_SPACING: Duration = Duration::from_millis(200);
const WHEEL_SPACING: Duration = Duration::from_millis(160);
const SCROLL_DISTANCE: f32 = 400.0;
const SMOOTH_STEP: f64 = 10.0;
const SOURCE_FINGER: u32 = 1;
const AXIS_HORIZONTAL: u32 = 1;

#[derive(Default)]
pub(crate) struct Scroll {
    source: Option<u32>,
    delta: (f64, f64),
    discrete: (i32, i32),
    stopped: bool,
    taken: bool,
    swiping: bool,
    last_step: Option<Instant>,
    last_scroll: Option<Instant>,
    accumulated: f64,
}

impl Scroll {
    fn take_frame(&mut self) -> Frame {
        let frame = Frame {
            source: self.source.take(),
            delta: std::mem::take(&mut self.delta),
            discrete: std::mem::take(&mut self.discrete),
            stopped: std::mem::take(&mut self.stopped),
        };
        self.taken = false;
        frame
    }

    fn step(&mut self, frame: &Frame) -> i32 {
        let now = Instant::now();
        let spaced = |spacing| {
            self.last_step
                .is_none_or(|last| now.duration_since(last) >= spacing)
        };
        let step = if frame.discrete != (0, 0) {
            if !spaced(WHEEL_SPACING) {
                return 0;
            }
            let (x, y) = frame.discrete;
            if y != 0 { y.signum() } else { x.signum() }
        } else {
            if self
                .last_scroll
                .is_none_or(|last| now.duration_since(last) > SMOOTH_RESET)
            {
                self.accumulated = 0.0;
            }
            self.last_scroll = Some(now);
            let (dx, dy) = frame.delta;
            self.accumulated += if dy.abs() >= dx.abs() { dy } else { dx } / SMOOTH_STEP;
            if self.accumulated.abs() < 1.0 || !spaced(SMOOTH_SPACING) {
                return 0;
            }
            let step = self.accumulated.signum() as i32;
            self.accumulated = 0.0;
            step
        };
        self.last_step = Some(now);
        step
    }
}

struct Frame {
    source: Option<u32>,
    delta: (f64, f64),
    discrete: (i32, i32),
    stopped: bool,
}

impl State {
    pub(crate) fn workspace_scroll(&mut self, event: &AxisEvent) -> bool {
        if self.lock.locked || crate::confinement::kiosk() {
            return false;
        }
        let scroll = &mut self.workspaces.scroll;
        if !scroll.taken && !scroll.swiping && !self.super_held() {
            return false;
        }
        let scroll = &mut self.workspaces.scroll;
        scroll.taken = true;
        match *event {
            AxisEvent::Source(source) => scroll.source = Some(source),
            AxisEvent::Value { axis, value, .. } if axis == AXIS_HORIZONTAL => {
                scroll.delta.0 += value
            }
            AxisEvent::Value { value, .. } => scroll.delta.1 += value,
            AxisEvent::Value120 { axis, value } if axis == AXIS_HORIZONTAL => {
                scroll.discrete.0 += value
            }
            AxisEvent::Value120 { value, .. } => scroll.discrete.1 += value,
            AxisEvent::Stop { .. } => scroll.stopped = true,
            AxisEvent::Direction { .. } => {}
        }
        true
    }

    pub(crate) fn workspace_scroll_frame(&mut self) -> bool {
        if self.lock.locked || crate::confinement::kiosk() || !self.workspaces.scroll.taken {
            return false;
        }
        let time = self.now();
        let frame = self.workspaces.scroll.take_frame();
        let finger = frame.source == Some(SOURCE_FINGER) || self.workspaces.scroll.swiping;
        if finger {
            let (dx, dy) = frame.delta;
            let along = if dy.abs() > dx.abs() { dy } else { dx } as f32;
            if frame.stopped || (dx == 0.0 && dy == 0.0) {
                self.workspaces.scroll.swiping = false;
                self.swipe_ended(time, SCROLL_DISTANCE, false);
                return true;
            }
            if !self.workspaces.scroll.swiping {
                self.workspaces.scroll.swiping = true;
                self.swipe_began(time);
            }
            self.swipe_moved(time, along, SCROLL_DISTANCE);
            return true;
        }
        let step = self.workspaces.scroll.step(&frame);
        if step != 0 {
            self.step_workspace(step);
        }
        true
    }

    pub(crate) fn step_workspace(&mut self, steps: i32) {
        let last = self.workspaces.ids.len() as i32 - 1;
        let index = (self.workspaces.active_index() as i32 + steps).clamp(0, last);
        self.switch_workspace(index as usize, true);
    }

    fn super_held(&self) -> bool {
        self.shortcuts
            .symbols
            .as_ref()
            .is_some_and(|symbols| symbols.modifiers(self.seat.modifiers) & SUPER != 0)
    }
}
