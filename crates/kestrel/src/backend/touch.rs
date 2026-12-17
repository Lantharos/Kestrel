#[derive(Clone, Copy)]
pub(crate) enum TouchEvent {
    Down {
        device: u64,
        time: u32,
        slot: i32,
        x: f64,
        y: f64,
    },
    Motion {
        device: u64,
        time: u32,
        slot: i32,
        x: f64,
        y: f64,
    },
    Up {
        time: u32,
        slot: i32,
    },
    Cancel,
    Frame,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Gesture {
    Swipe,
    Pinch,
    Hold,
}

pub(crate) enum GestureEvent {
    Begin {
        gesture: Gesture,
        time: u32,
        fingers: u32,
        size: Option<(f64, f64)>,
    },
    Swipe {
        time: u32,
        dx: f64,
        dy: f64,
        raw: (f64, f64),
    },
    Pinch {
        time: u32,
        dx: f64,
        dy: f64,
        scale: f64,
        rotation: f64,
    },
    End {
        gesture: Gesture,
        time: u32,
        cancelled: bool,
    },
}
