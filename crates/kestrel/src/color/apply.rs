use crate::backend::Backend;
use crate::state::State;

const TONE_SIZE: usize = 256;

impl State {
    pub(crate) fn apply_colors(&mut self, backend: &mut Backend) {
        if !self.display_power.on || self.color.dirty.is_empty() {
            return;
        }
        for key in std::mem::take(&mut self.color.dirty) {
            let Some(index) = self.outputs.iter().position(|output| output.key() == key) else {
                continue;
            };
            let correction = self.color.correction(key);
            let by_display = match backend.set_color(key, &correction) {
                Ok(applied) => applied,
                Err(error) => {
                    self.survive(Err(error));
                    continue;
                }
            };
            let tone =
                (!by_display && !correction.is_identity()).then(|| correction.ramp(TONE_SIZE));
            let toned_before = self.color.toned();
            if tone.is_some() {
                self.color.software.insert(key);
            } else {
                self.color.software.remove(&key);
            }
            if self.color.toned() != toned_before {
                self.cursor_moved = true;
            }
            let view = self.outputs[index].view;
            match self.renderer.set_tone(view, tone) {
                Ok(changed) => self.outputs[index].recolored |= changed,
                Err(error) => self.survive(Err(error)),
            }
        }
    }

    pub(crate) fn step_color(&mut self) {
        self.color.step();
    }
}
