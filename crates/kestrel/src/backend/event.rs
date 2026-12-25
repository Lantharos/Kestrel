use std::os::fd::OwnedFd;
use std::time::Duration;

use wayland_server::protocol::wl_output::Transform;

use crate::backend::{GestureEvent, TabletEvent, TouchEvent};
use crate::color::ColordDevice;
use crate::seat::Motion;
use crate::surface::Shown;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct DisplayMode {
    pub(crate) size: (u32, u32),
    pub(crate) refresh: u32,
}

#[derive(Clone, Copy)]
pub(crate) enum DisplayRequest {
    Mode(u32, DisplayMode),
    Power(u32, bool),
    Relight(u32, DisplayMode),
    Asleep(bool),
}

#[derive(Clone)]
pub(crate) struct OutputInfo {
    pub(crate) key: u32,
    pub(crate) name: String,
    pub(crate) make: String,
    pub(crate) model: String,
    pub(crate) serial: String,
    pub(crate) modes: Vec<DisplayMode>,
    pub(crate) refused: Vec<DisplayMode>,
    pub(crate) preferred: DisplayMode,
    pub(crate) physical_mm: (i32, i32),
    pub(crate) mounted: Transform,
    pub(crate) mode: (u32, u32),
    pub(crate) refresh: u32,
    pub(crate) scale_120: u32,
    pub(crate) fourcc: u32,
    pub(crate) formats: Vec<(u32, u64)>,
    pub(crate) scanout_formats: Vec<(u32, u64)>,
    pub(crate) overlay_formats: Vec<(u32, u64)>,
    pub(crate) vrr_capable: bool,
    pub(crate) largest: (u32, u32),
    pub(crate) colord: Option<ColordDevice>,
}

impl OutputInfo {
    pub(crate) fn unusable(&self) -> bool {
        self.modes.iter().all(|mode| self.refused.contains(mode))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeysFeature {
    Sticky,
    Slow,
}

pub(crate) enum Event {
    StopTandem,
    OutputAdded(OutputInfo),
    OutputChanged(OutputInfo),
    OutputRemoved(u32),
    OutputDisabled(OutputInfo),
    ModeSettled {
        output: u32,
        mode: DisplayMode,
        accepted: bool,
    },
    Frame {
        output: u32,
        time: Duration,
        released: Option<(u32, u64)>,
        left_screen: Vec<u64>,
        shown: Option<Shown>,
    },
    Vblank {
        output: u32,
        time: Duration,
    },
    SessionActive(bool),
    Close,
    PointerEnter {
        output: u32,
        x: f64,
        y: f64,
    },
    PointerLeave,
    PointerMotion {
        output: u32,
        time: u32,
        x: f64,
        y: f64,
    },
    PointerRelative {
        time: u32,
        motion: Motion,
    },
    PointerAbsolute {
        time: u32,
        x: f64,
        y: f64,
    },
    PointerAt {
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
    Touch(TouchEvent),
    TouchAt(TouchEvent),
    TouchscreenAdded {
        device: u64,
        group: u64,
        screen: super::tablet::Screen,
    },
    TouchscreenRemoved(u64),
    Posture {
        tablet: bool,
        keyboard: bool,
    },
    Gesture(GestureEvent),
    Tablet(TabletEvent),
    Keymap {
        format: u32,
        fd: OwnedFd,
        size: u32,
    },
    KeyboardEnter {
        keys: Vec<u32>,
    },
    KeyboardLeave,
    ConsumedRelease {
        time: u32,
        key: u32,
    },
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
    NextInputSource,
    Bell,
    KeysToggled {
        feature: KeysFeature,
        enabled: bool,
    },
}
