mod palm;
mod posture;
mod tablet;
mod touch;

use std::cell::RefCell;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::Path;
use std::rc::Rc;

use input::event::keyboard::{KeyState, KeyboardEventTrait};
use input::event::pointer::{Axis, ButtonState, PointerEventTrait, PointerScrollEvent};
use input::event::switch::SwitchEvent;
use input::event::{DeviceEvent, EventTrait, KeyboardEvent, PointerEvent};
use input::{DeviceCapability, Libinput, LibinputInterface};

use crate::Error;
use crate::backend::Event;
use crate::backend::Xkb;
use crate::backend::keyboard::{KeyAction, Keyboard};
use crate::backend::native::session::Session;
use crate::backend::tablet::DeviceConfig;
use crate::seat::Motion;
use crate::settings::Touchpad;
use posture::Posture;
use tablet::Tablets;

const SOURCE_WHEEL: u32 = 0;
const SOURCE_FINGER: u32 = 1;
const SOURCE_CONTINUOUS: u32 = 2;
const AXES: [(Axis, u32); 2] = [(Axis::Vertical, 0), (Axis::Horizontal, 1)];

struct Interface(Rc<RefCell<Session>>);

impl LibinputInterface for Interface {
    fn open_restricted(&mut self, path: &Path, _: i32) -> Result<OwnedFd, i32> {
        self.0.borrow_mut().open_device(path).map_err(|error| {
            eprintln!("kestrel: could not open {}: {error}", path.display());
            -(rustix::io::Errno::ACCESS.raw_os_error())
        })
    }

    fn close_restricted(&mut self, fd: OwnedFd) {
        self.0.borrow_mut().close_device(fd);
    }
}

pub(crate) struct Input {
    libinput: Libinput,
    pub(crate) keyboard: Keyboard,
    touchscreens: usize,
    touchpad: Touchpad,
    touchpads: Vec<input::Device>,
    posture: Posture,
    tablets: Tablets,
}

impl Input {
    pub(crate) fn new(
        session: Rc<RefCell<Session>>,
        xkb: &Xkb,
        group: u32,
        touchpad: Touchpad,
    ) -> Result<Self, Error> {
        let mut libinput = Libinput::new_with_udev(Interface(session));
        libinput
            .udev_assign_seat("seat0")
            .map_err(|()| "libinput could not use seat0")?;
        Ok(Self {
            libinput,
            keyboard: Keyboard::new(xkb, group)?,
            touchscreens: 0,
            touchpad,
            touchpads: Vec::new(),
            posture: Posture::default(),
            tablets: Tablets::new()?,
        })
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.libinput.as_fd()
    }

    pub(crate) fn palm_fd(&self) -> BorrowedFd<'_> {
        self.tablets.palm.fd()
    }

    pub(crate) fn palm_expired(&mut self, events: &mut Vec<Event>) {
        self.tablets.palm.expired(events);
    }

    pub(crate) fn configure_touchpads(&mut self, touchpad: Touchpad) {
        if self.touchpad == touchpad {
            return;
        }
        self.touchpad = touchpad;
        for device in &mut self.touchpads {
            configure_touchpad(device, touchpad);
        }
    }

    pub(crate) fn configure_tablets(&mut self, config: DeviceConfig) {
        self.tablets.configure(config);
    }

    pub(crate) fn suspend(&mut self) {
        self.libinput.suspend();
    }

    pub(crate) fn resume(&mut self) {
        if self.libinput.resume().is_err() {
            eprintln!("kestrel: libinput could not resume its devices");
        }
    }

    pub(crate) fn dispatch(&mut self, events: &mut Vec<Event>) -> Result<Option<KeyAction>, Error> {
        self.libinput.dispatch()?;
        let mut action = None;
        for event in &mut self.libinput {
            match event {
                input::Event::Device(DeviceEvent::Added(added)) => {
                    let mut device = added.device();
                    if is_touchpad(&device) {
                        configure_touchpad(&mut device, self.touchpad);
                        self.touchpads.push(device.clone());
                    }
                    self.posture.added(&device);
                    if device.has_capability(DeviceCapability::Touch) {
                        self.touchscreens += 1;
                        if self.touchscreens == 1 {
                            events.push(Event::Touchscreen(true));
                        }
                    }
                    self.tablets.added(&device, events);
                }
                input::Event::Device(DeviceEvent::Removed(removed)) => {
                    let device = removed.device();
                    self.touchpads.retain(|known| known != &device);
                    self.posture.removed(&device);
                    if device.has_capability(DeviceCapability::Touch) {
                        self.touchscreens -= 1;
                        if self.touchscreens == 0 {
                            events.push(Event::Touchscreen(false));
                        }
                    }
                    self.tablets.removed(&device, events);
                }
                input::Event::Keyboard(KeyboardEvent::Key(key)) => {
                    if let Some(taken) = self.keyboard.key(
                        key.time(),
                        key.key(),
                        key.key_state() == KeyState::Pressed,
                        events,
                    ) {
                        action = Some(taken);
                    }
                }
                input::Event::Pointer(pointer) => translate_pointer(pointer, events),
                input::Event::Touch(event) => {
                    if let Some(touched) = touch::translate_touch(event) {
                        self.tablets.palm.touch(
                            touched.device,
                            touched.micros,
                            touched.event,
                            events,
                        );
                    }
                }
                input::Event::Tablet(event) => self.tablets.tool_event(event, events),
                input::Event::TabletPad(event) => tablet::pad_event(event, events),
                input::Event::Gesture(event) => touch::translate_gesture(event, events),
                input::Event::Switch(SwitchEvent::Toggle(toggle)) => self.posture.switched(&toggle),
                _ => {}
            }
        }
        self.posture.report(events);
        Ok(action)
    }
}

