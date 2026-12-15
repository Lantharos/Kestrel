use std::ffi::CStr;

use ash::vk;
use ash::vk::TaggedStructure;

use std::sync::Arc;

mod buffer;
pub(crate) mod dmabuf_sync;
mod render_node;
mod staging;
mod timeline;

pub(crate) use buffer::HostBuffer;
pub(crate) use render_node::RenderNode;
pub(crate) use staging::Staging;
pub(crate) use timeline::Timeline;

use crate::Error;

const DEVICE_EXTENSIONS: [&CStr; 6] = [
    ash::khr::external_memory_fd::NAME,
    ash::ext::external_memory_dma_buf::NAME,
    ash::ext::image_drm_format_modifier::NAME,
    ash::khr::external_semaphore_fd::NAME,
    ash::ext::queue_family_foreign::NAME,
    ash::ext::physical_device_drm::NAME,
];

pub(crate) struct Gpu {
    _entry: ash::Entry,
    pub(crate) instance: ash::Instance,
    pub(crate) physical: vk::PhysicalDevice,
    pub(crate) memory: vk::PhysicalDeviceMemoryProperties,
    pub(crate) device: ash::Device,
    pub(crate) memory_fd: ash::khr::external_memory_fd::Device,
    pub(crate) semaphore_fd: ash::khr::external_semaphore_fd::Device,
    pub(crate) modifiers: ash::ext::image_drm_format_modifier::Device,
    pub(crate) queue: vk::Queue,
    pub(crate) family: u32,
    pub(crate) render_node: Arc<RenderNode>,
    pub(crate) render_device: u64,
    main_device: u64,
}

impl Gpu {
    pub(crate) fn new(main_device: u64) -> Result<Self, Error> {
        Self::create(main_device, None)
    }

    pub(crate) fn recreate(&self) -> Result<Self, Error> {
        Self::create(self.main_device, Some(self.render_node.clone()))
    }

    fn create(main_device: u64, render_node: Option<Arc<RenderNode>>) -> Result<Self, Error> {
        let entry = unsafe { ash::Entry::load()? };
        let app = vk::ApplicationInfo::default()
            .application_name(c"Kestrel")
            .engine_name(c"Kestrel")
            .api_version(vk::API_VERSION_1_4);
        let instance = unsafe {
            entry.create_instance(
                &vk::InstanceCreateInfo::default().application_info(&app),
                None,
            )?
        };
        let (physical, family, render_minor) = pick_device(&instance, main_device)?;
        let render_node = match render_node {
            Some(render_node) => render_node,
            None => Arc::new(RenderNode::open(render_minor)?),
        };
        let render_device = render_node.device_number()?;
        let memory = unsafe { instance.get_physical_device_memory_properties(physical) };

        let priorities = [1.0];
        let queues = [vk::DeviceQueueCreateInfo::default()
            .queue_family_index(family)
            .queue_priorities(&priorities)];
        let extensions = DEVICE_EXTENSIONS.map(CStr::as_ptr);
        let mut features12 = vk::PhysicalDeviceVulkan12Features::default().timeline_semaphore(true);
        let mut features13 = vk::PhysicalDeviceVulkan13Features::default()
            .dynamic_rendering(true)
            .synchronization2(true);
        let mut features14 = vk::PhysicalDeviceVulkan14Features::default().push_descriptor(true);
        let device = unsafe {
            instance.create_device(
                physical,
                &vk::DeviceCreateInfo::default()
                    .queue_create_infos(&queues)
                    .enabled_extension_names(&extensions)
                    .push(&mut features12)
                    .push(&mut features13)
                    .push(&mut features14),
                None,
            )?
        };
        let queue = unsafe { device.get_device_queue(family, 0) };

        Ok(Self {
            memory_fd: ash::khr::external_memory_fd::Device::load(&instance, &device),
            semaphore_fd: ash::khr::external_semaphore_fd::Device::load(&instance, &device),
            modifiers: ash::ext::image_drm_format_modifier::Device::load(&instance, &device),
            _entry: entry,
            instance,
            physical,
            memory,
            device,
            queue,
            family,
            render_node,
            render_device,
            main_device,
        })
    }

    pub(crate) fn wait_idle(&self) -> Result<(), Error> {
        match unsafe { self.device.device_wait_idle() } {
            Ok(()) | Err(vk::Result::ERROR_DEVICE_LOST) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    pub(crate) fn destroy(&self) {
        unsafe {
            self.device.destroy_device(None);
            self.instance.destroy_instance(None);
        }
    }

    pub(crate) fn memory_type(
        &self,
        requirements: vk::MemoryRequirements,
        flags: vk::MemoryPropertyFlags,
    ) -> Result<u32, Error> {
        (0..self.memory.memory_type_count)
            .find(|&index| {
                requirements.memory_type_bits & (1 << index) != 0
                    && self.memory.memory_types[index as usize]
                        .property_flags
                        .contains(flags)
            })
            .ok_or_else(|| "no memory type fits this resource".into())
    }
}

fn pick_device(
    instance: &ash::Instance,
    main_device: u64,
) -> Result<(vk::PhysicalDevice, u32, i64), Error> {
    let wanted = (
        i64::from(rustix::fs::major(main_device)),
        i64::from(rustix::fs::minor(main_device)),
    );
    for physical in unsafe { instance.enumerate_physical_devices()? } {
        let properties = unsafe { instance.get_physical_device_properties(physical) };
        if properties.api_version < vk::API_VERSION_1_4 || !supports_extensions(instance, physical)?
        {
            continue;
        }
        let mut drm = vk::PhysicalDeviceDrmPropertiesEXT::default();
        unsafe {
            instance.get_physical_device_properties2(
                physical,
                &mut vk::PhysicalDeviceProperties2::default().push(&mut drm),
            )
        };
        let primary =
            drm.has_primary == vk::TRUE && (drm.primary_major, drm.primary_minor) == wanted;
        let render = drm.has_render == vk::TRUE && (drm.render_major, drm.render_minor) == wanted;
        if drm.has_render != vk::TRUE || (!primary && !render) {
            continue;
        }
        let families = unsafe { instance.get_physical_device_queue_family_properties(physical) };
        if let Some(family) = families
            .iter()
            .position(|family| family.queue_flags.contains(vk::QueueFlags::GRAPHICS))
        {
            let name = unsafe { CStr::from_ptr(properties.device_name.as_ptr()) };
            eprintln!("kestrel: rendering on {}", name.to_string_lossy());
            return Ok((physical, family as u32, drm.render_minor));
        }
    }
    Err("no Vulkan 1.4 device matches the display's GPU".into())
}

fn supports_extensions(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
) -> Result<bool, Error> {
    let available = unsafe { instance.enumerate_device_extension_properties(physical)? };
    Ok(DEVICE_EXTENSIONS.iter().all(|wanted| {
        available
            .iter()
            .any(|extension| extension.extension_name_as_c_str() == Ok(*wanted))
    }))
}

pub(crate) fn is_device_lost(error: &Error) -> bool {
    error.downcast_ref::<vk::Result>() == Some(&vk::Result::ERROR_DEVICE_LOST)
}

pub(crate) fn color_range() -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: 1,
    }
}
