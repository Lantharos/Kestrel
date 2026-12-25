use std::f32::consts::TAU;
use std::time::Instant;

use wayland_server::backend::ObjectId;

use crate::settings::Animations;
use crate::state::State;
use crate::windows::Window;

const SNAPPY_SECONDS: f32 = 0.25;
const FRAME_SECONDS: f32 = 1.0 / 60.0;

#[derive(Clone, Copy)]
struct Spring {
    target: f32,
    offset: f32,
    velocity: f32,
    started: Instant,
}

impl Spring {
    fn at(self, now: Instant) -> (f32, f32) {
        let omega = TAU / SNAPPY_SECONDS;
        let t = now.saturating_duration_since(self.started).as_secs_f32();
        let b = self.velocity + omega * self.offset;
        let decay = (-omega * t).exp();
        (
            self.target + (self.offset + b * t) * decay,
            (b - omega * (self.offset + b * t)) * decay,
        )
    }
}

pub(crate) struct Slide {
    pub(crate) position: f32,
    spring: Option<Spring>,
    epsilon: f32,
    pub(crate) fade: Option<(usize, Instant)>,
}

impl Slide {
    pub(super) fn new(position: f32, epsilon: f32) -> Self {
        Self {
            position,
            spring: None,
            epsilon,
            fade: None,
        }
    }

    pub(crate) fn velocity(&self, now: Instant) -> f32 {
        self.spring.map_or(0.0, |spring| spring.at(now).1)
    }

    pub(crate) fn tracking(&self) -> bool {
        self.spring.is_none() && self.fade.is_none()
    }

    pub(crate) fn follow(&mut self, position: f32) {
        self.spring = None;
        self.position = position;
    }

    pub(crate) fn spring_to(&mut self, target: f32, velocity: f32) {
        self.spring = Some(Spring {
            target,
            offset: self.position - target,
            velocity,
            started: Instant::now(),
        });
    }

    fn advance(&mut self, now: Instant) -> bool {
        if let Some((_, started)) = self.fade {
            return now.saturating_duration_since(started).as_secs_f32() >= FADE_SECONDS;
        }
        let Some(spring) = self.spring else {
            return false;
        };
        let (position, velocity) = spring.at(now);
        self.position = position;
        let rests = (position - spring.target).abs() < self.epsilon
            && velocity.abs() * FRAME_SECONDS < 2.0 * self.epsilon;
        if rests {
            self.position = spring.target;
        }
        rests
    }

    pub(crate) fn fading(&self, now: Instant) -> Option<(usize, f32)> {
        let (from, started) = self.fade?;
        let linear = (now.saturating_duration_since(started).as_secs_f32() / FADE_SECONDS).min(1.0);
        Some((from, 1.0 - (1.0 - (1.0 - linear).powi(3))))
    }
}

const FADE_SECONDS: f32 = 0.167;

impl State {
    pub(super) fn slide_between(&mut self, from: usize, to: usize) {
        if self.animations == Animations::Off {
            self.workspaces.slide = None;
            self.damaged = true;
            return;
        }
        if self.animations == Animations::Reduced {
            let mut slide = Slide::new(to as f32, 1.0);
            slide.fade = Some((from, Instant::now()));
            self.workspaces.slide = Some(slide);
            self.damaged = true;
            return;
        }
        let now = Instant::now();
        let (position, velocity) = match &self.workspaces.slide {
            Some(slide) if slide.fade.is_none() => (slide.position, slide.velocity(now)),
            _ => (from as f32, 0.0),
        };
        let epsilon = self.slide_epsilon();
        let slide = self
            .workspaces
            .slide
            .get_or_insert_with(|| Slide::new(position, epsilon));
        slide.fade = None;
        slide.position = position;
        slide.spring_to(to as f32, velocity);
        self.damaged = true;
    }

    pub(super) fn slide_epsilon(&self) -> f32 {
        self.main_output().map_or(0.001, |output| {
            0.5 / (output.rect().width() as f32 * output.scale as f32)
        })
    }

    pub(crate) fn advance_slide(&mut self, now: Instant) {
        let Some(slide) = &mut self.workspaces.slide else {
            return;
        };
        if slide.advance(now) {
            self.workspaces.slide = None;
            self.workspaces.moving = None;
            self.workspaces.dirty = true;
        }
    }

    pub(crate) fn slide_shift(&self, window: &Window) -> Option<f32> {
        if !window.mapped || window.hidden() || window.parked {
            return None;
        }
        let Some(slide) = &self.workspaces.slide else {
            return (!window.away).then_some(0.0);
        };
        if self.slides_still(window) {
            return Some(0.0);
        }
        let index = self.workspaces.index_of(window.workspace)? as f32;
        if let Some((from, _)) = slide.fade {
            return (index == slide.position || index == from as f32).then_some(0.0);
        }
        let width = self.main_output()?.rect().width() as f32;
        Some(((index - slide.position) * width).round())
    }

    pub(crate) fn slides_still(&self, window: &Window) -> bool {
        self.everywhere(window)
            || self
                .workspaces
                .moving
                .as_ref()
                .is_some_and(|moving| self.windows.belongs_to(window, moving))
    }

    pub(crate) fn slide_opacity(&self, window: &ObjectId) -> f32 {
        let Some(window) = self.windows.window(window) else {
            return 1.0;
        };
        let Some((from, faded)) = self
            .workspaces
            .slide
            .as_ref()
            .and_then(|slide| self.motions.now.and_then(|now| slide.fading(now)))
        else {
            return 1.0;
        };
        if self.slides_still(window) {
            return 1.0;
        }
        match self.workspaces.index_of(window.workspace) {
            Some(index) if index == from => faded,
            _ => 1.0,
        }
    }
}
