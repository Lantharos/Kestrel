use std::os::fd::{FromRawFd, OwnedFd};

use drm::control::syncobj;

use ash::vk;
use ash::vk::TaggedStructure;

use crate::Error;
use crate::gpu::{Gpu, color_range};
use crate::render::output::OutputFormat;

const PLANE_ASPECTS: [vk::ImageAspectFlags; 4] = [
    vk::ImageAspectFlags::MEMORY_PLANE_0_EXT,
    vk::ImageAspectFlags::MEMORY_PLANE_1_EXT,
    vk::ImageAspectFlags::MEMORY_PLANE_2_EXT,
    vk::ImageAspectFlags::MEMORY_PLANE_3_EXT,
];

pub(crate) struct TargetPlane {
    pub(crate) offset: u32,
    pub(crate) stride: u32,
}

pub(crate) struct NewTarget {
    pub(crate) id: u32,
    pub(crate) view: u32,
    pub(crate) size: (u32, u32),
    pub(crate) fourcc: u32,
    pub(crate) modifier: u64,
    pub(crate) planes: Vec<TargetPlane>,
    pub(crate) memory: OwnedFd,
    pub(crate) timeline: OwnedFd,
}

pub(crate) struct Target {
    pub(crate) id: u32,
    pub(crate) image: vk::Image,
    pub(crate) view: Option<vk::ImageView>,
    memory: vk::DeviceMemory,
    pub(crate) timeline: syncobj::Handle,
    pub(crate) point: u64,
    pub(crate) rendered: Option<u64>,
}

impl Target {
    pub(crate) fn new(
        gpu: &Gpu,
        id: u32,
        view_id: u32,
        size: (u32, u32),
        format: &OutputFormat,
    ) -> Result<(Self, NewTarget), Error> {
        let device = &gpu.device;
        let modifiers: Vec<u64> = format
            .modifiers
            .iter()
            .map(|modifier| modifier.value)
            .collect();
        let mut external = vk::ExternalMemoryImageCreateInfo::default()
            .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
        let mut modifier_list =
            vk::ImageDrmFormatModifierListCreateInfoEXT::default().drm_format_modifiers(&modifiers);
        let image = unsafe {
            device.create_image(
                &vk::ImageCreateInfo::default()
                    .image_type(vk::ImageType::TYPE_2D)
                    .format(format.vk)
                    .extent(vk::Extent3D {
                        width: size.0,
                        height: size.1,
                        depth: 1,
                    })
                    .mip_levels(1)
                    .array_layers(1)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
                    .usage(format.usage)
                    .sharing_mode(vk::SharingMode::EXCLUSIVE)
                    .initial_layout(vk::ImageLayout::UNDEFINED)
                    .push(&mut external)
                    .push(&mut modifier_list),
                None,
            )?
        };

        let requirements = unsafe { device.get_image_memory_requirements(image) };
        let mut export = vk::ExportMemoryAllocateInfo::default()
            .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
        let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
        let memory = unsafe {
            device.allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(requirements.size)
                    .memory_type_index(
                        gpu.memory_type(requirements, vk::MemoryPropertyFlags::DEVICE_LOCAL)?,
                    )
                    .push(&mut export)
                    .push(&mut dedicated),
                None,
            )?
        };
        unsafe { device.bind_image_memory(image, memory, 0)? };

        let mut chosen = vk::ImageDrmFormatModifierPropertiesEXT::default();
        unsafe {
            gpu.modifiers
                .get_image_drm_format_modifier_properties(image, &mut chosen)?
        };
        let modifier = chosen.drm_format_modifier;
        let planes = PLANE_ASPECTS[..format.planes(modifier) as usize]
            .iter()
            .map(|&aspect_mask| {
                let layout = unsafe {
                    device.get_image_subresource_layout(
                        image,
                        vk::ImageSubresource {
                            aspect_mask,
                            mip_level: 0,
                            array_layer: 0,
                        },
                    )
                };
                TargetPlane {
                    offset: layout.offset as u32,
                    stride: layout.row_pitch as u32,
                }
            })
            .collect();
        let memory_fd = unsafe {
            gpu.memory_fd.get_memory_fd(
                &vk::MemoryGetFdInfoKHR::default()
                    .memory(memory)
                    .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT),
            )?
        };

        let memory_fd = unsafe { OwnedFd::from_raw_fd(memory_fd) };
        let view = if format.usage.contains(vk::ImageUsageFlags::COLOR_ATTACHMENT) {
            Some(unsafe {
                device.create_image_view(
                    &vk::ImageViewCreateInfo::default()
                        .image(image)
                        .view_type(vk::ImageViewType::TYPE_2D)
                        .format(format.vk)
                        .subresource_range(color_range()),
                    None,
                )?
            })
        } else {
            None
        };

        let (timeline, timeline_fd) = gpu.render_node.create_timeline()?;

        let target = Self {
            id,
            image,
            view,
            memory,
            timeline,
            point: 0,
            rendered: None,
        };
        let shared = NewTarget {
            id,
            view: view_id,
            size,
            fourcc: format.fourcc,
            modifier,
            planes,
            memory: memory_fd,
            timeline: timeline_fd,
        };
        Ok((target, shared))
    }

    pub(crate) fn is_free(&self, gpu: &Gpu) -> Result<bool, Error> {
        gpu.render_node.reached(self.timeline, self.point)
    }

    pub(crate) fn release(&self, gpu: &Gpu, point: u64) -> Result<(), Error> {
        gpu.render_node.signal(self.timeline, point)
    }

    pub(crate) fn wait_until_free(&self, gpu: &Gpu) -> Result<(), Error> {
        gpu.render_node.wait(self.timeline, self.point)
    }

    pub(crate) fn destroy(&mut self, gpu: &Gpu) {
        gpu.render_node.destroy_timeline(self.timeline);
        unsafe {
            if let Some(view) = self.view {
                gpu.device.destroy_image_view(view, None);
            }
            gpu.device.destroy_image(self.image, None);
            gpu.device.free_memory(self.memory, None);
        }
    }
}
