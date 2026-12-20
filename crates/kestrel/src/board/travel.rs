use super::{Canvas, KestrelWorkspaceManagerV1};
use crate::{motion::curve, settings::Animations, state::State};
use std::time::Instant;

pub(super) struct Travel {
    owner: Option<KestrelWorkspaceManagerV1>,
    workspace: u64,
    from: f32,
    to: Option<bool>,
    start: Instant,
}

impl State {
    pub(super) fn restore_preview(&mut self) {
        if let Some((workspace, saved)) = self.boards.preview.take() {
            self.boards.spaces.insert(workspace, saved);
        }
    }

    pub(crate) fn stop_tracking_board(&mut self, manager: &KestrelWorkspaceManagerV1) {
        if self.boards.travel.as_ref().and_then(|t| t.owner.as_ref()) == Some(manager) {
            self.boards.travel = None;
            self.damaged = true;
        }
    }

    pub(crate) fn track_board(&mut self, position: f64, owner: Option<KestrelWorkspaceManagerV1>) {
        if !self.boards.enabled || self.lock.locked || crate::confinement::kiosk() {
            return;
        }
        let workspace = self.workspaces.active;
        let progress = position.clamp(0., 1.) as f32;
        self.boards.progress = progress;
        self.boards.travel = Some(Travel {
            workspace,
            owner,
            from: progress,
            to: None,
            start: Instant::now(),
        });
        if self
            .boards
            .preview
            .as_ref()
            .is_some_and(|(id, _)| *id != workspace)
        {
            self.restore_preview();
        }
        let canvas = self.boards.spaces.entry(workspace).or_default();
        if !canvas.shown && self.boards.preview.is_none() {
            self.boards.preview = Some((workspace, canvas.clone()));
        }
        self.damaged = true;
    }

    pub(crate) fn set_board(&mut self, shown: bool) {
        if self.lock.locked || crate::confinement::kiosk() || shown && !self.boards.enabled {
            return;
        }
        let workspace = self.workspaces.active;
        let current = self.boards.spaces.get(&workspace).is_some_and(|c| c.shown);
        if self.boards.travel.is_none() && current == shown {
            return;
        }
        let from = if self
            .boards
            .travel
            .as_ref()
            .is_some_and(|t| t.workspace == workspace)
        {
            self.boards.progress
        } else {
            u8::from(current) as f32
        };
        if shown && !current {
            self.restore_preview();
            self.commit_board(true)
        }
        self.boards.travel = Some(Travel {
            workspace,
            from,
            owner: None,
            to: Some(shown),
            start: Instant::now(),
        });
        self.damaged = true;
    }

    pub(super) fn advance_board(&mut self) {
        let Some(travel) = &self.boards.travel else {
            return;
        };
        if travel.workspace != self.workspaces.active || self.lock.locked || !self.boards.enabled {
            self.boards.travel = None;
            return;
        }
        let Some(to) = travel.to else {
            self.boards.progress = travel.from;
            return;
        };
        let target = u8::from(to) as f32;
        let t = curve::fade(
            travel.start.elapsed().as_secs_f32(),
            curve::STANDARD * (target - travel.from).abs().max(0.15),
        );
        if self.animations != Animations::Full || curve::settled(t) || target == travel.from {
            self.boards.travel = None;
            self.boards.progress = target;
            if !to {
                self.commit_board(false)
            }
        } else {
            self.boards.progress = travel.from + (target - travel.from) * t;
            self.boards.moving = true;
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Velocity {
    at: Option<u32>,
    dx: f32,
    dy: f32,
}

impl Velocity {
    pub(super) fn record(&mut self, time: u32, dx: f64, dy: f64) {
        let Some(last) = self.at.replace(time) else {
            return;
        };
        let dt = time.wrapping_sub(last) as f32;
        if dt > 100. {
            self.dx = 0.;
            self.dy = 0.;
            return;
        }
        if dt > 0. {
            self.dx = 0.7 * self.dx + 0.3 * dx as f32 / dt;
            self.dy = 0.7 * self.dy + 0.3 * dy as f32 / dt;
        }
    }
}

#[derive(Clone)]
pub(super) struct Coast {
    last: Instant,
    velocity: Velocity,
}

impl Canvas {
    pub(super) fn drift(&mut self) {
        let Some(coast) = &mut self.coast else { return };
        let now = Instant::now();
        let dt = now.duration_since(coast.last).as_secs_f32() * 1000.;
        coast.last = now;
        let decay = (-dt / 325.).exp();
        let distance = 325. * (1. - decay);
        let v = &mut coast.velocity;
        self.view.x += v.dx * distance;
        self.view.y += v.dy * distance;
        v.dx *= decay;
        v.dy *= decay;
        if v.dx.hypot(v.dy) < 0.02 {
            self.coast = None
        }
    }
}

impl State {
    pub(super) fn sample_pan(&mut self, time: u32, dx: f64, dy: f64) {
        self.boards.velocity.record(time, dx, dy);
        self.board_pan(dx, dy);
    }
    pub(super) fn coast(&mut self, time: u32) {
        let velocity = std::mem::take(&mut self.boards.velocity);
        if self.animations != Animations::Full
            || velocity.at.is_none_or(|t| time.wrapping_sub(t) > 80)
            || velocity.dx.hypot(velocity.dy) < 0.08
        {
            return;
        }
        if let Some(c) = self.boards.spaces.get_mut(&self.workspaces.active) {
            c.coast = Some(Coast {
                last: Instant::now(),
                velocity,
            });
            self.damaged = true;
        }
    }
}
