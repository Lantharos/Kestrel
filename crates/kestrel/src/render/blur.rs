use ash::vk;

use crate::Error;
use crate::gpu::{Gpu, color_range};

pub(crate) const LUCA_LEVELS: usize = 4;
pub(crate) const MARIS_LEVELS: usize = 6;
pub(crate) const LUCA_REACH: i32 = 64;
pub(crate) const MARIS_SURFACE: [f32; 4] = [0.094, 0.094, 0.106, 0.86];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Material {
    Luca,
    Maris,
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
    pub(crate) wallpaper: Level,
    pub(crate) wallpaper_blur: Level,
    pub(crate) wallpaper_ready: bool,
}

impl BlurImages {
    pub(crate) fn new(gpu: &Gpu, size: (u32, u32), format: vk::Format) -> Result<Self, Error> {
        let chain = vk::ImageUsageFlags::COLOR_ATTACHMENT
            | vk::ImageUsageFlags::SAMPLED
            | vk::ImageUsageFlags::TRANSFER_SRC;
        let levels = (1..=MARIS_LEVELS as u32)
            .map(|level| Level::new(gpu, (size.0 >> level, size.1 >> level), format, chain))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            wallpaper: Level::new(gpu, size, format, chain)?,
            wallpaper_blur: Level::new(
                gpu,
                levels[0].size,
                format,
                vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST,
            )?,
            levels,
            wallpaper_ready: false,
        })
    }

    pub(crate) fn destroy(&self, gpu: &Gpu) {
        for level in &self.levels {
            level.destroy(gpu);
        }
        self.wallpaper.destroy(gpu);
        self.wallpaper_blur.destroy(gpu);
    }
}
