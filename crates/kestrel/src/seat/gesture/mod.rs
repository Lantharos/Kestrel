mod swipe;

use wayland_protocols::wp::pointer_gestures::zv1::server::{
    zwp_pointer_gesture_hold_v1::ZwpPointerGestureHoldV1,
    zwp_pointer_gesture_pinch_v1::ZwpPointerGesturePinchV1,
    zwp_pointer_gesture_swipe_v1::ZwpPointerGestureSwipeV1,
};
use wayland_server::Resource;
use wayland_server::backend::ObjectId;

pub(crate) use swipe::ShellSwipe;

use crate::backend::{Gesture, GestureEvent};
use crate::state::State;
use swipe::Recognizing;

#[derive(Default)]
pub(crate) struct Gestures {
    pub(crate) swipes: Vec<ZwpPointerGestureSwipeV1>,
    pub(crate) pinches: Vec<ZwpPointerGesturePinchV1>,
    pub(crate) holds: Vec<ZwpPointerGestureHoldV1>,
    pub(crate) shell: Vec<ShellSwipe>,
    recognizing: Option<Recognizing>,
    active: Option<(Gesture, ObjectId)>,
}

fn of<'a, T: Resource>(
    resources: &'a [T],
    surface: &'a ObjectId,
) -> impl Iterator<Item = &'a T> + 'a {
    resources
        .iter()
        .filter(move |resource| resource.id().same_client_as(surface))
}

impl State {
    pub(crate) fn gesture(&mut self, event: GestureEvent) {
        if self.board_gesture(&event) {
            return;
        }
        match event {
            GestureEvent::Begin {
                gesture,
                time,
                fingers,
                size,
            } => {
                if gesture == Gesture::Swipe && self.shell_swipe_begins(fingers, size) {
                    return;
                }
                self.begin_client_gesture(gesture, time, fingers);
            }
            GestureEvent::Swipe { time, dx, dy, raw } => {
                if !self.shell_swipe_moves(time, (dx, dy), raw) {
                    self.update_client_swipe(time, (dx, dy));
                }
            }
            GestureEvent::Pinch {
                time,
                dx,
                dy,
                scale,
                rotation,
            } => {
                let gestures = &self.seat.gestures;
                if let Some((Gesture::Pinch, focus)) = &gestures.active {
                    of(&gestures.pinches, focus)
                        .for_each(|pinch| pinch.update(time, dx, dy, scale, rotation));
                }
            }
            GestureEvent::End {
                gesture,
                time,
                cancelled,
            } => {
                if gesture == Gesture::Swipe && self.shell_swipe_ends(time, cancelled) {
                    return;
                }
                let Some((active, focus)) = self.seat.gestures.active.take() else {
                    return;
                };
                if active != gesture {
                    return;
                }
                let serial = self.next_serial();
                let cancelled = i32::from(cancelled);
                let gestures = &self.seat.gestures;
                match gesture {
                    Gesture::Swipe => of(&gestures.swipes, &focus)
                        .for_each(|swipe| swipe.end(serial, time, cancelled)),
                    Gesture::Pinch => of(&gestures.pinches, &focus)
                        .for_each(|pinch| pinch.end(serial, time, cancelled)),
                    Gesture::Hold => of(&gestures.holds, &focus)
                        .for_each(|hold| hold.end(serial, time, cancelled)),
                }
            }
        }
    }

    pub(super) fn begin_client_gesture(&mut self, gesture: Gesture, time: u32, fingers: u32) {
        let Some(focus) = self.seat.pointer_focus.clone() else {
            return;
        };
        let Some(surface) = self
            .surfaces
            .get(&focus)
            .map(|known| known.resource.clone())
        else {
            return;
        };
        let serial = self.next_serial();
        let gestures = &self.seat.gestures;
        match gesture {
            Gesture::Swipe => of(&gestures.swipes, &focus)
                .for_each(|swipe| swipe.begin(serial, time, &surface, fingers)),
            Gesture::Pinch => of(&gestures.pinches, &focus)
                .for_each(|pinch| pinch.begin(serial, time, &surface, fingers)),
            Gesture::Hold => of(&gestures.holds, &focus)
                .for_each(|hold| hold.begin(serial, time, &surface, fingers)),
        }
        self.seat.gestures.active = Some((gesture, focus));
    }

    pub(super) fn update_client_swipe(&self, time: u32, (dx, dy): (f64, f64)) {
        let gestures = &self.seat.gestures;
        if let Some((Gesture::Swipe, focus)) = &gestures.active {
            of(&gestures.swipes, focus).for_each(|swipe| swipe.update(time, dx, dy));
        }
    }

    pub(crate) fn cancel_gesture(&mut self) {
        let time = self.now();
        if self.shell_swipe_ends(time, true) {
            return;
        }
        if let Some((gesture, _)) = self.seat.gestures.active {
            self.gesture(GestureEvent::End {
                gesture,
                time,
                cancelled: true,
            });
        }
    }

    pub(crate) fn gesture_forget(&mut self, surface: &ObjectId) {
        let gestures = &mut self.seat.gestures;
        if gestures
            .active
            .as_ref()
            .is_some_and(|(_, focus)| focus == surface)
        {
            gestures.active = None;
        }
    }
}
