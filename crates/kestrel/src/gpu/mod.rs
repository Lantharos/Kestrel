use std::ffi::CStr;
use std::path::{Path, PathBuf};

use ash::vk;
use ash::vk::TaggedStructure;

use std::sync::Arc;

mod allocations;
mod buffer;
pub(crate) mod dmabuf_sync;
mod driver;
mod image;
mod render_node;
mod screen_memory;
mod staging;
mod timeline;

pub(crate) use buffer::HostBuffer;
pub(crate) use image::OwnedImage;
pub(crate) use render_node::RenderNode;
pub(crate) use screen_memory::{ScreenBuffer, ScreenCard, ScreenMemory};
pub(crate) use staging::Staging;
pub(crate) use timeline::Timeline;

use crate::Error;
use driver::Driver;

const NVIDIA_PAGE: u32 = 64 * 1024;

const DEVICE_EXTENSIONS: [&CStr; 5] = [
    ash::khr::external_memory_fd::NAME,
    ash::ext::external_memory_dma_buf::NAME,
    ash::ext::image_drm_format_modifier::NAME,
    ash::khr::external_semaphore_fd::NAME,
    ash::ext::queue_family_foreign::NAME,
];

pub(crate) struct Gpu {
    pub(crate) allocations: Option<std::cell::RefCell<allocations::Allocations>>,
    _entry: ash::Entry,
    pub(crate) instance: ash::Instance,
    pub(crate) physical: vk::PhysicalDevice,
    pub(crate) memory: vk::PhysicalDeviceMemoryProperties,
    pub(crate) largest_image: u32,
    pub(crate) device: ash::Device,
    pub(crate) memory_fd: ash::khr::external_memory_fd::Device,
    pub(crate) semaphore_fd: ash::khr::external_semaphore_fd::Device,
    pub(crate) modifiers: ash::ext::image_drm_format_modifier::Device,
    pub(crate) queue: vk::Queue,
    pub(crate) family: u32,
    pub(crate) render_node: Arc<RenderNode>,
    pub(crate) render_device: u64,
    pub(crate) hardware_venus: bool,
    pub(crate) picture_start_step: u32,
    pub(crate) virgl_formats: Option<render_node::VirglFormats>,
    pub(crate) screen_memory: Option<ScreenMemory>,
    screen_card: Option<ScreenCard>,
    driver: Driver,
    main_device: u64,
}

struct Picked {
    physical: vk::PhysicalDevice,
    family: u32,
    render_minor: i64,
}

impl Gpu {
    pub(crate) fn new(main_device: u64, screen_card: Option<ScreenCard>) -> Result<Self, Error> {
        Self::create(main_device, Driver::Card, None, screen_card.clone()).or_else(|error| {
            Self::create(main_device, Driver::Processor, None, screen_card).map_err(|_| error)
        })
    }

    pub(crate) fn recreate(&self) -> Result<Self, Error> {
        Self::create(
            self.main_device,
            self.driver,
            Some(self.render_node.clone()),
            self.screen_card.clone(),
        )
    }