fn is_touchpad(device: &input::Device) -> bool {
    device.has_capability(DeviceCapability::Pointer)
        && unsafe { device.udev_device() }.is_some_and(|udev| {
            udev.property_value("ID_INPUT_TOUCHPAD")
                .is_some_and(|value| value == "1")
        })
}

fn configure_touchpad(device: &mut input::Device, settings: Touchpad) {
    if device.config_tap_finger_count() > 0 {
        if device.config_tap_enabled() != settings.tap {
            let _ = device.config_tap_set_enabled(settings.tap);
        }
        if device.config_tap_drag_enabled() != settings.drag {
            let _ = device.config_tap_set_drag_enabled(settings.drag);
        }
    }
    if device.config_dwt_is_available()
        && device.config_dwt_enabled() != settings.disable_while_typing
    {
        let _ = device.config_dwt_set_enabled(settings.disable_while_typing);
    }
    if device.config_scroll_has_natural_scroll()
        && device.config_scroll_natural_scroll_enabled() != settings.natural_scroll
    {
        let _ = device.config_scroll_set_natural_scroll_enabled(settings.natural_scroll);
    }
}

fn translate_pointer(event: PointerEvent, events: &mut Vec<Event>) {
    match event {
        PointerEvent::Motion(motion) => events.push(Event::PointerRelative {
            time: motion.time(),
            motion: Motion {
                delta: (motion.dx(), motion.dy()),
                raw: (motion.dx_unaccelerated(), motion.dy_unaccelerated()),
                micros: motion.time_usec(),
            },
        }),
        PointerEvent::MotionAbsolute(motion) => events.push(Event::PointerAbsolute {
            time: motion.time(),
            x: motion.absolute_x_transformed(1),
            y: motion.absolute_y_transformed(1),
        }),
        PointerEvent::Button(button) => events.push(Event::PointerButton {
            time: button.time(),
            button: button.button(),
            pressed: button.button_state() == ButtonState::Pressed,
        }),
        PointerEvent::ScrollWheel(scroll) => {
            events.push(Event::AxisSource(SOURCE_WHEEL));
            for (axis, number) in AXES {
                if scroll.has_axis(axis) {
                    events.push(Event::AxisValue120 {
                        axis: number,
                        value: scroll.scroll_value_v120(axis) as i32,
                    });
                    events.push(Event::Axis {
                        time: scroll.time(),
                        axis: number,
                        value: scroll.scroll_value(axis),
                    });
                }
            }
        }
        PointerEvent::ScrollFinger(scroll) => scroll_axes(&scroll, SOURCE_FINGER, events),
        PointerEvent::ScrollContinuous(scroll) => scroll_axes(&scroll, SOURCE_CONTINUOUS, events),
        _ => return,
    }
    events.push(Event::PointerFrame);
}

fn scroll_axes(
    scroll: &(impl PointerScrollEvent + PointerEventTrait),
    source: u32,
    events: &mut Vec<Event>,
) {
    events.push(Event::AxisSource(source));
    for (axis, number) in AXES {
        if !scroll.has_axis(axis) {
            continue;
        }
        let value = scroll.scroll_value(axis);
        events.push(if value == 0.0 {
            Event::AxisStop {
                time: scroll.time(),
                axis: number,
            }
        } else {
            Event::Axis {
                time: scroll.time(),
                axis: number,
                value,
            }
        });
    }
}
