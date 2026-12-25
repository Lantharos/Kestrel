use reis::eis::{button::ButtonState, keyboard::KeyState};
use reis::request::{Device, DeviceCapability, EisRequest};

use crate::backend::{Event, TouchEvent};
use crate::rect::Rect;
use crate::remote::Aim;
use crate::remote::connection::Connection;
use crate::seat::Motion;

const FIRST_SLOT: i32 = 0x1000;
const WHEEL: u32 = 0;
const CONTINUOUS: u32 = 2;
const VERTICAL: u32 = 0;
const HORIZONTAL: u32 = 1;
const STEP: f64 = 15.0;
const NOTCH: f64 = 120.0;

pub(crate) enum Injected {
    Event(Box<Event>),
    Key { time: u32, key: u32, pressed: bool },
}

impl Injected {
    pub(super) fn event(event: Event) -> Self {
        Self::Event(Box::new(event))
    }
}

#[derive(Default)]
pub(crate) struct Held {
    keys: Vec<(u32, ())>,
    buttons: Vec<(u32, Device)>,
    touches: Vec<(u32, Device)>,
}

impl Held {
    pub(super) fn release_all(&mut self) -> Vec<Injected> {
        release(
            std::mem::take(&mut self.keys),
            std::mem::take(&mut self.buttons),
            std::mem::take(&mut self.touches),
        )
    }

    fn release_device(&mut self, stopped: &Device) -> Vec<Injected> {
        let keys = if stopped.has_capability(DeviceCapability::Keyboard) {
            std::mem::take(&mut self.keys)
        } else {
            Vec::new()
        };
        release(
            keys,
            self.buttons
                .extract_if(.., |(_, device)| device == stopped)
                .collect(),
            self.touches
                .extract_if(.., |(_, device)| device == stopped)
                .collect(),
        )
    }
}

fn release(
    keys: Vec<(u32, ())>,
    buttons: Vec<(u32, Device)>,
    touches: Vec<(u32, Device)>,
) -> Vec<Injected> {
    let keys = keys.into_iter().map(|(key, ())| Injected::Key {
        time: 0,
        key,
        pressed: false,
    });
    let buttons = buttons.into_iter().flat_map(|(button, _)| {
        [
            Injected::event(Event::PointerButton {
                time: 0,
                button,
                pressed: false,
            }),
            Injected::event(Event::PointerFrame),
        ]
    });
    let lifted = !touches.is_empty();
    let touches = touches.into_iter().map(|(touch, _)| {
        Injected::event(Event::TouchAt(TouchEvent::Up {
            time: 0,
            slot: FIRST_SLOT + touch as i32,
        }))
    });
    let frame = lifted.then(|| Injected::event(Event::TouchAt(TouchEvent::Frame)));
    keys.chain(buttons).chain(touches).chain(frame).collect()
}

fn stop_scrolling(time: u32, horizontal: bool, vertical: bool) -> Vec<Injected> {
    [(VERTICAL, vertical), (HORIZONTAL, horizontal)]
        .into_iter()
        .filter(|&(_, stopped)| stopped)
        .map(|(axis, _)| Injected::event(Event::AxisStop { time, axis }))
        .collect()
}

fn track<T>(held: &mut Vec<(u32, T)>, code: u32, press: Option<T>) -> bool {
    let known = held.iter().any(|&(kept, _)| kept == code);
    match press {
        Some(from) => {
            if !known {
                held.push((code, from));
            }
            !known
        }
        None => {
            held.retain(|&(kept, _)| kept != code);
            known
        }
    }
}

