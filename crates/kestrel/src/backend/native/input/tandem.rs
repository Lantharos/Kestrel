use crate::backend::Event;
use input::Device;

const ESCAPE: u32 = 1;
const CONTROL: [u32; 2] = [29, 97];
const SUPER: [u32; 2] = [125, 126];

#[derive(Default)]
pub(super) struct Emergency {
    held: Vec<(Device, u32)>,
}

impl Emergency {
    pub(super) fn removed(&mut self, device: &Device) {
        self.held.retain(|(source, _)| source != device);
    }

    pub(super) fn clear(&mut self) {
        self.held.clear();
    }

    pub(super) fn key(
        &mut self,
        device: Device,
        key: u32,
        pressed: bool,
        events: &mut Vec<Event>,
    ) -> bool {
        if key != ESCAPE && !CONTROL.contains(&key) && !SUPER.contains(&key) {
            return false;
        }
        let entry = (device, key);
        if !pressed {
            if let Some(index) = self.held.iter().position(|held| held == &entry) {
                self.held.swap_remove(index);
                return key == ESCAPE;
            }
            return false;
        }
        if self.held.contains(&entry) {
            return key == ESCAPE;
        }
        if key == ESCAPE {
            let down = |codes: [u32; 2]| self.held.iter().any(|(_, code)| codes.contains(code));
            if !down(CONTROL) || !down(SUPER) {
                return false;
            }
            events.push(Event::StopTandem);
        }
        self.held.push(entry);
        key == ESCAPE
    }
}
