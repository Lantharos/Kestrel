use input::event::gesture::{
    GestureEndEvent, GestureEventCoordinates, GestureEventTrait, GestureHoldEvent,
    GesturePinchEvent, GesturePinchEventTrait, GestureSwipeEvent,
};
use input::event::touch::{TouchEventPosition, TouchEventSlot, TouchEventTrait};
use input::event::{EventTrait, GestureEvent as LibinputGesture, TouchEvent as LibinputTouch};

use super::tablet::id_of;
use crate::backend::{Event, Gesture, GestureEvent, TouchEvent};

pub(super) struct Touched {
    pub(super) device: u64,
    pub(super) micros: u64,
    pub(super) event: TouchEvent,
}

pub(super) fn translate_touch(event: LibinputTouch) -> Option<Touched> {
    let slot = |event: &dyn TouchEventSlot| event.seat_slot() as i32;
    let device = id_of(&event.device());
    let micros = event.time_usec();
    let event = match event {
        LibinputTouch::Down(down) => TouchEvent::Down {
            device,
            time: down.time(),
            slot: slot(&down),
            x: down.x_transformed(1),
            y: down.y_transformed(1),
        },
        LibinputTouch::Motion(motion) => TouchEvent::Motion {
            device,
            time: motion.time(),
            slot: slot(&motion),
            x: motion.x_transformed(1),
            y: motion.y_transformed(1),
        },
        LibinputTouch::Up(up) => TouchEvent::Up {
            time: up.time(),
            slot: slot(&up),
        },
        LibinputTouch::Cancel(_) => TouchEvent::Cancel,
        LibinputTouch::Frame(_) => TouchEvent::Frame,
        _ => return None,
    };
    Some(Touched {
        device,
        micros,
        event,
    })
}

pub(super) fn translate_gesture(event: LibinputGesture, events: &mut Vec<Event>) {
    let begin = |gesture, event: &dyn GestureEventTrait, size| GestureEvent::Begin {
        gesture,
        time: event.time(),
        fingers: event.finger_count() as u32,
        size,
    };
    let end = |gesture, time, cancelled| GestureEvent::End {
        gesture,
        time,
        cancelled,
    };
    events.push(Event::Gesture(match event {
        LibinputGesture::Swipe(GestureSwipeEvent::Begin(event)) => {
            begin(Gesture::Swipe, &event, event.device().size())
        }
        LibinputGesture::Swipe(GestureSwipeEvent::Update(event)) => GestureEvent::Swipe {
            time: event.time(),
            dx: event.dx(),
            dy: event.dy(),
            raw: (event.dx_unaccelerated(), event.dy_unaccelerated()),
        },
        LibinputGesture::Swipe(GestureSwipeEvent::End(event)) => {
            end(Gesture::Swipe, event.time(), event.cancelled())
        }
        LibinputGesture::Pinch(GesturePinchEvent::Begin(event)) => {
            begin(Gesture::Pinch, &event, None)
        }
        LibinputGesture::Pinch(GesturePinchEvent::Update(event)) => GestureEvent::Pinch {
            time: event.time(),
            dx: event.dx(),
            dy: event.dy(),
            scale: event.scale(),
            rotation: event.angle_delta(),
        },
        LibinputGesture::Pinch(GesturePinchEvent::End(event)) => {
            end(Gesture::Pinch, event.time(), event.cancelled())
        }
        LibinputGesture::Hold(GestureHoldEvent::Begin(event)) => begin(Gesture::Hold, &event, None),
        LibinputGesture::Hold(GestureHoldEvent::End(event)) => {
            end(Gesture::Hold, event.time(), event.cancelled())
        }
        _ => return,
    }));
}
