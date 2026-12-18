use crate::render::TextureId;
use crate::state::State;
use std::time::{Duration, Instant};

mod countdown;

const PRIMARY: u32 = 272;
const SECONDARY: u32 = 273;
const SETTLE: Duration = Duration::from_millis(100);
const STEP: Duration = Duration::from_millis(16);
type Point = (f64, f64);

#[derive(Default)]
pub(super) struct Clicks {
    waiting: Option<Countdown>,
    latched: Option<Point>,
    texture: Option<TextureId>,
    ignore_release: bool,
}

struct Countdown {
    at: Point,
    start: Instant,
    end: Instant,
    held: Option<u32>,
    next: Option<Instant>,
}

impl Clicks {
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.waiting.as_ref()?.next
    }
}

fn near((x, y): Point, (cx, cy): Point, threshold: f64) -> bool {
    (x - cx).powi(2) + (y - cy).powi(2) <= threshold * threshold
}

impl State {
    pub(super) fn reset_clicks(&mut self) {
        self.cancel_click();
        self.access.clicks.latched = None;
        let settings = self.access.settings.clicks;
        if settings.dwell.is_none()
            && settings.secondary.is_none()
            && let Some(texture) = self.access.clicks.texture.take()
        {
            self.renderer.textures.remove(texture);
        }
    }

    pub(crate) fn cancel_click(&mut self) {
        if let Some(pending) = self.access.clicks.waiting.take() {
            self.access.clicks.ignore_release |= pending.held.is_some();
            self.access.clicks.latched = Some(self.seat.position);
            self.damaged |= pending.start <= Instant::now();
            self.rearm_access();
        }
    }

    fn countdown(&mut self, delay: Duration, held: Option<u32>) {
        let start = Instant::now()
            + if held.is_some() {
                Duration::ZERO
            } else {
                SETTLE
            };
        self.access.clicks.waiting = Some(Countdown {
            at: self.seat.position,
            start,
            end: start + delay,
            held,
            next: Some(start),
        });
        self.rearm_access();
    }

    pub(crate) fn hover_click(&mut self) {
        let settings = self.access.settings.clicks;
        let Some(delay) = settings.dwell else { return };
        let clicks = &mut self.access.clicks;
        if self.seat.buttons != 0
            || clicks.ignore_release
            || clicks.waiting.as_ref().is_some_and(|c| c.held.is_some())
        {
            return;
        }
        let at = self.seat.position;
        if clicks
            .latched
            .is_some_and(|p| near(p, at, settings.threshold))
            || clicks
                .waiting
                .as_ref()
                .is_some_and(|c| near(c.at, at, settings.threshold))
        {
            return;
        }
        self.cancel_click();
        self.access.clicks.latched = None;
        if self.seat.pointer_focus.is_some()
            && !self.pointer_constrained()
            && !self.dragging()
            && self.windows.grab.is_none()
        {
            self.countdown(delay, None);
        }
    }

    pub(crate) fn move_held_click(&mut self, position: Point) {
        if let Some(wait) = &self.access.clicks.waiting
            && let Some(time) = wait.held
            && !near(wait.at, position, self.access.settings.clicks.threshold)
        {
            self.access.clicks.waiting = None;
            self.rearm_access();
            self.damaged = true;
            self.pointer_button(time, PRIMARY, true);
            self.pointer_frame();
        }
    }

    pub(crate) fn access_pointer_button(&mut self, time: u32, button: u32, pressed: bool) {
        let settings = self.access.settings.clicks;
        if button == PRIMARY && !pressed && std::mem::take(&mut self.access.clicks.ignore_release) {
            return;
        }
        if let Some(wait) = self.access.clicks.waiting.take() {
            self.damaged |= wait.start <= Instant::now();
            self.rearm_access();
            if let Some(down) = wait.held {
                if button == PRIMARY && !pressed && Instant::now() >= wait.end {
                    self.access.clicks.latched = Some(self.seat.position);
                    self.click(time, SECONDARY);
                    return;
                }
                self.pointer_button(down, PRIMARY, true);
                self.pointer_frame();
            }
        }
        if settings.dwell.is_some() {
            self.access.clicks.latched = Some(self.seat.position);
        }
        if pressed
            && button == PRIMARY
            && let Some(delay) = settings.secondary
            && self.seat.buttons == 0
            && !self.dragging()
            && self.windows.grab.is_none()
            && self.seat.edge.is_none()
            && self.seat.pointer_focus.is_some()
            && !self.pointer_constrained()
        {
            self.corners.cancel();
            self.access.clicks.ignore_release = false;
            self.countdown(delay, Some(time));
            return;
        }
        self.pointer_button(time, button, pressed);
    }

    fn click(&mut self, time: u32, button: u32) {
        for down in [true, false] {
            self.pointer_button(time, button, down);
            self.pointer_frame();
        }
    }

    pub(super) fn advance_click(&mut self) {
        let Some(wait) = self.access.clicks.waiting.as_mut() else {
            return;
        };
        let now = Instant::now();
        if wait.next.is_none_or(|next| next > now) {
            return;
        }
        self.damaged = true;
        if now < wait.end {
            wait.next = Some((now + STEP).min(wait.end));
        } else if wait.held.is_some() {
            wait.next = None;
        } else {
            self.access.clicks.waiting = None;
            self.access.clicks.latched = Some(self.seat.position);
            if self.seat.buttons == 0 && !self.pointer_constrained() && !self.dragging() {
                self.click(self.now(), PRIMARY);
            }
        }
    }
}
