use crate::settings::Animations;
pub(crate) mod channel;
pub(crate) mod curve;
mod dim;
mod ghost;
mod lift;
mod morph;
mod peek;
pub(crate) mod spring;
mod transform;
pub(crate) mod window;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use wayland_server::backend::ObjectId;

pub(crate) use ghost::Ghost;
pub(crate) use morph::Morph;
pub(crate) use peek::{Peek, Peeking};
pub(crate) use transform::Pose;
pub(crate) use window::Animation;

use crate::rect::Rect;
use crate::scene::Motion;

use crate::state::State;

const ICON_WAIT: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Kind {
    Open,
    Minimize,
    Restore,
    Slide(i32),
}

struct Opening {
    since: Instant,
    dialog: bool,
}

#[derive(Default)]
pub(crate) struct Motions {
    pub(crate) windows: HashMap<ObjectId, Animation>,
    pub(crate) ghosts: Vec<Ghost>,
    pub(crate) peek: Option<Peek>,
    pub(crate) morphs: HashMap<ObjectId, Morph>,
    pub(crate) dims: HashMap<ObjectId, dim::Dim>,
    pub(crate) lifts: HashMap<ObjectId, lift::DragLift>,
    opening: HashMap<ObjectId, Opening>,
    pub(crate) now: Option<Instant>,
}

impl Motions {
    pub(crate) fn still(&self) -> bool {
        self.windows.is_empty()
            && self.ghosts.is_empty()
            && self.peek.is_none()
            && self.morphs.is_empty()
    }
}

impl State {
    pub(crate) fn animate(&mut self, id: &ObjectId, kind: Kind) {
        let now = Instant::now();
        self.damaged = true;
        if self.animations == Animations::Off {
            self.motions.windows.remove(id);
            self.motions.opening.remove(id);
            return;
        }
        let Some(frame) = self.window_frame(id) else {
            return;
        };
        let running = self
            .motions
            .windows
            .get(id)
            .map(|animation| animation.pose(frame, now));
        let moves = self.animations == Animations::Full;
        let animation = match kind {
            Kind::Open => {
                let dialog = self.opens_as_dialog(id);
                self.motions.windows.remove(id);
                self.motions
                    .opening
                    .insert(id.clone(), Opening { since: now, dialog });
                self.start_opening(id, now);
                return;
            }
            Kind::Minimize => {
                let target = self.minimize_target(id).filter(|_| moves);
                window::minimize(frame, target, running.unwrap_or_else(Pose::identity), now)
            }
            Kind::Restore => {
                let target = self.minimize_target(id).filter(|_| moves);
                window::restore(frame, target, running, now)
            }
            Kind::Slide(by) => {
                let from = running.unwrap_or_else(Pose::identity);
                window::glide(frame, from.moved((0.0, -(by as f32))), now)
            }
        };
        self.motions.windows.insert(id.clone(), animation);
    }

    fn start_opening(&mut self, id: &ObjectId, now: Instant) {
        let Some(opening) = self.motions.opening.get(id) else {
            return;
        };
        let icon = self.open_origin(id);
        let waited = now.saturating_duration_since(opening.since) >= ICON_WAIT;
        if icon.is_none() && self.awaits_icon(id) && !waited {
            return;
        }
        let dialog = opening.dialog;
        self.motions.opening.remove(id);
        let Some(frame) = self.window_frame(id) else {
            return;
        };
        let animation = window::open(
            frame,
            dialog,
            icon,
            self.animations == Animations::Full,
            now,
        );
        self.motions.windows.insert(id.clone(), animation);
        self.damaged = true;
    }

    pub(crate) fn icon_placed(&mut self, id: &ObjectId) {
        if self.motions.opening.contains_key(id) {
            self.start_opening(id, Instant::now());
        }
    }

    pub(crate) fn awaits_opening(&self, id: &ObjectId) -> bool {
        self.motions.opening.contains_key(id)
    }

    pub(crate) fn forget_motions(&mut self, id: &ObjectId) {
        self.motions.windows.remove(id);
        self.motions.opening.remove(id);
        self.motions.dims.remove(id);
        self.motions.lifts.remove(id);
        if let Some(morph) = self.motions.morphs.remove(id) {
            morph.forget(&mut self.renderer);
        }
    }

    pub(crate) fn animating(&self) -> bool {
        self.annotation.moving
            || self.boards.moving
            || !self.motions.windows.is_empty()
            || !self.motions.ghosts.is_empty()
            || !self.motions.opening.is_empty()
            || !self.motions.morphs.is_empty()
            || self.turning().is_some()
            || self.access_animating()
            || self.tones.settling()
            || self
                .workspaces
                .slide
                .as_ref()
                .is_some_and(|slide| !slide.tracking())
            || self.motions.now.is_some_and(|now| {
                self.tile_preview.moving(now)
                    || self.flash.flashing(now)
                    || self.dims_moving(now)
                    || self.lifts_moving(now)
                    || self
                        .motions
                        .peek
                        .as_ref()
                        .is_some_and(|peek| peek.moving(now))
            })
    }

    pub(crate) fn window_motion(&self, window: &ObjectId, frame: Rect) -> Motion {
        if self.motions.opening.contains_key(window) {
            return Motion {
                opacity: 0.0,
                ..Motion::default()
            };
        }
        let Some(now) = self.motions.now else {
            return Motion::default();
        };
        let base = if let Some(morph) = self.motions.morphs.get(window) {
            morph.live_motion(frame, now)
        } else {
            match self.motions.windows.get(window) {
                Some(animation) => animation.motion(frame, now),
                None => Motion::default(),
            }
        };
        self.apply_drag_lift(window, frame, base)
    }

    pub(crate) fn shows_while_hidden(&self, window: &ObjectId) -> bool {
        self.motions
            .windows
            .get(window)
            .is_some_and(Animation::hides_after)
    }

    pub(crate) fn advance_motions(&mut self) {
        let now = Instant::now();
        self.motions.now = Some(now);
        self.tile_preview.advance(now);
        let waiting: Vec<ObjectId> = self.motions.opening.keys().cloned().collect();
        for id in waiting {
            self.start_opening(&id, now);
        }
        self.damage_transitions();
        self.flash.advance(now);
        self.advance_slide(now);
        self.motions
            .windows
            .retain(|_, animation| !animation.finished(now));
        if self
            .motions
            .peek
            .as_ref()
            .is_some_and(|peek| peek.settled(now))
        {
            self.motions.peek = None;
        }
        let (finished, running): (Vec<Ghost>, Vec<Ghost>) =
            std::mem::take(&mut self.motions.ghosts)
                .into_iter()
                .partition(|ghost| ghost.animation.finished(now));
        self.motions.ghosts = running;
        for ghost in finished {
            ghost.picture.forget(&mut self.renderer);
        }
        self.advance_morphs(now);
        self.advance_dims(now);
        self.advance_lifts(now);
    }
}
