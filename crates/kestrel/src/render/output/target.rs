use std::os::fd::{FromRawFd, OwnedFd};

use drm::control::syncobj;

use ash::vk;
use ash::vk::TaggedStructure;

use crate::Error;
use crate::gpu::{Gpu, ScreenBuffer, ScreenMemory};
use crate::render::output::OutputFormat;
use crate::render::texture::{self, DmabufParams, DmabufPlane};

const LINEAR: u64 = 0;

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
        view: u32,
        size: (u32, u32),
        format: &OutputFormat,
    ) -> Result<(Self, NewTarget), Error> {
        let (timeline, shared_timeline) = gpu.render_node.create_timeline()?;
        let mut target = Self {
            id,
            image: vk::Image::null(),
            view: None,
            memory: vk::DeviceMemory::null(),
            timeline,
            point: 0,
            rendered: None,
        };
        let built = match &gpu.screen_memory {
            Some(screen_memory) => target.borrow(gpu, screen_memory, size, format),
            None => target.build(gpu, size, format),
        };
        match built {
            Ok((modifier, planes, memory)) => Ok((
                target,
                NewTarget {
                    id,
                    view,
                    size,
                    fourcc: format.fourcc,
                    modifier,
                    planes,
                    memory,
                    timeline: shared_timeline,
                },
            )),
            Err(error) => {
                target.destroy(gpu);
                Err(error)
            }
        }
    }

    fn borrow(
        &mut self,
        gpu: &Gpu,
        screen_memory: &ScreenMemory,
        size: (u32, u32),
        format: &OutputFormat,
    ) -> Result<(u64, Vec<TargetPlane>, OwnedFd), Error> {
        let ScreenBuffer { fd, stride } = screen_memory.allocate(size)?;
        let params = DmabufParams {
            size,
            fourcc: format.fourcc,
            modifier: LINEAR,
            bottom_up: false,
            planes: vec![DmabufPlane {
                fd: fd.try_clone()?,
                offset: 0,
                stride,
            }],
        };
        let texture = texture::import(gpu, &params, format.usage)?;
        self.image = texture.image;
        self.view = Some(texture.view);
        self.memory = texture.memory;
        Ok((LINEAR, vec![TargetPlane { offset: 0, stride }], fd))
    }

    fn build(
        &mut self,
        gpu: &Gpu,
        size: (u32, u32),
        format: &OutputFormat,
    ) -> Result<(u64, Vec<TargetPlane>, OwnedFd), Error> {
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
        self.image = unsafe {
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

        let requirements = unsafe { device.get_image_memory_requirements(self.image) };
        let mut export = vk::ExportMemoryAllocateInfo::default()
            .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
        let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(self.image);
        self.memory = gpu.allocate(
            &vk::MemoryAllocateInfo::default()
                .allocation_size(requirements.size)
                .memory_type_index(
                    gpu.memory_type(requirements, vk::MemoryPropertyFlags::DEVICE_LOCAL)?,
                )
                .push(&mut export)
                .push(&mut dedicated),
        )?;
        unsafe { device.bind_image_memory(self.image, self.memory, 0)? };

        let mut chosen = vk::ImageDrmFormatModifierPropertiesEXT::default();
        unsafe {
            gpu.modifiers
                .get_image_drm_format_modifier_properties(self.image, &mut chosen)?
        };
        let modifier = chosen.drm_format_modifier;
        let planes = PLANE_ASPECTS[..format.planes(modifier) as usize]
            .iter()
            .map(|&aspect_mask| {
                let layout = unsafe {
                    device.get_image_subresource_layout(
                        self.image,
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
                    .memory(self.memory)
                    .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT),
            )?
        };

        let memory_fd = unsafe { OwnedFd::from_raw_fd(memory_fd) };
        if format.usage.contains(vk::ImageUsageFlags::COLOR_ATTACHMENT) {
            self.view = Some(gpu.view_of(self.image, format.vk)?);
        }
        Ok((modifier, planes, memory_fd))
    }

    pub(crate) fn release(&self, gpu: &Gpu, point: u64) -> Result<(), Error> {
        gpu.render_node.signal(self.timeline, point)
    }

    pub(crate) fn destroy(&mut self, gpu: &Gpu) {
        gpu.render_node.destroy_timeline(self.timeline);
        unsafe {
            if let Some(view) = self.view {
                gpu.device.destroy_image_view(view, None);
            }
            gpu.device.destroy_image(self.image, None);
            gpu.free(self.memory);
        }
    }
}
