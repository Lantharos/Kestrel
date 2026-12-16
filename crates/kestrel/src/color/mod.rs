mod apply;
mod blackbody;
mod colord;
mod icc;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use wayland_server::backend::ObjectId;

pub(crate) use colord::{Colord, ColordDevice};
use icc::Calibration;

pub(crate) const NEUTRAL: f64 = 6500.0;
const MOST: f32 = 65535.0;

#[derive(Clone)]
pub(crate) struct Correction {
    calibration: Option<Arc<Calibration>>,
    kelvin: f64,
    white: [f32; 3],
}

impl Correction {
    pub(crate) fn is_identity(&self) -> bool {
        self.calibration.is_none() && self.white == [1.0; 3]
    }

    pub(crate) fn calibrated(&self) -> bool {
        self.calibration.is_some()
    }

    pub(crate) fn white(&self) -> [f32; 3] {
        self.white
    }

    pub(crate) fn describe(&self) -> String {
        let profile = if self.calibrated() {
            "calibrated by its colour profile"
        } else {
            "no calibration curve"
        };
        format!(
            "white point {:.0} K, {profile}",
            (self.kelvin / 100.0).round() * 100.0
        )
    }

    pub(crate) fn ramp(&self, size: usize) -> Vec<[u16; 3]> {
        let last = (size - 1).max(1) as f32;
        (0..size)
            .map(|index| {
                let x = index as f32 / last;
                std::array::from_fn(|channel| {
                    let curve = self
                        .calibration
                        .as_ref()
                        .map_or(x, |calibration| calibration.at(channel, x));
                    (curve * self.white[channel] * MOST)
                        .round()
                        .clamp(0.0, MOST) as u16
                })
            })
            .collect()
    }
}

struct Transition {
    from: f64,
    to: f64,
    started: Instant,
    duration: Duration,
}

impl Default for Color {
    fn default() -> Self {
        Self {
            colord: None,
            kelvin: NEUTRAL,
            transition: None,
            calibrations: HashMap::new(),
            outputs: HashSet::new(),
            dirty: HashSet::new(),
            software: HashSet::new(),
            setter: None,
        }
    }
}

pub(crate) struct Color {
    colord: Option<Colord>,
    kelvin: f64,
    transition: Option<Transition>,
    calibrations: HashMap<u32, Arc<Calibration>>,
    outputs: HashSet<u32>,
    dirty: HashSet<u32>,
    software: HashSet<u32>,
    setter: Option<ObjectId>,
}

impl Color {
    pub(crate) fn follow_profiles(&mut self, colord: Colord) {
        self.colord = Some(colord);
    }

    pub(crate) fn output_added(&mut self, key: u32, device: Option<ColordDevice>) {
        self.outputs.insert(key);
        self.dirty.insert(key);
        if let (Some(colord), Some(device)) = (&self.colord, device) {
            colord.add(key, device);
        }
    }

    pub(crate) fn output_changed(&mut self, key: u32) {
        self.dirty.insert(key);
    }

    pub(crate) fn output_removed(&mut self, key: u32) {
        self.outputs.remove(&key);
        self.dirty.remove(&key);
        self.software.remove(&key);
        self.calibrations.remove(&key);
        if let Some(colord) = &self.colord {
            colord.remove(key);
        }
    }

    pub(crate) fn profiles_changed(&mut self) {
        let Some(colord) = &self.colord else {
            return;
        };
        for (key, calibration) in colord.updates() {
            match calibration {
                Some(calibration) => self.calibrations.insert(key, calibration),
                None => self.calibrations.remove(&key),
            };
            self.dirty.insert(key);
        }
    }

    pub(crate) fn set_temperature(&mut self, setter: ObjectId, kelvin: f64, duration: Duration) {
        self.setter = Some(setter);
        self.retarget(kelvin.clamp(blackbody::COOLEST, NEUTRAL), duration);
    }

    pub(crate) fn setter_gone(&mut self, manager: &ObjectId) {
        if self.setter.as_ref() == Some(manager) {
            self.setter = None;
            self.retarget(NEUTRAL, Duration::ZERO);
        }
    }

    fn retarget(&mut self, kelvin: f64, duration: Duration) {
        if duration.is_zero() {
            self.transition = None;
            self.kelvin = kelvin;
        } else {
            self.transition = Some(Transition {
                from: self.kelvin,
                to: kelvin,
                started: Instant::now(),
                duration,
            });
        }
        self.dirty.extend(&self.outputs);
    }

    pub(crate) fn transitioning(&self) -> bool {
        self.transition.is_some()
    }

    pub(crate) fn step(&mut self) {
        let Some(transition) = &self.transition else {
            return;
        };
        let progress =
            transition.started.elapsed().as_secs_f64() / transition.duration.as_secs_f64();
        if progress >= 1.0 {
            self.kelvin = transition.to;
            self.transition = None;
        } else {
            self.kelvin = transition.from + (transition.to - transition.from) * progress;
        }
        self.dirty.extend(&self.outputs);
    }

    pub(crate) fn redo(&mut self) {
        self.dirty.extend(&self.outputs);
    }

    pub(crate) fn correction(&self, key: u32) -> Correction {
        Correction {
            calibration: self.calibrations.get(&key).cloned(),
            kelvin: self.kelvin,
            white: blackbody::white(self.kelvin),
        }
    }

    pub(crate) fn toned(&self) -> bool {
        !self.software.is_empty()
    }

    pub(crate) fn drawn_by_shader(&self, key: u32) -> bool {
        self.software.contains(&key)
    }
}
