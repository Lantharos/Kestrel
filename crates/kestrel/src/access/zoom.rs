use std::time::{Duration, Instant};

use crate::motion::curve::GENTLE;
use crate::rect::Rect;
use crate::settings::{Magnifier, Tracking};

const EASE: Duration = Duration::from_millis(83);
const POINTER_REST: Duration = Duration::from_millis(1000);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct View {
    pub(crate) factor: f64,
    pub(crate) center: (f64, f64),
    stage: Rect,
}

impl View {
    pub(crate) fn origin_for(&self, output: Rect) -> (f64, f64) {
        let (sx, sy) = stage_center(self.stage);
        (
            self.center.0 - (sx - f64::from(output.x0)) / self.factor,
            self.center.1 - (sy - f64::from(output.y0)) / self.factor,
        )
    }

    pub(crate) fn beneath(&self, output: Rect, (x, y): (f64, f64)) -> (f64, f64) {
        let origin = self.origin_for(output);
        (
            origin.0 + (x - f64::from(output.x0)) / self.factor,
            origin.1 + (y - f64::from(output.y0)) / self.factor,
        )
    }

    pub(crate) fn shows(&self, output: Rect) -> Rect {
        let (x, y) = self.origin_for(output);
        let width = f64::from(output.width()) / self.factor;
        let height = f64::from(output.height()) / self.factor;
        Rect::new(
            x.floor() as i32,
            y.floor() as i32,
            (x + width).ceil() as i32 - x.floor() as i32,
            (y + height).ceil() as i32 - y.floor() as i32,
        )
    }

    pub(crate) fn on_screen(&self, rect: Rect) -> Rect {
        let (sx, sy) = stage_center(self.stage);
        let x0 = (f64::from(rect.x0) - self.center.0) * self.factor + sx;
        let y0 = (f64::from(rect.y0) - self.center.1) * self.factor + sy;
        let x1 = (f64::from(rect.x1) - self.center.0) * self.factor + sx;
        let y1 = (f64::from(rect.y1) - self.center.1) * self.factor + sy;
        Rect {
            x0: x0.floor() as i32,
            y0: y0.floor() as i32,
            x1: x1.ceil() as i32,
            y1: y1.ceil() as i32,
        }
    }
}

struct Ease {
    from: View,
    to: View,
    started: Instant,
}

pub(crate) struct Zoom {
    pub(crate) settings: Magnifier,
    shown: Option<View>,
    ease: Option<Ease>,
    following: bool,
    rest_until: Option<Instant>,
    delayed: Option<(f64, f64)>,
}

fn stage_center(stage: Rect) -> (f64, f64) {
    (
        f64::from(stage.x0) + f64::from(stage.width()) / 2.0,
        f64::from(stage.y0) + f64::from(stage.height()) / 2.0,
    )
}

impl Zoom {
    pub(crate) fn new(settings: Magnifier) -> Self {
        Self {
            settings,
            shown: None,
            ease: None,
            following: false,
            rest_until: None,
            delayed: None,
        }
    }

    pub(crate) fn view(&self) -> Option<View> {
        self.shown
    }

