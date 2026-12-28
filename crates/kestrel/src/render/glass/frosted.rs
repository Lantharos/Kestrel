use ash::vk;

use crate::Error;
use crate::gpu::Gpu;
use crate::render::glass::Level;
use crate::render::{DrawItem, Material};

const USAGE: vk::ImageUsageFlags = vk::ImageUsageFlags::from_raw(
    vk::ImageUsageFlags::COLOR_ATTACHMENT.as_raw() | vk::ImageUsageFlags::SAMPLED.as_raw(),
);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Frosting {
    pub(crate) clear: bool,
    pub(crate) luca: bool,
    pub(crate) maris: bool,
    pub(crate) rina: [f32; 2],
}

impl Frosting {
    pub(crate) fn any(self) -> bool {
        self.clear || self.luca || self.maris
    }

    pub(crate) fn with(self, material: Material, frost: f32) -> Self {
        match material {
            Material::Luca => Self { luca: true, ..self },
            Material::Maris => Self {
                maris: true,
                ..self
            },
            Material::Rina => {
                let [first, second] = self.rina;
                Self {
                    clear: true,
                    rina: match frost {
                        _ if frost == first || frost == second => self.rina,
                        _ if first == 0.0 => [frost, second],
                        _ => [first, frost],
                    },
                    ..self
                }
            }
        }
    }
}

pub(crate) struct Wallpaper<'a> {
    pub(crate) items: &'a [DrawItem],
    pub(crate) changed: bool,
    pub(crate) frosting: Frosting,
}

#[derive(Default)]
pub(crate) struct Frosted {
    pub(crate) clear: Option<Level>,
    pub(crate) luca: Option<Level>,
    pub(crate) maris: Option<Level>,
    pub(crate) rina: Vec<(f32, Level)>,
    pub(crate) stale: bool,
}

impl Frosted {
    pub(crate) fn follow(
        &mut self,
        gpu: &Gpu,
        frosting: Frosting,
        size: (u32, u32),
        format: vk::Format,
        retired: &mut Vec<Level>,
    ) -> Result<(), Error> {
        let half = (size.0 >> 1, size.1 >> 1);
        for (slot, wanted) in [
            (&mut self.clear, frosting.any()),
            (&mut self.luca, frosting.luca),
            (&mut self.maris, frosting.maris),
        ] {
            match (slot.is_some(), wanted) {
                (false, true) => {
                    *slot = Some(Level::new(gpu, half, format, USAGE)?);
                    self.stale = true;
                }
                (true, false) => retired.extend(slot.take()),
                _ => {}
            }
        }
        let unwanted = self
            .rina
            .extract_if(.., |(frost, _)| !frosting.rina.contains(frost));
        retired.extend(unwanted.map(|(_, level)| level));
        for frost in frosting.rina {
            if frost > 0.0 && self.rina(frost).is_none() {
                self.rina
                    .push((frost, Level::new(gpu, half, format, USAGE)?));
                self.stale = true;
            }
        }
        Ok(())
    }

    pub(crate) fn rina(&self, frost: f32) -> Option<&Level> {
        self.rina
            .iter()
            .find_map(|(known, level)| (*known == frost).then_some(level))
    }

    pub(crate) fn destroy(&mut self, gpu: &Gpu) {
        for (_, level) in self.rina.drain(..) {
            level.destroy(gpu);
        }
        for level in [&mut self.clear, &mut self.luca, &mut self.maris] {
            if let Some(level) = level.take() {
                level.destroy(gpu);
            }
        }
    }
}
