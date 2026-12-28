use crate::state::State;
use crate::workspaces::Workspaces;

const HISTORY_MS: u32 = 150;
const RUBBERBAND: f32 = 0.55;
const DECELERATION: f32 = 0.997;
const FLING_VELOCITY: f32 = 0.4;

#[derive(Default)]
pub(crate) struct Swipe {
    tracked: f32,
    initial: f32,
    cancel: f32,
    history: Vec<(u32, f32)>,
    heading: f32,
}

impl Swipe {
    fn record(&mut self, time: u32, delta: f32) {
        self.trim(time);
        if delta * self.heading < 0.0 {
            let last = self.history.last().map_or(time, |&(time, _)| time);
            self.history = vec![(last, 0.0)];
        }
        if delta != 0.0 {
            self.heading = delta.signum();
        }
        self.history.push((time, delta));
    }

    fn trim(&mut self, time: u32) {
        let since = time.saturating_sub(HISTORY_MS);
        let keep = self
            .history
            .iter()
            .position(|&(at, _)| at >= since)
            .unwrap_or(self.history.len());
        self.history.drain(..keep);
    }

    fn velocity(&self) -> f32 {
        let (Some(&(first, _)), Some(&(last, _))) = (self.history.first(), self.history.last())
        else {
            return 0.0;
        };
        if self.history.len() < 2 || first == last {
            return 0.0;
        }
        let total: f32 = self.history[1..].iter().map(|&(_, delta)| delta).sum();
        total / (last - first) as f32
    }
}

fn rubberband(progress: f32, last: f32) -> f32 {
    let band =
        |overshoot: f32| overshoot.signum() * (1.0 - 1.0 / (overshoot.abs() * RUBBERBAND + 1.0));
    if progress < 0.0 {
        band(progress)
    } else if progress > last {
        last + band(progress - last)
    } else {
        progress
    }
}

fn projection(velocity: f32) -> f32 {
    velocity / 1000.0 * DECELERATION / (1.0 - DECELERATION)
}

impl Workspaces {
    pub(crate) fn pulled_past(&self) -> f32 {
        let last = (self.ids.len() - 1) as f32;
        self.slide
            .as_ref()
            .filter(|slide| slide.fade.is_none())
            .map_or(0.0, |slide| {
                slide.position - slide.position.clamp(0.0, last)
            })
    }
}

impl State {
    fn grab_slide(&mut self) -> f32 {
        self.dismiss_grabbed_popups();
        let epsilon = self.slide_epsilon();
        let active = self.workspaces.active_index() as f32;
        let position = self
            .workspaces
            .slide
            .as_ref()
            .filter(|slide| slide.fade.is_none())
            .map_or(active, |slide| slide.position);
        let mut slide = super::Slide::new(position, epsilon);
        slide.follow(position);
        self.workspaces.moving = None;
        self.workspaces.slide = Some(slide);
        self.damaged = true;
        position
    }

    pub(crate) fn slide_to(&mut self, position: f32) {
        if self.workspaces.swipe.is_some() || self.lock.locked || crate::confinement::kiosk() {
            return;
        }
        if self
            .workspaces
            .slide
            .as_ref()
            .is_none_or(|slide| !slide.tracking())
        {
            self.grab_slide();
        }
        let last = (self.workspaces.ids.len() - 1) as f32;
        if let Some(slide) = &mut self.workspaces.slide {
            slide.follow(rubberband(position, last));
            self.damaged = true;
        }
    }

    pub(crate) fn settle_slide(&mut self, index: usize, velocity: f32) {
        let Some(&target) = self.workspaces.ids.get(index) else {
            return;
        };
        if self.workspaces.swipe.is_some() {
            return;
        }
        let Some(slide) = &mut self.workspaces.slide else {
            return self.switch_workspace(index, false);
        };
        slide.spring_to(index as f32, velocity);
        self.workspaces.active = target;
        self.boards.active = false;
        self.workspaces.dirty = true;
        self.damaged = true;
    }

    pub(crate) fn swipe_began(&mut self, time: u32) {
        if self.workspaces.swipe.is_some() || self.lock.locked {
            return;
        }
        let position = self.grab_slide();
        let mut swipe = Swipe {
            tracked: position,
            initial: position,
            cancel: position.round(),
            ..Swipe::default()
        };
        swipe.record(time, 0.0);
        self.workspaces.swipe = Some(swipe);
    }

    pub(crate) fn swipe_moved(&mut self, time: u32, delta: f32, distance: f32) {
        let last = (self.workspaces.ids.len() - 1) as f32;
        let (Some(swipe), Some(slide)) = (&mut self.workspaces.swipe, &mut self.workspaces.slide)
        else {
            return;
        };
        swipe.record(time, delta);
        swipe.tracked += delta / distance;
        slide.follow(rubberband(swipe.tracked, last));
        self.damaged = true;
    }

    pub(crate) fn swipe_ended(&mut self, time: u32, distance: f32, cancelled: bool) {
        let Some(mut swipe) = self.workspaces.swipe.take() else {
            return;
        };
        let last = (self.workspaces.ids.len() - 1) as f32;
        swipe.trim(time);
        let velocity = swipe.velocity() * 1000.0 / distance;
        let end = if cancelled {
            swipe.cancel
        } else {
            let projected = (swipe.tracked + projection(velocity)).clamp(0.0, last);
            let mut index = projected.round();
            if index == swipe.initial.round() && velocity.abs() >= FLING_VELOCITY {
                index = (index + velocity.signum()).clamp(0.0, last);
            }
            index
        };
        let position = self
            .workspaces
            .slide
            .as_ref()
            .map_or(end, |slide| slide.position);
        let overshoot = position != swipe.tracked;
        let velocity = if overshoot { 0.0 } else { velocity };
        let index = end as usize;
        if let Some(&target) = self.workspaces.ids.get(index) {
            self.workspaces.active = target;
            self.boards.active = false;
        }
        if let Some(slide) = &mut self.workspaces.slide {
            slide.spring_to(end, velocity);
        }
        self.workspaces.dirty = true;
        self.damaged = true;
    }
}
