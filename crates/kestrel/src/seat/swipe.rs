use kestrel_protocols::swipes::server::kestrel_swipe_v1::KestrelSwipeV1;

use crate::backend::Gesture;
use crate::state::State;

const UNITS_PER_MM: f64 = 1000.0 / 25.4;
const FALLBACK_MM: (f64, f64) = (105.0, 70.0);
const SHARE: f64 = 2.0 / 3.0;
const DIRECTION_LOCK: f64 = 10.0;
const HISTORY_MS: u32 = 150;

pub(crate) struct ShellSwipe {
    pub(crate) resource: KestrelSwipeV1,
    pub(crate) fingers: u32,
    pub(crate) vertical: bool,
}

pub(crate) enum Recognizing {
    Choosing {
        fingers: u32,
        size: (f64, f64),
        raw: (f64, f64),
        moved: (f64, f64),
    },
    Taken(Taken),
}

pub(crate) struct Taken {
    resource: KestrelSwipeV1,
    vertical: bool,
    distance: f64,
    progress: f64,
    history: Vec<(u32, f64)>,
    heading: f64,
}

impl Taken {
    fn step(&mut self, time: u32, raw: (f64, f64)) {
        let step = if self.vertical { raw.1 } else { raw.0 } / self.distance;
        let since = time.saturating_sub(HISTORY_MS);
        self.history.retain(|&(at, _)| at >= since);
        if step * self.heading < 0.0 {
            let last = self.history.last().map_or(time, |&(at, _)| at);
            self.history = vec![(last, 0.0)];
        }
        if step != 0.0 {
            self.heading = step.signum();
        }
        self.history.push((time, step));
        self.progress += step;
        self.resource.update(time, self.progress);
    }

    fn velocity(&self) -> f64 {
        let (Some(&(first, _)), Some(&(last, _))) = (self.history.first(), self.history.last())
        else {
            return 0.0;
        };
        if last == first {
            return 0.0;
        }
        let travelled: f64 = self.history[1..].iter().map(|&(_, step)| step).sum();
        travelled * 1000.0 / f64::from(last - first)
    }

    fn finish(self, time: u32, cancelled: bool) {
        if cancelled {
            self.resource.cancel(time);
        } else {
            self.resource.end(time, self.progress, self.velocity());
        }
    }
}

impl State {
    pub(super) fn shell_swipe_begins(&mut self, fingers: u32, size: Option<(f64, f64)>) -> bool {
        if self.lock.locked {
            return false;
        }
        let gestures = &mut self.seat.gestures;
        if !gestures.shell.iter().any(|swipe| swipe.fingers == fingers) {
            return false;
        }
        gestures.recognizing = Some(Recognizing::Choosing {
            fingers,
            size: size.unwrap_or(FALLBACK_MM),
            raw: (0.0, 0.0),
            moved: (0.0, 0.0),
        });
        true
    }

    pub(super) fn shell_swipe_moves(
        &mut self,
        time: u32,
        moved: (f64, f64),
        raw: (f64, f64),
    ) -> bool {
        let gestures = &mut self.seat.gestures;
        match &mut gestures.recognizing {
            None => false,
            Some(Recognizing::Taken(taken)) => {
                taken.step(time, raw);
                true
            }
            Some(Recognizing::Choosing {
                fingers,
                size,
                raw: travelled,
                moved: total,
            }) => {
                *travelled = (travelled.0 + raw.0, travelled.1 + raw.1);
                *total = (total.0 + moved.0, total.1 + moved.1);
                if travelled.0.hypot(travelled.1) < DIRECTION_LOCK {
                    return true;
                }
                let (fingers, size, travelled, total) = (*fingers, *size, *travelled, *total);
                let vertical = travelled.1.abs() > travelled.0.abs();
                let held = gestures
                    .shell
                    .iter()
                    .find(|swipe| swipe.fingers == fingers && swipe.vertical == vertical);
                let Some(held) = held else {
                    gestures.recognizing = None;
                    self.begin_client_gesture(Gesture::Swipe, time, fingers);
                    self.update_client_swipe(time, total);
                    return true;
                };
                held.resource.begin(time);
                let mut taken = Taken {
                    resource: held.resource.clone(),
                    vertical,
                    distance: if vertical { size.1 } else { size.0 } * UNITS_PER_MM * SHARE,
                    progress: 0.0,
                    history: vec![(time, 0.0)],
                    heading: 0.0,
                };
                taken.step(time, travelled);
                gestures.recognizing = Some(Recognizing::Taken(taken));
                true
            }
        }
    }

    pub(super) fn shell_swipe_ends(&mut self, time: u32, cancelled: bool) -> bool {
        match self.seat.gestures.recognizing.take() {
            None => false,
            Some(Recognizing::Taken(taken)) => {
                taken.finish(time, cancelled);
                true
            }
            Some(Recognizing::Choosing { .. }) => true,
        }
    }

    pub(crate) fn forget_shell_swipe(&mut self, resource: &KestrelSwipeV1) {
        let gestures = &mut self.seat.gestures;
        gestures.shell.retain(|swipe| swipe.resource != *resource);
        if matches!(&gestures.recognizing, Some(Recognizing::Taken(taken)) if taken.resource == *resource)
        {
            gestures.recognizing = None;
        }
    }
}
