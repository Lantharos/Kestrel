use wayland_protocols::wp::pointer_gestures::zv1::server::{
    zwp_pointer_gesture_hold_v1::ZwpPointerGestureHoldV1,
    zwp_pointer_gesture_pinch_v1::ZwpPointerGesturePinchV1,
    zwp_pointer_gesture_swipe_v1::ZwpPointerGestureSwipeV1,
};
use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use crate::backend::{Gesture, GestureEvent};
use crate::state::State;

#[derive(Default)]
pub(crate) struct Gestures {
    pub(crate) swipes: Vec<ZwpPointerGestureSwipeV1>,
    pub(crate) pinches: Vec<ZwpPointerGesturePinchV1>,
    pub(crate) holds: Vec<ZwpPointerGestureHoldV1>,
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
        match event {
            GestureEvent::Begin {
                gesture,
                time,
                fingers,
            } => {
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
            GestureEvent::Swipe { time, dx, dy } => {
                let gestures = &self.seat.gestures;
                if let Some((Gesture::Swipe, focus)) = &gestures.active {
                    of(&gestures.swipes, focus).for_each(|swipe| swipe.update(time, dx, dy));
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

    pub(crate) fn cancel_gesture(&mut self) {
        if let Some((gesture, _)) = self.seat.gestures.active {
            self.gesture(GestureEvent::End {
                gesture,
                time: self.now(),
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
