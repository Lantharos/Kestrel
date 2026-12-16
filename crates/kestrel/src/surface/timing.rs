use std::time::Duration;

use wayland_protocols::wp::presentation_time::server::wp_presentation_feedback::{
    Kind, WpPresentationFeedback,
};
use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use crate::state::State;

#[derive(Default)]
pub(crate) struct PendingTiming {
    pub(crate) feedbacks: Vec<WpPresentationFeedback>,
    pub(crate) barrier: bool,
    pub(crate) wait: bool,
    pub(crate) target: Option<Duration>,
}

impl PendingTiming {
    pub(crate) fn merge(&mut self, newer: PendingTiming) {
        self.feedbacks.extend(newer.feedbacks);
        self.barrier |= newer.barrier;
        self.wait |= newer.wait;
        if newer.target.is_some() {
            self.target = newer.target;
        }
    }
}

#[derive(Default)]
pub(crate) struct Timing {
    feedbacks: Vec<WpPresentationFeedback>,
    pub(crate) barrier: bool,
    pub(crate) fifo: bool,
    pub(crate) timer: bool,
}

impl Timing {
    pub(crate) fn apply(&mut self, pending: PendingTiming, replaced: bool) {
        if replaced {
            self.discard();
        }
        self.feedbacks.extend(pending.feedbacks);
        self.barrier |= pending.barrier;
    }

    pub(crate) fn discard(&mut self) {
        for feedback in self.feedbacks.drain(..) {
            feedback.discarded();
        }
    }
}

pub(crate) struct Shown {
    pub(crate) time: Duration,
    pub(crate) sequence: u64,
    pub(crate) hardware: bool,
    pub(crate) zero_copy: bool,
}

impl State {
    pub(crate) fn queue_presentation(&mut self, output: usize) {
        let key = self.outputs[output].key();
        self.health.dispatched(key);
        let shown: Vec<ObjectId> = self
            .scene
            .elements
            .iter()
            .filter(|element| self.shown_on(&element.surface, key))
            .map(|element| element.surface.clone())
            .collect();
        for id in shown {
            if let Some(surface) = self.surfaces.get_mut(&id) {
                self.outputs[output]
                    .presenting
                    .append(&mut surface.timing.feedbacks);
            }
        }
    }

    pub(crate) fn presented(&mut self, output: u32, shown: Shown) {
        let Some(output) = self.outputs.iter_mut().find(|known| known.key() == output) else {
            return;
        };
        let refresh = 1_000_000_000_000 / u64::from(output.info.refresh.max(1));
        let mut flags = if shown.hardware {
            Kind::Vsync | Kind::HwClock | Kind::HwCompletion
        } else {
            Kind::empty()
        };
        if shown.zero_copy {
            flags |= Kind::ZeroCopy;
        }
        let seconds = shown.time.as_secs();
        for feedback in output.presenting.drain(..) {
            for resource in output
                .resources
                .iter()
                .filter(|resource| resource.id().same_client_as(&feedback.id()))
            {
                feedback.sync_output(resource);
            }
            feedback.presented(
                (seconds >> 32) as u32,
                seconds as u32,
                shown.time.subsec_nanos(),
                refresh as u32,
                (shown.sequence >> 32) as u32,
                shown.sequence as u32,
                flags,
            );
        }
    }

    pub(crate) fn release_timed(&mut self, output: u32, time: Duration) {
        let Some(refresh) = self
            .outputs
            .iter()
            .find(|known| known.key() == output)
            .map(|known| {
                Duration::from_nanos(1_000_000_000_000 / u64::from(known.info.refresh.max(1)))
            })
        else {
            return;
        };
        let latest = time + refresh;
        let due: Vec<ObjectId> = self
            .surfaces
            .iter()
            .filter(|(id, surface)| {
                surface
                    .queue
                    .front()
                    .and_then(|queued| queued.target())
                    .is_some_and(|target| target <= latest)
                    && self.shown_on(id, output)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in due {
            if let Some(queued) = self
                .surfaces
                .get_mut(&id)
                .and_then(|surface| surface.queue.front_mut())
            {
                queued.reach_target();
            }
            self.drain(&id);
        }
    }

    pub(crate) fn release_barriers(&mut self, output: u32) {
        let waiting: Vec<ObjectId> = self
            .surfaces
            .iter()
            .filter(|(id, surface)| surface.timing.barrier && self.shown_on(id, output))
            .map(|(id, _)| id.clone())
            .collect();
        for id in waiting {
            if let Some(surface) = self.surfaces.get_mut(&id) {
                surface.timing.barrier = false;
            }
            self.drain(&id);
        }
    }
}
