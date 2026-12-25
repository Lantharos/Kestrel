use crate::settings::Animations;
use std::time::Instant;

use wayland_server::backend::ObjectId;

use crate::motion::channel::Channel;
use crate::motion::curve;
use crate::state::State;

pub(crate) const DIMMED: f32 = 0.3;

pub(crate) struct Dim {
    dimmed: bool,
    channel: Channel,
}

impl State {
    pub(crate) fn dim_parent_of(&mut self, child: &ObjectId) {
        let Some(parent) = self
            .windows
            .window(child)
            .and_then(|window| window.parent.clone())
        else {
            return;
        };
        self.dim_behind_dialogs(&parent);
    }

    pub(crate) fn dim_behind_dialogs(&mut self, parent: &ObjectId) {
        let dimmed = self.attach_modal_dialogs
            && self.windows.stack.iter().any(|window| {
                window.mapped && window.modal && window.parent.as_ref() == Some(parent)
            });
        let now = Instant::now();
        let current = self.motions.dims.get(parent);
        if current.is_some_and(|dim| dim.dimmed == dimmed) || current.is_none() && !dimmed {
            return;
        }
        let from = current.map_or(0.0, |dim| dim.channel.value(now));
        let to = if dimmed { DIMMED } else { 0.0 };
        let seconds = if dimmed { curve::LONG } else { curve::STANDARD };
        let channel = if self.animations == Animations::Off {
            Channel::Still(to)
        } else {
            Channel::tween(from, to, seconds, curve::GENTLE, now)
        };
        self.motions
            .dims
            .insert(parent.clone(), Dim { dimmed, channel });
        self.damaged = true;
    }

    pub(crate) fn dim_of(&self, window: &ObjectId) -> f32 {
        let frozen = match self.windows.window(window) {
            Some(window) if window.alive.frozen => DIMMED,
            _ => 0.0,
        };
        let dimmed = match (self.motions.dims.get(window), self.motions.now) {
            (Some(dim), Some(now)) => dim.channel.value(now),
            _ => 0.0,
        };
        frozen.max(dimmed)
    }

    pub(super) fn advance_dims(&mut self, now: Instant) {
        self.motions
            .dims
            .retain(|_, dim| dim.dimmed || !dim.channel.done(now));
    }

    pub(crate) fn dims_moving(&self, now: Instant) -> bool {
        self.motions.dims.values().any(|dim| !dim.channel.done(now))
    }
}
