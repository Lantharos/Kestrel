use std::collections::HashMap;
use std::collections::hash_map::Entry;

use ash::vk;

use crate::Error;
use crate::gpu::{Gpu, color_range};
use crate::render::DrawItem;
use crate::render::frosted::Frosted;

const SPARE_FILTER_BYTES: u64 = 16 << 20;
const WARM_FRAMES: u64 = 8;
const SAMPLED: vk::ImageUsageFlags = vk::ImageUsageFlags::from_raw(
    vk::ImageUsageFlags::COLOR_ATTACHMENT.as_raw() | vk::ImageUsageFlags::SAMPLED.as_raw(),
);
const LUCA_LEVELS: usize = 4;
pub(super) const MAX_LEVELS: usize = 5;
const LUCA_REACH: i32 = 64;
pub(crate) const WIDEST_REACH: i32 = LUCA_REACH * 2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Material {
    Luca,
    Maris,
    Rina,
}

impl Material {
    pub(crate) fn levels(self) -> usize {
        match self {
            Self::Maris => MAX_LEVELS,
            Self::Luca | Self::Rina => LUCA_LEVELS,
        }
    }

    pub(crate) fn reach(self, frost: f32) -> i32 {
        match self {
            Self::Luca => LUCA_REACH,
            Self::Maris => WIDEST_REACH,
            Self::Rina if frost > 0.0 => LUCA_REACH,
            Self::Rina => 0,
        }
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
        let device = &gpu.device;
        let image = unsafe {
            device.create_image(
                &vk::ImageCreateInfo::default()
                    .image_type(vk::ImageType::TYPE_2D)
                    .format(format)
                    .extent(vk::Extent3D {
                        width: size.0.max(1),
                        height: size.1.max(1),
                        depth: 1,
                    })
                    .mip_levels(1)
                    .array_layers(1)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .tiling(vk::ImageTiling::OPTIMAL)
                    .usage(usage)
                    .sharing_mode(vk::SharingMode::EXCLUSIVE)
                    .initial_layout(vk::ImageLayout::UNDEFINED),
                None,
            )?
        };
        let requirements = unsafe { device.get_image_memory_requirements(image) };
        let memory = unsafe {
            device.allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(requirements.size)
                    .memory_type_index(
                        gpu.memory_type(requirements, vk::MemoryPropertyFlags::DEVICE_LOCAL)?,
                    ),
                None,
            )?
        };
        unsafe { device.bind_image_memory(image, memory, 0)? };
        let view = unsafe {
            device.create_image_view(
                &vk::ImageViewCreateInfo::default()
                    .image(image)
                    .view_type(vk::ImageViewType::TYPE_2D)
                    .format(format)
                    .subresource_range(color_range()),
                None,
            )?
        };
        Ok(Self {
            image,
            view,
            memory,
            bytes: requirements.size,
            size: (size.0.max(1), size.1.max(1)),
        })
    }

    pub(crate) fn destroy(&self, gpu: &Gpu) {
        unsafe {
            gpu.device.destroy_image_view(self.view, None);
            gpu.device.destroy_image(self.image, None);
            gpu.device.free_memory(self.memory, None);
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
    pub(super) retained: Vec<super::backdrop::Backdrop>,
    filters: HashMap<(usize, u32), Filter>,
    last_glass: u64,
    pub(crate) backdrop: Option<Level>,
    pub(crate) frosted: Frosted,
}

impl BlurImages {
    pub(super) fn filter(&self, index: usize, divisor: u32) -> &Level {
        &self.filters[&(index, divisor)].level
    }

    pub(super) fn prepare(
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
                backdrop |= pane.material == Material::Rina && pane.frost < 1.0 && !pane.wallpaper;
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
            if self.levels.is_empty() {
                for shift in 1..=MAX_LEVELS {
                    let extent = (size.0 >> shift, size.1 >> shift);
                    self.levels.push(Level::new(gpu, extent, format, SAMPLED)?);
                }
            }
        } else if !self.levels.is_empty() && serial - self.last_glass > WARM_FRAMES {
            self.retained.clear();
            retired.append(&mut self.levels);
        }
        if !backdrop {
            retired.extend(self.backdrop.take());
        } else if self.backdrop.is_none() {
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
