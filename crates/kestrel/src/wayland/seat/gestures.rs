use wayland_protocols::wp::pointer_gestures::zv1::server::{
    zwp_pointer_gesture_hold_v1::{self, ZwpPointerGestureHoldV1},
    zwp_pointer_gesture_pinch_v1::{self, ZwpPointerGesturePinchV1},
    zwp_pointer_gesture_swipe_v1::{self, ZwpPointerGestureSwipeV1},
    zwp_pointer_gestures_v1::{self, ZwpPointerGesturesV1},
};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::state::State;

pub(super) fn create_global(display: &DisplayHandle) {
    display.create_global::<State, ZwpPointerGesturesV1, ()>(3, ());
}

impl GlobalDispatch<ZwpPointerGesturesV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZwpPointerGesturesV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<ZwpPointerGesturesV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZwpPointerGesturesV1,
        request: zwp_pointer_gestures_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let gestures = &mut state.seat.gestures;
        match request {
            zwp_pointer_gestures_v1::Request::GetSwipeGesture { id, pointer } => {
                let gesture = data_init.init(id, ());
                if pointer.data::<super::tandem::Agent>().is_none() {
                    gestures.swipes.push(gesture)
                }
            }
            zwp_pointer_gestures_v1::Request::GetPinchGesture { id, pointer } => {
                let gesture = data_init.init(id, ());
                if pointer.data::<super::tandem::Agent>().is_none() {
                    gestures.pinches.push(gesture)
                }
            }
            zwp_pointer_gestures_v1::Request::GetHoldGesture { id, pointer } => {
                let gesture = data_init.init(id, ());
                if pointer.data::<super::tandem::Agent>().is_none() {
                    gestures.holds.push(gesture)
                }
            }
            _ => {}
        }
    }
}

macro_rules! gesture_object {
    ($object:ty, $module:ident, $list:ident) => {
        impl Dispatch<$object, ()> for State {
            fn request(
                _: &mut Self,
                _: &Client,
                _: &$object,
                _: $module::Request,
                _: &(),
                _: &DisplayHandle,
                _: &mut DataInit<'_, Self>,
            ) {
            }

            fn destroyed(state: &mut Self, _: ClientId, gesture: &$object, _: &()) {
                state.seat.gestures.$list.retain(|known| known != gesture);
            }
        }
    };
}

gesture_object!(
    ZwpPointerGestureSwipeV1,
    zwp_pointer_gesture_swipe_v1,
    swipes
);
gesture_object!(
    ZwpPointerGesturePinchV1,
    zwp_pointer_gesture_pinch_v1,
    pinches
);
gesture_object!(ZwpPointerGestureHoldV1, zwp_pointer_gesture_hold_v1, holds);
