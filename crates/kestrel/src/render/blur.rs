use ash::vk;

use crate::Error;
use crate::gpu::{Gpu, color_range};
use crate::render::frosted::Frosted;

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

pub(crate) struct BlurImages {
    pub(crate) levels: Vec<Level>,
    pub(super) retained: Vec<super::backdrop::Backdrop>,
    pub(crate) filters: std::collections::HashMap<(usize, u32), Level>,
    pub(crate) backdrop: Option<Level>,
    pub(crate) frosted: Frosted,
}

impl BlurImages {
    pub(crate) fn new(gpu: &Gpu, size: (u32, u32), format: vk::Format) -> Result<Self, Error> {
        let chain = vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED;
        let levels = (1..=MAX_LEVELS as u32)
            .map(|level| Level::new(gpu, (size.0 >> level, size.1 >> level), format, chain))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            levels,
            retained: Vec::new(),
            filters: Default::default(),
            backdrop: None,
            frosted: Frosted::default(),
        })
    }

    pub(crate) fn add_backdrop(
        &mut self,
        gpu: &Gpu,
        size: (u32, u32),
        format: vk::Format,
    ) -> Result<(), Error> {
        if self.backdrop.is_none() {
            let usage = vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST;
            self.backdrop = Some(Level::new(gpu, size, format, usage)?);
        }
        Ok(())
    }

    pub(crate) fn destroy(mut self, gpu: &Gpu) {
        for level in self
            .levels
            .iter()
            .chain(&self.backdrop)
            .chain(self.filters.values())
        {
            level.destroy(gpu);
        }
        self.frosted.destroy(gpu);
    }
}
