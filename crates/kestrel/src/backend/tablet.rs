#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToolKind {
    Pen,
    Eraser,
    Brush,
    Pencil,
    Airbrush,
    Mouse,
    Lens,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct ToolAbilities {
    pub(crate) tilt: bool,
    pub(crate) pressure: bool,
    pub(crate) distance: bool,
    pub(crate) rotation: bool,
    pub(crate) slider: bool,
    pub(crate) wheel: bool,
    pub(crate) eraser_button: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct ToolInfo {
    pub(crate) id: u64,
    pub(crate) kind: ToolKind,
    pub(crate) serial: u64,
    pub(crate) hardware_id: u64,
    pub(crate) unique: bool,
    pub(crate) abilities: ToolAbilities,
}

#[derive(Clone)]
pub(crate) struct Screen {
    pub(crate) connector: Option<String>,
    pub(crate) name: String,
    pub(crate) size_mm: Option<(f64, f64)>,
    pub(crate) internal: bool,
}

#[derive(Clone)]
pub(crate) struct TabletInfo {
    pub(crate) panel: Option<Screen>,
    pub(crate) name: String,
    pub(crate) vendor: u32,
    pub(crate) product: u32,
    pub(crate) bustype: u32,
    pub(crate) path: Option<String>,
    pub(crate) size_mm: Option<(f64, f64)>,
    pub(crate) screen: bool,
}

#[derive(Clone)]
pub(crate) struct PadGroupInfo {
    pub(crate) buttons: Vec<u32>,
    pub(crate) rings: Vec<u32>,
    pub(crate) strips: Vec<u32>,
    pub(crate) dials: Vec<u32>,
    pub(crate) modes: u32,
    pub(crate) mode: u32,
}

#[derive(Clone)]
pub(crate) struct PadInfo {
    pub(crate) path: Option<String>,
    pub(crate) buttons: u32,
    pub(crate) rings: u32,
    pub(crate) strips: u32,
    pub(crate) groups: Vec<PadGroupInfo>,
    pub(crate) tablet_group: u64,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Axes {
    pub(crate) position: (f64, f64),
    pub(crate) delta: (f64, f64),
    pub(crate) pressure: Option<f64>,
    pub(crate) distance: Option<f64>,
    pub(crate) tilt: Option<(f64, f64)>,
    pub(crate) rotation: Option<f64>,
    pub(crate) slider: Option<f64>,
    pub(crate) wheel: Option<(f64, i32)>,
}

pub(crate) enum TabletEvent {
    Added {
        device: u64,
        group: u64,
        info: TabletInfo,
    },
    Removed {
        device: u64,
    },
    Screen {
        device: u64,
        screen: bool,
    },
    PadAdded {
        device: u64,
        info: PadInfo,
    },
    PadRemoved {
        device: u64,
    },
    Proximity {
        device: u64,
        time: u32,
        tool: ToolInfo,
        near: bool,
        axes: Axes,
    },
    Axis {
        time: u32,
        tool: u64,
        axes: Axes,
    },
    Tip {
        time: u32,
        tool: u64,
        down: bool,
        axes: Axes,
    },
    Button {
        time: u32,
        tool: u64,
        button: u32,
        pressed: bool,
    },
    PadButton {
        device: u64,
        time: u32,
        button: u32,
        pressed: bool,
        group: u32,
        mode: u32,
    },
    PadRing {
        device: u64,
        time: u32,
        ring: u32,
        angle: Option<f64>,
        finger: bool,
    },
    PadStrip {
        device: u64,
        time: u32,
        strip: u32,
        position: Option<f64>,
        finger: bool,
    },
    PadDial {
        device: u64,
        time: u32,
        dial: u32,
        value120: i32,
    },
}

impl TabletEvent {
    pub(crate) fn is_input(&self) -> bool {
        !matches!(
            self,
            Self::Added { .. }
                | Self::Removed { .. }
                | Self::Screen { .. }
                | Self::PadAdded { .. }
                | Self::PadRemoved { .. }
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum EraserButton {
    Eraser,
    Button,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct TabletConfig {
    pub(crate) vendor: u32,
    pub(crate) product: u32,
    pub(crate) left_handed: bool,
    pub(crate) area: [f64; 4],
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct DeviceConfig {
    pub(crate) left_hand: bool,
    pub(crate) pressure_range: (f64, f64),
    pub(crate) eraser_pressure_range: (f64, f64),
    pub(crate) eraser_button: EraserButton,
    pub(crate) tablets: Vec<TabletConfig>,
}

impl Default for DeviceConfig {
    fn default() -> Self {
        Self {
            left_hand: false,
            pressure_range: (0.0, 1.0),
            eraser_pressure_range: (0.0, 1.0),
            eraser_button: EraserButton::Eraser,
            tablets: Vec::new(),
        }
    }
}