    pub(crate) fn animating(&self) -> bool {
        self.ease.is_some()
    }

    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.rest_until
    }

    pub(crate) fn follow(
        &mut self,
        settings: Magnifier,
        stage: Rect,
        pointer: (f64, f64),
        now: Instant,
    ) {
        let before = self.settings;
        self.settings = settings;
        if !settings.enabled || stage.is_empty() {
            self.shown = None;
            self.following = false;
            self.ease = None;
            self.rest_until = None;
            self.delayed = None;
            return;
        }
        let Some(shown) = self.shown.filter(|shown| shown.stage == stage) else {
            let mut view = View {
                factor: settings.factor,
                center: stage_center(stage),
                stage,
            };
            view.center = self.track(view, pointer);
            self.shown = Some(clamped(view));
            return;
        };
        if before.factor != settings.factor {
            let mut target = View {
                factor: settings.factor,
                ..self.target().unwrap_or(shown)
            };
            if self.following {
                target.center = self.track(target, pointer);
            }
            self.ease_to(clamped(target), now);
        }
    }

    pub(crate) fn pointer_moved(&mut self, pointer: (f64, f64), now: Instant) -> bool {
        let Some(shown) = self.shown else {
            return false;
        };
        self.following = true;
        self.rest_until = Some(now + POINTER_REST);
        let mut view = self.target().unwrap_or(shown);
        view.center = self.track(view, pointer);
        let view = clamped(view);
        match &mut self.ease {
            Some(ease) => ease.to = view,
            None => self.shown = Some(view),
        }
        self.shown != Some(shown) || self.ease.is_some()
    }

    pub(crate) fn scroll_to(&mut self, point: (f64, f64), now: Instant) {
        if self.following {
            self.delayed = Some(point);
            return;
        }
        let Some(shown) = self.shown else {
            return;
        };
        if !shown.stage.contains(point.0, point.1) {
            return;
        }
        let target = View {
            center: point,
            ..self.target().unwrap_or(shown)
        };
        self.ease_to(clamped(target), now);
    }

    pub(crate) fn rested(&mut self, now: Instant) {
        if self.rest_until.is_none_or(|until| until > now) {
            return;
        }
        self.rest_until = None;
        self.following = false;
        if let Some(point) = self.delayed.take() {
            self.scroll_to(point, now);
        }
    }

    pub(crate) fn step(&mut self, now: Instant) {
        let Some(ease) = &self.ease else {
            return;
        };
        let progress =
            now.saturating_duration_since(ease.started).as_secs_f32() / EASE.as_secs_f32();
        let eased = f64::from(GENTLE.at(progress));
        let blend = |from: f64, to: f64| from + (to - from) * eased;
        self.shown = Some(View {
            factor: blend(ease.from.factor, ease.to.factor),
            center: (
                blend(ease.from.center.0, ease.to.center.0),
                blend(ease.from.center.1, ease.to.center.1),
            ),
            stage: ease.to.stage,
        });
        if progress >= 1.0 {
            self.shown = Some(ease.to);
            self.ease = None;
        }
    }

    fn target(&self) -> Option<View> {
        self.ease.as_ref().map(|ease| ease.to)
    }

    fn ease_to(&mut self, target: View, now: Instant) {
        let Some(from) = self.shown else {
            return;
        };
        self.ease = Some(Ease {
            from,
            to: target,
            started: now,
        });
    }

    fn track(&self, view: View, (x, y): (f64, f64)) -> (f64, f64) {
        let stage = view.stage;
        let (width, height) = (f64::from(stage.width()), f64::from(stage.height()));
        match self.settings.tracking {
            Tracking::None => view.center,
            Tracking::Centered => (x, y),
            Tracking::Push => {
                let half = (width / view.factor / 2.0, height / view.factor / 2.0);
                let push =
                    |center: f64, point: f64, half: f64| center.clamp(point - half, point + half);
                (
                    push(view.center.0, x, half.0),
                    push(view.center.1, y, half.1),
                )
            }
            Tracking::Proportional => proportional(view, (x, y)),
        }
    }

    pub(super) fn focus(&mut self, point: (f64, f64)) {
        if let Some(view) = self.target().or(self.shown) {
            self.scroll_to(proportional(view, point), Instant::now());
        }
    }
}

fn proportional(view: View, (x, y): (f64, f64)) -> (f64, f64) {
    let stage = view.stage;
    let (width, height) = (f64::from(stage.width()), f64::from(stage.height()));

    let (sx, sy) = stage_center(stage);
    let padding = width.min(height) / 5.0 / view.factor;
    let proportion = ((x - sx) / (width / 2.0), (y - sy) / (height / 2.0));
    (
        x - proportion.0 * (width / view.factor / 2.0 - padding),
        y - proportion.1 * (height / view.factor / 2.0 - padding),
    )
}

fn clamped(view: View) -> View {
    let stage = view.stage;
    let half = (
        f64::from(stage.width()) / view.factor / 2.0,
        f64::from(stage.height()) / view.factor / 2.0,
    );
    let clamp = |value: f64, start: i32, end: i32, half: f64| {
        value.clamp(f64::from(start) + half, f64::from(end) - half)
    };
    View {
        center: (
            clamp(view.center.0, stage.x0, stage.x1, half.0),
            clamp(view.center.1, stage.y0, stage.y1, half.1),
        ),
        ..view
    }
}
