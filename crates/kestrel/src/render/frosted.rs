use ash::vk;

use crate::Error;
use crate::gpu::Gpu;
use crate::render::blur::Level;
use crate::render::{DrawItem, Material};

const USAGE: vk::ImageUsageFlags = vk::ImageUsageFlags::from_raw(
    vk::ImageUsageFlags::COLOR_ATTACHMENT.as_raw() | vk::ImageUsageFlags::SAMPLED.as_raw(),
);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Frosting {
    pub(crate) clear: bool,
    pub(crate) luca: bool,
    pub(crate) maris: bool,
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
            Material::Rina => Self {
                clear: true,
                luca: self.luca || frost > 0.0,
                ..self
            },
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
    ) -> Result<bool, Error> {
        let half = (size.0 >> 1, size.1 >> 1);
        let mut made = false;
        for (slot, wanted) in [
            (&mut self.clear, frosting.any()),
            (&mut self.luca, frosting.luca),
            (&mut self.maris, frosting.maris),
        ] {
            match (slot.is_some(), wanted) {
                (false, true) => {
                    *slot = Some(Level::new(gpu, half, format, USAGE)?);
                    made = true;
                }
                (true, false) => retired.extend(slot.take()),
                _ => {}
            }
        }
        Ok(made)
    }

    pub(crate) fn destroy(&mut self, gpu: &Gpu) {
        for level in [&mut self.clear, &mut self.luca, &mut self.maris] {
            if let Some(level) = level.take() {
                level.destroy(gpu);
            }
        }
    }
}
