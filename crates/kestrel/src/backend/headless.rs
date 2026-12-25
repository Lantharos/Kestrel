use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::time::Duration;

use rustix::time::{
    ClockId, Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, clock_gettime,
    timerfd_create, timerfd_settime,
};
use wayland_server::protocol::wl_output::Transform;

use crate::Error;
use crate::backend::cursor::CursorPainter;
use crate::backend::keyboard::Keyboard;
use crate::backend::{DisplayMode, Event, OutputInfo, Xkb};
use crate::render::Presentation;
use crate::seat::DEFAULT_SHAPE;
use crate::state::{CursorRequest, State};
use crate::surface::Shown;

const DRM_FORMAT_ARGB8888: u32 = u32::from_le_bytes(*b"AR24");
const REFRESH_MILLIHERTZ: u32 = 60_000;
const FRAME: Duration = Duration::from_nanos(16_666_667);

pub(crate) struct Headless {
    size: (u32, u32),
    main_device: u64,
    timer: OwnedFd,
    armed: bool,
    pending: Vec<Event>,
    waiting: Vec<Waiting>,
    sequence: u64,
    shape: Option<u32>,
    painter: CursorPainter,
    pub(crate) keyboard: Keyboard,
}

#[derive(Clone, Copy, Default)]
struct Waiting {
    frame: bool,
    released: Option<(u32, u64)>,
}

impl Headless {
    pub(crate) fn open(
        size: (u32, u32),
        physical_mm: (i32, i32),
        xkb: &Xkb,
        group: u32,
    ) -> Result<Self, Error> {
        let mut headless = Self {
            size,
            main_device: render_node()?,
            timer: timerfd_create(
                TimerfdClockId::Monotonic,
                TimerfdFlags::NONBLOCK | TimerfdFlags::CLOEXEC,
            )?,
            armed: false,
            pending: Vec::new(),
            waiting: vec![Waiting::default()],
            sequence: 0,
            shape: Some(DEFAULT_SHAPE),
            painter: CursorPainter::default(),
            keyboard: Keyboard::new(xkb, group)?,
        };
        headless.pending = vec![
            headless.keyboard.keymap_event()?,
            Event::OutputAdded(headless.output_info(physical_mm)),
        ];
        Ok(headless)
    }

    fn mode(&self) -> DisplayMode {
        DisplayMode {
            size: self.size,
            refresh: REFRESH_MILLIHERTZ,
        }
    }

    fn output_info(&self, physical_mm: (i32, i32)) -> OutputInfo {
        OutputInfo {
            key: 0,
            name: "HEADLESS-1".into(),
            make: "Lantharos".into(),
            model: "Kestrel".into(),
            serial: String::new(),
            modes: vec![self.mode()],
            refused: Vec::new(),
            preferred: self.mode(),
            physical_mm,
            mounted: Transform::Normal,
            mode: self.size,
            refresh: REFRESH_MILLIHERTZ,
            scale_120: crate::output::default_scale(self.size, physical_mm),
            fourcc: DRM_FORMAT_ARGB8888,
            formats: Vec::new(),
            scanout_formats: Vec::new(),
            overlay_formats: Vec::new(),
            vrr_capable: false,
            largest: self.size,
            colord: None,
        }
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.timer.as_fd()
    }

    pub(crate) fn main_device(&self) -> u64 {
        self.main_device
    }

    pub(crate) fn ready(&self, output: u32) -> bool {
        self.waiting
            .get(output as usize)
            .is_some_and(|waiting| !waiting.frame)
    }

    pub(crate) fn present(&mut self, output: u32, presentation: Presentation) {
        if let Some(waiting) = self.waiting.get_mut(output as usize) {
            waiting.released = Some((presentation.target, presentation.release));
        }
        self.request_frame(output);
    }

    pub(crate) fn request_frame(&mut self, output: u32) {
        let Some(waiting) = self.waiting.get_mut(output as usize) else {
            return;
        };
        waiting.frame = true;
        if !self.armed {
            self.armed = true;
            let spec = Itimerspec {
                it_interval: Timespec {
                    tv_sec: 0,
                    tv_nsec: 0,
                },
                it_value: Timespec::try_from(FRAME).expect("a frame fits a timespec"),
            };
            timerfd_settime(&self.timer, TimerfdTimerFlags::empty(), &spec)
                .expect("the frame timer can always be armed");
        }
    }

    pub(crate) fn dispatch(&mut self) -> Result<Vec<Event>, Error> {
        let mut events = std::mem::take(&mut self.pending);
        let mut expirations = [0; 8];
        if rustix::io::read(&self.timer, &mut expirations).is_err() {
            return Ok(events);
        }
        self.armed = false;
        self.sequence += 1;
        let time = now();
        let sequence = self.sequence;
        events.extend(
            self.waiting
                .iter_mut()
                .enumerate()
                .filter(|(_, waiting)| waiting.frame)
                .map(|(output, waiting)| {
                    waiting.frame = false;
                    Event::Frame {
                        output: output as u32,
                        time,
                        released: waiting.released.take(),
                        left_screen: Vec::new(),
                        shown: Some(Shown {
                            time,
                            sequence,
                            hardware: false,
                            zero_copy: false,
                            torn: false,
                        }),
                    }
                }),
        );
        Ok(events)
    }

    pub(crate) fn update_cursor(
        &mut self,
        state: &mut State,
        requests: Vec<CursorRequest>,
        moved: bool,
    ) -> Result<(), Error> {
        for request in requests {
            self.shape = match request {
                CursorRequest::CursorShape(shape) => Some(shape),
                CursorRequest::HideCursor | CursorRequest::Surface => None,
            };
        }
        if state.paint_cursor() {
            return self.painter.paint(state, self.shape, moved);
        }
        self.painter.stop(state)?;
        Ok(())
    }
}

fn render_node() -> Result<u64, Error> {
    let mut nodes: Vec<_> = std::fs::read_dir("/dev/dri")?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("renderD"))
        })
        .collect();
    nodes.sort();
    let node = nodes
        .first()
        .ok_or("this computer has no GPU render node")?;
    Ok(rustix::fs::stat(node)?.st_rdev)
}

fn now() -> Duration {
    let time = clock_gettime(ClockId::Monotonic);
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}
