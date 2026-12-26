use std::ffi::CStr;
use std::path::Path;

use ash::vk::{self, TaggedStructure};

use crate::Error;

const ENTRY_POINT: &CStr = c"vk_icdGetInstanceProcAddr";
const CHOSEN_DRIVERS: [&str; 2] = ["VK_DRIVER_FILES", "VK_ICD_FILENAMES"];

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Driver {
    Card,
    Processor,
}

fn card_library(kernel_driver: &str) -> Option<&'static CStr> {
    Some(match kernel_driver {
        "amdgpu" => c"libvulkan_radeon.so",
        "i915" | "xe" => c"libvulkan_intel.so",
        "nouveau" => c"libvulkan_nouveau.so",
        "nvidia" => c"libGLX_nvidia.so.0",
        "virtio-pci" | "virtio_gpu" => c"libvulkan_virtio.so",
        _ => return None,
    })
}

fn library(driver: Driver, main_device: u64) -> Option<&'static CStr> {
    if driver == Driver::Processor {
        return Some(c"libvulkan_lvp.so");
    }
    if CHOSEN_DRIVERS
        .iter()
        .any(|name| std::env::var_os(name).is_some())
    {
        return None;
    }
    let (major, minor) = (
        rustix::fs::major(main_device),
        rustix::fs::minor(main_device),
    );
    let link = format!("/sys/dev/char/{major}:{minor}/device/driver");
    let kernel_driver = std::fs::read_link(link).ok()?;
    card_library(Path::file_name(&kernel_driver)?.to_str()?)
}

fn entry_point(name: &CStr) -> vk::PFN_vkGetInstanceProcAddrLUNARG {
    unsafe {
        let library = libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        if library.is_null() {
            return None;
        }
        let symbol = libc::dlsym(library, ENTRY_POINT.as_ptr());
        std::mem::transmute::<*mut libc::c_void, vk::PFN_vkGetInstanceProcAddrLUNARG>(symbol)
    }
}

pub(super) fn create_instance(
    entry: &ash::Entry,
    app: &vk::ApplicationInfo<'_>,
    driver: Driver,
    main_device: u64,
) -> Result<ash::Instance, Error> {
    let info = vk::InstanceCreateInfo::default().application_info(app);
    let entry_point = library(driver, main_device).and_then(entry_point);
    if entry_point.is_none() {
        return Ok(unsafe { entry.create_instance(&info, None)? });
    }
    let drivers =
        [vk::DirectDriverLoadingInfoLUNARG::default().pfn_get_instance_proc_addr(entry_point)];
    let mut list = vk::DirectDriverLoadingListLUNARG::default()
        .mode(vk::DirectDriverLoadingModeLUNARG::EXCLUSIVE)
        .drivers(&drivers);
    let extensions = [ash::lunarg::direct_driver_loading::NAME.as_ptr()];
    let info = info.enabled_extension_names(&extensions).push(&mut list);
    Ok(unsafe { entry.create_instance(&info, None)? })
}
