use std::os::fd::OwnedFd;

pub(crate) enum HostEvent {
    Configured,
    Frame,
    Close,
    PointerEnter {
        x: f64,
        y: f64,
    },
    PointerLeave,
    PointerMotion {
        time: u32,
        x: f64,
        y: f64,
    },
    PointerButton {
        time: u32,
        button: u32,
        pressed: bool,
    },
    Axis {
        time: u32,
        axis: u32,
        value: f64,
    },
    AxisSource(u32),
    AxisStop {
        time: u32,
        axis: u32,
    },
    AxisValue120 {
        axis: u32,
        value: i32,
    },
    AxisDirection {
        axis: u32,
        direction: u32,
    },
    PointerFrame,
    Keymap {
        format: u32,
        fd: OwnedFd,
        size: u32,
    },
    KeyboardEnter {
        keys: Vec<u32>,
    },
    KeyboardLeave,
    Key {
        time: u32,
        key: u32,
        pressed: bool,
    },
    Modifiers {
        depressed: u32,
        latched: u32,
        locked: u32,
        group: u32,
    },
    RepeatInfo {
        rate: i32,
        delay: i32,
    },
}