    fn create(
        main_device: u64,
        driver: Driver,
        render_node: Option<Arc<RenderNode>>,
        screen_card: Option<ScreenCard>,
    ) -> Result<Self, Error> {
        let entry = unsafe { ash::Entry::load()? };
        let app = vk::ApplicationInfo::default()
            .application_name(c"Kestrel")
            .engine_name(c"Kestrel")
            .api_version(vk::API_VERSION_1_4);
        let instance = driver::create_instance(&entry, &app, driver, main_device)?;
        let Picked {
            physical,
            family,
            render_minor,
        } = pick_device(&instance, driver, main_device)?;
        let render_node = match render_node {
            Some(render_node) => render_node,
            None => Arc::new(RenderNode::open(render_minor)?),
        };
        let render_device = render_node.device_number()?;
        let properties = unsafe { instance.get_physical_device_properties(physical) };
        let driver_id = driver_id(&instance, physical);
        let hardware_venus = driver_id == vk::DriverId::MESA_VENUS
            && properties.device_type != vk::PhysicalDeviceType::CPU;
        let nvidia = driver_id == vk::DriverId::NVIDIA_PROPRIETARY;
        let picture_start_step = if nvidia { NVIDIA_PAGE } else { 1 };
        let screen_memory = match &screen_card {
            Some(card) if driver == Driver::Processor => Some(ScreenMemory::Linear(card.clone())),
            Some(card) if nvidia => Some(ScreenMemory::tiled(card.clone())?),
            _ => None,
        };
        let virgl_formats = hardware_venus
            .then(|| render_node.virgl_formats())
            .flatten();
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
            allocations: std::env::var_os("KESTREL_PROFILE").map(|_| Default::default()),
            _entry: entry,
            instance,
            physical,
            memory,
            largest_image: properties.limits.max_image_dimension2_d,
            device,
            queue,
            family,
            render_node,
            render_device,
            hardware_venus,
            picture_start_step,
            virgl_formats,
            screen_memory,
            screen_card,
            driver,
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
    driver: Driver,
    main_device: u64,
) -> Result<Picked, Error> {
    let mut devices = unsafe { instance.enumerate_physical_devices()? };
    devices.sort_by_key(|&physical| {
        let properties = unsafe { instance.get_physical_device_properties(physical) };
        properties.device_type == vk::PhysicalDeviceType::CPU
    });
    for physical in devices {
        let properties = unsafe { instance.get_physical_device_properties(physical) };
        if properties.api_version < vk::API_VERSION_1_4 {
            continue;
        }
        let extensions = unsafe { instance.enumerate_device_extension_properties(physical)? };
        let supports = |name: &CStr| {
            extensions
                .iter()
                .any(|ext| ext.extension_name_as_c_str() == Ok(name))
        };
        if !DEVICE_EXTENSIONS.into_iter().all(supports) {
            continue;
        }
        let node = if driver == Driver::Processor {
            only_render_minor(&card_folder(main_device))
        } else if supports(ash::ext::physical_device_drm::NAME) {
            drm_render_minor(instance, physical, main_device)
        } else {
            venus_render_minor(instance, physical, main_device)
        };
        let Some(render_minor) = node else {
            continue;
        };
        let families = unsafe { instance.get_physical_device_queue_family_properties(physical) };
        if let Some(family) = families
            .iter()
            .position(|family| family.queue_flags.contains(vk::QueueFlags::GRAPHICS))
        {
            let name = unsafe { CStr::from_ptr(properties.device_name.as_ptr()) };
            eprintln!("kestrel: rendering on {}", name.to_string_lossy());
            return Ok(Picked {
                physical,
                family: family as u32,
                render_minor,
            });
        }
    }
    Err("no Vulkan 1.4 device matches the display's GPU".into())
}

fn drm_render_minor(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    main_device: u64,
) -> Option<i64> {
    let wanted = (
        i64::from(rustix::fs::major(main_device)),
        i64::from(rustix::fs::minor(main_device)),
    );
    let mut drm = vk::PhysicalDeviceDrmPropertiesEXT::default();
    unsafe {
        instance.get_physical_device_properties2(
            physical,
            &mut vk::PhysicalDeviceProperties2::default().push(&mut drm),
        )
    };
    let primary = drm.has_primary == vk::TRUE && (drm.primary_major, drm.primary_minor) == wanted;
    let render = (drm.render_major, drm.render_minor) == wanted;
    (drm.has_render == vk::TRUE && (primary || render)).then_some(drm.render_minor)
}

fn venus_render_minor(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    main_device: u64,
) -> Option<i64> {
    if driver_id(instance, physical) != vk::DriverId::MESA_VENUS {
        return None;
    }
    virtio_render_minor(main_device)
}

fn driver_id(instance: &ash::Instance, physical: vk::PhysicalDevice) -> vk::DriverId {
    let mut driver = vk::PhysicalDeviceDriverProperties::default();
    unsafe {
        instance.get_physical_device_properties2(
            physical,
            &mut vk::PhysicalDeviceProperties2::default().push(&mut driver),
        )
    };
    driver.driver_id
}

fn virtio_render_minor(main_device: u64) -> Option<i64> {
    let device = card_folder(main_device).canonicalize().ok()?;
    let mut gpus = std::fs::read_dir("/sys/bus/virtio/drivers/virtio_gpu")
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().as_encoded_bytes().starts_with(b"virtio"));
    let gpu = gpus.next()?.path().canonicalize().ok()?;
    if gpus.next().is_some() || (gpu != device && gpu.parent() != Some(device.as_path())) {
        return None;
    }
    only_render_minor(&device)
}

fn card_folder(main_device: u64) -> PathBuf {
    let major = rustix::fs::major(main_device);
    let minor = rustix::fs::minor(main_device);
    PathBuf::from(format!("/sys/dev/char/{major}:{minor}/device"))
}

fn only_render_minor(device: &Path) -> Option<i64> {
    let mut nodes = std::fs::read_dir(device.join("drm"))
        .ok()?
        .filter_map(|entry| {
            entry
                .ok()?
                .file_name()
                .to_str()?
                .strip_prefix("renderD")?
                .parse()
                .ok()
        });
    let render = nodes.next()?;
    nodes.next().is_none().then_some(render)
}

pub(crate) fn is_device_lost(error: &Error) -> bool {
    error.downcast_ref::<vk::Result>() == Some(&vk::Result::ERROR_DEVICE_LOST)
}

pub(crate) fn unless_lost<T>(result: Result<T, Error>) -> Result<Result<T, Error>, Error> {
    match result {
        Err(error) if is_device_lost(&error) => Err(error),
        result => Ok(result),
    }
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
