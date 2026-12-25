use drm::control::Device as _;
use drm::control::atomic::AtomicModeReq;

use crate::Error;
use crate::backend::native::drm::device::{Card, Props};
use crate::backend::native::drm::head::Head;
use crate::color::Correction;

const LUT: &str = "GAMMA_LUT";
const LUT_SIZE: &str = "GAMMA_LUT_SIZE";
const CTM: &str = "CTM";
const FRACTION: f64 = (1u64 << 32) as f64;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Lut(usize),
    Matrix,
    Shader,
}

pub(crate) struct Gamma {
    stage: Stage,
    shown: u64,
    pending: Option<u64>,
}

impl Gamma {
    pub(super) fn of(crtc: &Props) -> Self {
        let stage = match crtc.value(LUT_SIZE) {
            Some(size) if size > 1 && crtc.has(LUT) => Stage::Lut(size as usize),
            _ if crtc.has(CTM) => Stage::Matrix,
            _ => Stage::Shader,
        };
        Self {
            stage,
            shown: 0,
            pending: None,
        }
    }

    fn property(&self) -> Option<&'static str> {
        match self.stage {
            Stage::Lut(_) => Some(LUT),
            Stage::Matrix => Some(CTM),
            Stage::Shader => None,
        }
    }

    pub(super) fn describe(&self, correction: &Correction, applied: bool) -> String {
        let stage = match self.stage {
            Stage::Lut(size) => format!("gamma ramp of {size} entries"),
            Stage::Matrix if applied => "colour matrix".to_owned(),
            Stage::Matrix | Stage::Shader => "shader".to_owned(),
        };
        format!("colour through the {stage}, {}", correction.describe())
    }

    pub(super) fn destroy(&mut self, card: &Card) {
        for blob in [
            self.pending.take().filter(|&blob| blob != self.shown),
            Some(self.shown),
        ] {
            if let Some(blob) = blob.filter(|&blob| blob != 0) {
                let _ = card.destroy_property_blob(blob);
            }
        }
    }
}

impl Head {
    pub(crate) fn set_color(
        &mut self,
        card: &Card,
        correction: &Correction,
    ) -> Result<bool, Error> {
        let blob = match self.gamma.stage {
            Stage::Lut(_) if correction.is_identity() => 0,
            Stage::Lut(size) => {
                let entries: Vec<[u16; 4]> = correction
                    .ramp(size)
                    .into_iter()
                    .map(|[red, green, blue]| [red, green, blue, 0])
                    .collect();
                card.create_property_blob(entries.as_slice())?.into()
            }
            Stage::Matrix if correction.calibrated() => return Ok(false),
            Stage::Matrix if correction.is_identity() => 0,
            Stage::Matrix => card
                .create_property_blob(&diagonal(correction.white()))?
                .into(),
            Stage::Shader => return Ok(false),
        };
        let current = self.gamma.pending.unwrap_or(self.gamma.shown);
        if blob == current {
            return Ok(true);
        }
        if let Some(replaced) = self.gamma.pending.replace(blob)
            && replaced != 0
            && replaced != self.gamma.shown
        {
            let _ = card.destroy_property_blob(replaced);
        }
        Ok(true)
    }

    pub(super) fn add_color(
        &self,
        request: &mut AtomicModeReq,
        modeset: bool,
    ) -> Result<(), Error> {
        let Some(name) = self.gamma.property() else {
            return Ok(());
        };
        let value = match self.gamma.pending {
            Some(blob) => blob,
            None if modeset => self.gamma.shown,
            None => return Ok(()),
        };
        request.add_raw_property(self.crtc.into(), self.crtc_props.handle(name)?, value);
        Ok(())
    }

    pub(super) fn color_committed(&mut self, card: &Card) {
        if let Some(blob) = self.gamma.pending.take() {
            let replaced = std::mem::replace(&mut self.gamma.shown, blob);
            if replaced != 0 && replaced != blob {
                let _ = card.destroy_property_blob(replaced);
            }
        }
    }

    pub(super) fn keep_color_pending(&mut self) {
        if self.gamma.property().is_some() {
            self.gamma.pending.get_or_insert(self.gamma.shown);
        }
    }

    pub(super) fn color_refused(&mut self, card: &Card) {
        if let Some(blob) = self.gamma.pending.take()
            && blob != 0
            && blob != self.gamma.shown
        {
            let _ = card.destroy_property_blob(blob);
        }
        self.gamma.stage = Stage::Shader;
    }

    pub(super) fn color_pending(&self) -> bool {
        self.gamma.pending.is_some()
    }
}

fn diagonal(scales: [f32; 3]) -> [u64; 9] {
    let mut matrix = [0u64; 9];
    for (channel, scale) in scales.into_iter().enumerate() {
        matrix[channel * 4] = (f64::from(scale.max(0.0)) * FRACTION).round() as u64;
    }
    matrix
}
