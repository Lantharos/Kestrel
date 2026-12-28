use std::collections::HashMap;
use std::collections::hash_map::Entry;

use ash::vk;

use crate::Error;
use crate::gpu::{Gpu, OwnedImage};
use crate::render::DrawItem;
use crate::render::glass::frosted::Frosted;

const SPARE_FILTER_BYTES: u64 = 16 << 20;
const WARM_FRAMES: u64 = 8;
const SAMPLED: vk::ImageUsageFlags = vk::ImageUsageFlags::from_raw(
    vk::ImageUsageFlags::COLOR_ATTACHMENT.as_raw() | vk::ImageUsageFlags::SAMPLED.as_raw(),
);
const LUCA_LEVELS: usize = 4;
pub(in crate::render) const MAX_LEVELS: usize = 5;
const WIDEST_SPREAD: f32 = 1.45;
const READ_SPREAD: f32 = 1.83;
const READ_SOFTNESS: f32 = 1.05;
const SHARPEST_FROST: f32 = 16.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Material {
    Luca,
    Maris,
    Rina,
}

impl Material {
    pub(crate) fn blurring(self, frost: f32) -> Blurring {
        let levels = match self {
            Self::Luca => LUCA_LEVELS,
            Self::Maris => MAX_LEVELS,
            Self::Rina => return Blurring::frosting(frost),
        };
        Blurring {
            levels,
            spread: 1.0,
        }
    }

    pub(crate) fn reach(self, frost: f32) -> i32 {
        match self {
            Self::Rina if frost <= 0.0 => 0,
            _ => self.blurring(frost).reach(),
        }
    }

    /// Whether only blurred pictures show through, so nothing needs a sharp one.
    pub(crate) fn veils(self, frost: f32) -> bool {
        self != Self::Rina || frost * SHARPEST_FROST >= 1.0
    }
}

/// How far glass blurs: through how many halved pictures, and how far apart each is read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Blurring {
    pub(crate) levels: usize,
    pub(crate) spread: f32,
}

impl Blurring {
    /// The blur `frost` times as wide as Luca's, through the fewest pictures that stay smooth.
    fn frosting(frost: f32) -> Self {
        let halvings = |levels: usize| (4.0_f32.powi(levels as i32) - 1.0) / 3.0;
        let wanted = frost * frost * (READ_SPREAD + READ_SOFTNESS) * halvings(LUCA_LEVELS);
        let spread =
            |levels| ((wanted / halvings(levels) - READ_SOFTNESS).max(0.0) / READ_SPREAD).sqrt();
        let levels = (1..LUCA_LEVELS)
            .find(|&levels| spread(levels) <= WIDEST_SPREAD)
            .unwrap_or(LUCA_LEVELS);
        Self {
            levels,
            spread: spread(levels),
        }
    }

    pub(crate) fn reach(self) -> i32 {
        self.widened(4 << self.levels)
    }

    pub(crate) fn widened(self, length: i32) -> i32 {
        (length as f32 * self.spread.max(1.0)).ceil() as i32
    }
}

pub(crate) struct Level {
    pub(crate) image: vk::Image,
    pub(crate) view: vk::ImageView,
    memory: vk::DeviceMemory,
    bytes: u64,
    pub(crate) size: (u32, u32),
}

impl Level {
    pub(crate) fn new(
        gpu: &Gpu,
        size: (u32, u32),
        format: vk::Format,
        usage: vk::ImageUsageFlags,
    ) -> Result<Self, Error> {
        let size = (size.0.max(1), size.1.max(1));
        let OwnedImage {
            image,
            view,
            memory,
            bytes,
        } = OwnedImage::new(gpu, size, format, usage)?;
        Ok(Self {
            image,
            view,
            memory,
            bytes,
            size,
        })
    }

    pub(crate) fn destroy(&self, gpu: &Gpu) {
        unsafe {
            gpu.device.destroy_image_view(self.view, None);
            gpu.device.destroy_image(self.image, None);
            gpu.free(self.memory);
        }
    }
}

struct Filter {
    level: Level,
    used: u64,
}

#[derive(Default)]
pub(crate) struct BlurImages {
    pub(crate) levels: Vec<Level>,
    pub(in crate::render) retained: Vec<super::backdrop::Backdrop>,
    filters: HashMap<(usize, u32), Filter>,
    last_glass: u64,
    last_backdrop: u64,
    pub(crate) backdrop: Option<Level>,
    pub(crate) frosted: Frosted,
}

impl BlurImages {
    pub(in crate::render) fn filter(&self, index: usize, divisor: u32) -> &Level {
        &self.filters[&(index, divisor)].level
    }

    pub(in crate::render) fn prepare(
        &mut self,
        gpu: &Gpu,
        size: (u32, u32),
        format: vk::Format,
        items: &[DrawItem],
        serial: u64,
        retired: &mut Vec<Level>,
    ) -> Result<(), Error> {
        let mut backdrop = false;
        let mut glass = false;
        for item in items {
            if let Some(pane) = &item.glass {
                glass = true;
                backdrop |= !pane.material.veils(pane.frost) && !pane.wallpaper;
            }
            let Some(effect) = item
                .effect
                .as_ref()
                .filter(|effect| effect.backdrop.is_some())
            else {
                continue;
            };
            backdrop |= !item.bar;
            for (index, &(divisor, _)) in effect.passes.iter().enumerate() {
                match self.filters.entry((index, divisor)) {
                    Entry::Occupied(mut entry) => entry.get_mut().used = serial,
                    Entry::Vacant(entry) => {
                        let extent = (size.0.div_ceil(divisor), size.1.div_ceil(divisor));
                        entry.insert(Filter {
                            level: Level::new(gpu, extent, format, SAMPLED)?,
                            used: serial,
                        });
                    }
                }
            }
        }
        if glass {
            self.last_glass = serial;
            while self.levels.len() < MAX_LEVELS {
                let shift = self.levels.len() + 1;
                let extent = (size.0 >> shift, size.1 >> shift);
                self.levels.push(Level::new(gpu, extent, format, SAMPLED)?);
            }
        } else if !self.levels.is_empty() && serial - self.last_glass > WARM_FRAMES {
            self.retained.clear();
            retired.append(&mut self.levels);
        }
        if backdrop {
            self.last_backdrop = serial;
        } else if serial - self.last_backdrop > WARM_FRAMES {
            retired.extend(self.backdrop.take());
        }
        if backdrop && self.backdrop.is_none() {
            let usage = vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST;
            self.backdrop = Some(Level::new(gpu, size, format, usage)?);
        }
        let mut spare = SPARE_FILTER_BYTES;
        let cold = self.filters.extract_if(|_, filter| {
            if filter.used == serial {
                return false;
            }
            if serial - filter.used > WARM_FRAMES || filter.level.bytes > spare {
                return true;
            }
            spare -= filter.level.bytes;
            false
        });
        retired.extend(cold.map(|(_, filter)| filter.level));
        Ok(())
    }

    pub(crate) fn destroy(mut self, gpu: &Gpu) {
        for level in self
            .levels
            .iter()
            .chain(&self.backdrop)
            .chain(self.filters.values().map(|filter| &filter.level))
        {
            level.destroy(gpu);
        }
        self.frosted.destroy(gpu);
    }
}