impl Connection {
    pub(crate) fn inject(
        &mut self,
        request: EisRequest,
        aims: &[Aim],
        places: &[Option<(Rect, f64)>],
        time: u32,
    ) -> Vec<Injected> {
        let event = |event| vec![Injected::event(event)];
        match request {
            EisRequest::PointerMotion(motion) => {
                if !motion.dx.is_finite() || !motion.dy.is_finite() {
                    return Vec::new();
                }
                let delta = (f64::from(motion.dx), f64::from(motion.dy));
                event(Event::PointerRelative {
                    time,
                    motion: Motion {
                        delta,
                        raw: delta,
                        micros: u64::from(time) * 1000,
                    },
                })
            }
            EisRequest::PointerMotionAbsolute(motion) => {
                if !motion.dx_absolute.is_finite() || !motion.dy_absolute.is_finite() {
                    return Vec::new();
                }
                let at = (f64::from(motion.dx_absolute), f64::from(motion.dy_absolute));
                self.placed(&motion.device, at, aims, places)
                    .map(|(x, y)| event(Event::PointerAt { time, x, y }))
                    .unwrap_or_default()
            }
            EisRequest::Button(button) => {
                let pressed = button.state == ButtonState::Press;
                let from = pressed.then_some(button.device);
                if !track(&mut self.held.buttons, button.button, from) {
                    return Vec::new();
                }
                event(Event::PointerButton {
                    time,
                    button: button.button,
                    pressed,
                })
            }
            EisRequest::ScrollDelta(scroll) => {
                let mut events = vec![Injected::event(Event::AxisSource(CONTINUOUS))];
                for (axis, value) in [(VERTICAL, scroll.dy), (HORIZONTAL, scroll.dx)] {
                    if value != 0.0 {
                        events.push(Injected::event(Event::Axis {
                            time,
                            axis,
                            value: f64::from(value),
                        }));
                    }
                }
                events
            }
            EisRequest::ScrollDiscrete(scroll) => {
                let mut events = vec![Injected::event(Event::AxisSource(WHEEL))];
                for (axis, value) in [
                    (VERTICAL, scroll.discrete_dy),
                    (HORIZONTAL, scroll.discrete_dx),
                ] {
                    if value != 0 {
                        events.push(Injected::event(Event::AxisValue120 { axis, value }));
                        events.push(Injected::event(Event::Axis {
                            time,
                            axis,
                            value: f64::from(value) / NOTCH * STEP,
                        }));
                    }
                }
                events
            }
            EisRequest::ScrollStop(stop) => stop_scrolling(time, stop.x, stop.y),
            EisRequest::ScrollCancel(cancel) => stop_scrolling(time, cancel.x, cancel.y),
            EisRequest::Frame(frame) if frame.device.has_capability(DeviceCapability::Touch) => {
                event(Event::TouchAt(TouchEvent::Frame))
            }
            EisRequest::Frame(frame)
                if !frame.device.has_capability(DeviceCapability::Keyboard) =>
            {
                event(Event::PointerFrame)
            }
            EisRequest::KeyboardKey(key) => {
                let pressed = key.state == KeyState::Press;
                if !track(&mut self.held.keys, key.key, pressed.then_some(())) {
                    return Vec::new();
                }
                vec![Injected::Key {
                    time,
                    key: key.key,
                    pressed,
                }]
            }
            EisRequest::TouchDown(touch) => {
                let at = (f64::from(touch.x), f64::from(touch.y));
                let Some((x, y)) = self.placed(&touch.device, at, aims, places) else {
                    return Vec::new();
                };
                track(&mut self.held.touches, touch.touch_id, Some(touch.device));
                let slot = FIRST_SLOT + touch.touch_id as i32;
                event(Event::TouchAt(TouchEvent::Down {
                    device: 0,
                    time,
                    slot,
                    x,
                    y,
                }))
            }
            EisRequest::TouchMotion(touch) => {
                let at = (f64::from(touch.x), f64::from(touch.y));
                let Some((x, y)) = self.placed(&touch.device, at, aims, places) else {
                    return Vec::new();
                };
                let slot = FIRST_SLOT + touch.touch_id as i32;
                event(Event::TouchAt(TouchEvent::Motion {
                    device: 0,
                    time,
                    slot,
                    x,
                    y,
                }))
            }
            EisRequest::TouchUp(touch) => self.lift(touch.touch_id, time),
            EisRequest::TouchCancel(touch) => self.lift(touch.touch_id, time),
            EisRequest::DeviceStopEmulating(stop) => self.held.release_device(&stop.device),
            _ => Vec::new(),
        }
    }

    fn lift(&mut self, touch: u32, time: u32) -> Vec<Injected> {
        if !track(&mut self.held.touches, touch, None) {
            return Vec::new();
        }
        vec![Injected::event(Event::TouchAt(TouchEvent::Up {
            time,
            slot: FIRST_SLOT + touch as i32,
        }))]
    }

    fn placed(
        &self,
        device: &Device,
        (x, y): (f64, f64),
        aims: &[Aim],
        places: &[Option<(Rect, f64)>],
    ) -> Option<(f64, f64)> {
        let screen = self.devices.screens.iter().find(|screen| {
            screen.pointer.as_ref() == Some(device) || screen.touch.as_ref() == Some(device)
        })?;
        let index = aims.iter().position(|aim| *aim == screen.aim)?;
        let (rect, scale) = places[index]?;
        Some((
            f64::from(rect.x0) + x / scale,
            f64::from(rect.y0) + y / scale,
        ))
    }
}
