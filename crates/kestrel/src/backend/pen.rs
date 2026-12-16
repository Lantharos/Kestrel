#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct PenTool {
    pub(crate) serial: u64,
    pub(crate) eraser: bool,
}

pub(crate) enum PenEvent {
    Near {
        time: u32,
        tool: PenTool,
        x: f64,
        y: f64,
        pressure: f64,
    },
    Motion {
        time: u32,
        x: f64,
        y: f64,
        pressure: f64,
    },
    Tip {
        time: u32,
        down: bool,
    },
    Button {
        time: u32,
        button: u32,
        pressed: bool,
    },
    Far {
        time: u32,
    },
}
