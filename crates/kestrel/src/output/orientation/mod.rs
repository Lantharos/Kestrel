mod sensor;
mod turning;

use std::os::fd::BorrowedFd;

use wayland_server::Resource;
use wayland_server::protocol::wl_output::Transform;

use crate::Error;
use crate::output::Output;
use crate::state::State;
use sensor::{Accelerometer, Sensed};
use turning::Turning;

const BUILT_IN_PANELS: [&str; 3] = ["eDP", "LVDS", "DSI"];

pub(crate) struct Orientation {
    accelerometer: Accelerometer,
    sensed: Sensed,
    tablet: bool,
    locked: bool,
    read_once: bool,
    managed: bool,
    wanted: bool,
    turned: Option<Transform>,
    turning: Option<Turning>,
}

impl Orientation {
    pub(crate) fn new(locked: bool) -> Result<Self, Error> {
        Ok(Self {
            accelerometer: Accelerometer::start()?,
            sensed: Sensed::default(),
            tablet: false,
            locked,
            read_once: false,
            managed: false,
            wanted: false,
            turned: None,
            turning: None,
        })
    }

    pub(crate) fn forget_turning(&mut self) {
        self.turning = None;
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.accelerometer.fd()
    }

    pub(crate) fn transform_of(&self, output: &Output, placed: Transform) -> Transform {
        match self.turned {
            Some(turned) if output.built_in() => turned,
            _ => placed,
        }
    }
}

impl Output {
    pub(crate) fn built_in(&self) -> bool {
        BUILT_IN_PANELS
            .iter()
            .any(|panel| self.info.name.starts_with(panel))
    }
}

impl State {
    pub(crate) fn orientation_sensed(&mut self) {
        let Some(sensed) = self.orientation.accelerometer.latest() else {
            return;
        };
        self.orientation.sensed = sensed;
        if let Some(facing) = sensed.facing {
            let first = !std::mem::replace(&mut self.orientation.read_once, true);
            if self.orientation_managed() || (first && self.portrait_panel_with_touch()) {
                self.turn(Some(facing));
            }
        }
        self.sync_orientation();
    }

    pub(crate) fn tablet_changed(&mut self, tablet: bool) {
        self.orientation.tablet = tablet;
        self.sync_orientation();
    }

    pub(crate) fn orientation_lock_changed(&mut self) {
        self.orientation.locked = self.settings.orientation_locked();
        self.sync_orientation();
    }

    pub(crate) fn sync_orientation(&mut self) {
        let managed = self.orientation_managed();
        let orientation = &mut self.orientation;
        let wanted = !orientation.locked && (managed || !orientation.read_once);
        if wanted != orientation.wanted {
            orientation.wanted = wanted;
            orientation.accelerometer.want(wanted);
        }
        if std::mem::replace(&mut orientation.managed, managed) != managed {
            for mode in &self.text.input_modes {
                if mode.version() >= 6 {
                    mode.orientation_managed(u32::from(managed));
                }
            }
            if !managed {
                self.turn(None);
            }
        }
    }

    pub(crate) fn orientation_managed(&self) -> bool {
        self.orientation.tablet
            && self.orientation.sensed.accelerometer
            && self.outputs.iter().any(Output::built_in)
    }

    fn portrait_panel_with_touch(&self) -> bool {
        self.seat_capabilities()
            .contains(wayland_server::protocol::wl_seat::Capability::Touch)
            && self.orientation.sensed.accelerometer
            && self.outputs.iter().any(|output| {
                let (width, height) = output.info.preferred.size;
                output.built_in() && width < height
            })
    }

    fn turn(&mut self, turned: Option<Transform>) {
        if self.orientation.turned == turned {
            return;
        }
        if let Some(output) = self.outputs.iter().find(|output| output.built_in()) {
            let to = turned.unwrap_or(output.placed);
            if let Err(error) = self.start_turning(to) {
                eprintln!("kestrel: the display couldn't animate its turn: {error}");
            }
        }
        self.orientation.turned = turned;
        self.layout_changed();
    }
}
